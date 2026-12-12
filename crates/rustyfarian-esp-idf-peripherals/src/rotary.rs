//! Interrupt-driven rotary-encoder drivers — [`Encoder`] and [`QuadratureEncoder`].
//!
//! [`QuadratureEncoder`] is the A/B pair with the ISR and no button, for boards that wire only A and B.
//! [`Encoder`] is a [`QuadratureEncoder`] plus a polled push button.
//! Everything below about the ISR, IRAM mode and teardown applies to both.
//!
//! Wraps two quadrature GPIO pins (A/B) and a push-button pin, and delegates
//! all decode/timing logic to the pure [`tamer`] state machines:
//! [`tamer::rotary::QuadratureDecoder`] for the A/B quadrature signal and
//! [`tamer::button::ButtonDecoder`] for the button's debounce/click/
//! long-press/double-click gestures. This module only reads GPIO and feeds
//! those state machines — no decoding happens here.
//!
//! # Polled vs. interrupt-driven quadrature
//!
//! [`tamer::rotary::QuadratureInput`] (behind `tamer`'s `hal` feature) is the
//! polled complement to this driver: it reads both pins and ticks
//! [`tamer::rotary::QuadratureDecoder`] once per call to `update`, from
//! whatever cadence the caller's main loop runs at. That is simple and
//! sufficient for a main loop with headroom, but a slow tick (a long display
//! DMA transfer, a blocking I/O call) can miss quadrature edges between
//! polls: a fast-turned encoder can produce more edges than fit in one
//! polling interval.
//!
//! [`Encoder`] instead arms both A and B pins for `AnyEdge` GPIO interrupts
//! via raw ESP-IDF FFI (`gpio_isr_handler_add`), so every quadrature edge is
//! captured regardless of main-loop latency — the same [`QuadratureDecoder`]
//! runs inside the ISR instead of inside `update`. Button timing (debounce,
//! long-press, double-click) inherently needs a timestamp from the caller, so
//! it remains polled: call [`Encoder::update`] regularly to drive it.
//!
//! `esp-idf-hal`'s `PinDriver::subscribe` + `enable_interrupt` is a one-shot
//! pattern that auto-disables after the first fire, which is unsuitable for
//! continuous quadrature decoding; this driver bypasses it in favor of
//! persistent, non-one-shot edge interrupts registered directly against the
//! ESP-IDF C API.
//!
//! # Flash-cache windows and IRAM-safe mode
//!
//! ESP-IDF masks every non-IRAM interrupt while the flash cache is disabled
//! (an NVS or OTA write).
//! The ISR body of this driver is always placed in IRAM (`.iram1`), reads the pins straight from the GPIO input register, and touches only IRAM/DRAM state, so it can run with the cache off.
//! Whether it *is* allowed to run in that window depends on how the shared GPIO ISR service was installed, and that is a process-global choice:
//!
//! - **Default** ([`EncoderConfig::iram_isr`] `= false`): the service is installed with flags `0`.
//!   Edges that arrive during a flash-cache-off window are deferred, not executed from flash: the GPIO status bit latches and the handler runs once the cache is back.
//!   Several edges in one window coalesce into a single sample, so a detent may be dropped or misread during a flash write — a glitch, not a crash.
//! - **IRAM-safe** ([`EncoderConfig::iram_isr`] `= true`): the service is installed with `ESP_INTR_FLAG_IRAM`, so edges are serviced with the cache off and no detent is dropped.
//!   The flag is process-global, so the application thereby promises that *every* GPIO handler in the firmware is IRAM-safe.
//!   `esp-idf-hal`'s `PinDriver` interrupt handler is flash-resident and is **not**.
//!   Create the IRAM-mode [`Encoder`] before any `PinDriver::enable_interrupt`; otherwise `esp-idf-hal` has already installed the service with flags `0` and construction fails with [`EncoderError::IsrServiceAlreadyInstalled`].
//!   IRAM mode needs a build of this crate with `opt-level` 1 or more and debug assertions off (`--release`): at `opt-level = 0` the ISR calls flash-resident `core` atomics, and debug assertions add `core` UB-check calls to it (panic paths into flash at `opt-level` 1 and `s`, and at `opt-level = "z"` an out-of-line `read_volatile` on the normal path).
//!   In either build [`Encoder::new_with_config`] returns [`EncoderError::IramIsrUnoptimisedBuild`].
//!   The same error is returned in default mode in such a build whenever the GPIO ISR service already exists, even if an earlier [`Encoder`] installed it: its flags cannot be read, it may have been replaced since, and with the IRAM flag it would run this ISR with the cache off.
//!   So a build like that supports one default-mode encoder, created before any other GPIO interrupt user; a profile override for this crate (`opt-level = 1`, `debug-assertions = false`) lifts the limit.
//!   The ISR context is allocated with `heap_caps_malloc(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)`, so it is in internal RAM even when external RAM is in the allocator; if there is none, construction fails with [`EncoderError::NoInternalMemory`].
//!   On RISC-V chips without hardware atomics (ESP32-C3) the ISR calls `__atomic_load_4` / `__atomic_store_4`, which sit in IRAM only while `CONFIG_LIBC_MISC_IN_IRAM=y` (the ESP-IDF default; the option is user-visible only with `CONFIG_SPI_FLASH_AUTO_SUSPEND`).
//!   A firmware must not turn it off while using IRAM mode.
//!   `just check-isr-placement` checks direct references only, so it cannot see this dependency in a downstream build.
//!   The application must also not call `gpio_uninstall_isr_service` while IRAM mode is in use: `esp-idf-hal` reinstalls the service lazily with flags `0`, and this crate cannot detect that.
//!
//! The ISR placement and register read are in effect in both modes, so a default-mode [`Encoder`] is expected to survive someone else installing the service with the IRAM flag (not validated on hardware).
//! That holds only for a flash-free build of the ISR, which is why a default-mode encoder in an `opt-level = 0` or debug-assertions build refuses every service its own construction did not install.
//! `just check-isr-placement` verifies the built ISR (symbol `rustyfarian_rotary_isr`) has no reference into flash.
//!
//! # Tier-agnostic use
//!
//! [`Encoder`] implements [`RotaryEncoder`] (re-exported here together with
//! [`NoopRotaryEncoder`]), so application code can be written against the
//! trait and run unchanged on the esp-hal `InterruptEncoder`.
//! The trait impl delegates one-to-one to the inherent methods, which remain
//! available.

use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::fmt;
use core::mem::ManuallyDrop;
use core::ops::Deref;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use esp_idf_hal::gpio::{Input, InputPin, OutputPin, PinDriver, Pull};
use esp_idf_sys::{esp_err_t, EspError};

use tamer::button::ButtonDecoder;
pub use tamer::button::ButtonEvent;
pub use tamer::rotary::*;

/// Upper bound on the busy-wait for an in-flight ISR in [`wait_idle`].
///
/// One ISR invocation takes microseconds, so this is orders of magnitude more
/// than needed; it exists only so a wedged core cannot hang `set_position` /
/// `Drop` forever.
const IDLE_SPIN_LIMIT: u32 = 10_000_000;

/// Address and bit mask of one pin's level in the GPIO input register.
///
/// Computed once at construction so the ISR reads the pin with a single
/// volatile load and never calls into the (flash-resident) `gpio_get_level`.
#[derive(Clone, Copy)]
struct PinReg {
    /// Address of `GPIO_IN_REG` or `GPIO_IN1_REG`.
    addr: usize,
    /// Bit of the pin inside that register.
    mask: u32,
}

impl PinReg {
    /// Locates `pin` in the GPIO input registers of the current chip, or
    /// `None` if the pin number is not representable on it.
    ///
    /// Pins 0-31 live in `GPIO_IN_REG` on every chip.
    /// Pins 32 and above live in `GPIO_IN1_REG`, which exists on ESP32 and S3 only; C3 and C6 have no such pin.
    fn locate(pin: i32) -> Option<Self> {
        let n = u32::try_from(pin).ok()?;
        if n < 32 {
            return Some(Self {
                addr: esp_idf_sys::GPIO_IN_REG as usize,
                mask: 1 << n,
            });
        }
        #[cfg(any(esp32, esp32s3))]
        if n < 64 {
            return Some(Self {
                addr: esp_idf_sys::GPIO_IN1_REG as usize,
                mask: 1 << (n - 32),
            });
        }
        None
    }

    /// Reads the pin level straight from the input register.
    #[inline(always)]
    fn is_high(self) -> bool {
        // SAFETY: `addr` is the address of a memory-mapped GPIO input register
        // taken from the chip's `esp-idf-sys` constants (see `locate`); it is
        // always mapped, word-aligned and read-only, so a volatile 32-bit read
        // is valid from task and interrupt context alike.
        unsafe { core::ptr::read_volatile(self.addr as *const u32) & self.mask != 0 }
    }
}

/// Per-instance state shared between the GPIO ISR and the owning [`QuadratureEncoder`].
///
/// Allocated once on the heap, inside an [`IsrContextBox`], so its address is
/// stable for the lifetime of the armed interrupts: a `*mut c_void` pointer to
/// this struct is registered with `gpio_isr_handler_add` for both the A and B
/// pins. It must never be embedded by value in [`QuadratureEncoder`], because
/// `QuadratureEncoder::new_with_config` returning `Self` by value would move it and
/// invalidate the pointer already handed to ESP-IDF.
///
/// The allocation is made with `heap_caps_malloc(MALLOC_CAP_INTERNAL |
/// MALLOC_CAP_8BIT)`, never with the global allocator: with external RAM in
/// the allocator (`CONFIG_SPIRAM_USE_MALLOC`, or an exhausted internal heap
/// falling back to SPIRAM) an ordinary `Box` can land in PSRAM, which is
/// cache-mapped, and the ISR's first store would fault in a cache-off window.
///
/// # Ownership protocol
///
/// `decoder` has a single owner at a time, selected by `gate`:
///
/// - `gate == 1`: the ISR owns it.
/// - `gate == 0`: the task owns it; the ISR returns without touching it.
///
/// The ISR announces itself with `busy` *before* it reads `gate`; a task that
/// closes the gate then waits for `busy == 0`.
/// With all four accesses `SeqCst` (the store-buffering pattern), either the ISR sees the closed gate and backs off, or the task sees `busy == 1` and waits, so the two never touch `decoder` together.
/// Everything the task reads while the ISR may run is an atomic mirror.
struct IsrContext {
    /// The quadrature decoder; see the ownership protocol above.
    decoder: UnsafeCell<QuadratureDecoder>,
    /// Accumulated position, mirrored out of `decoder` by the ISR after every
    /// sample so [`QuadratureEncoder::position`] is a lock-free atomic load.
    position: AtomicI32,
    /// Mirror of [`QuadratureDecoder::edge_count`], written by the ISR.
    edges: AtomicU32,
    /// Mirror of [`QuadratureDecoder::skipped_count`], written by the ISR.
    skipped: AtomicU32,
    /// Total ISR invocations that sampled the pins (diagnostics). Written only
    /// by the ISR, so a load/store pair replaces `fetch_add`.
    isr_count: AtomicU32,
    /// `1` while the ISR may use `decoder`; `0` before both pins are fully
    /// armed, while the task owns `decoder`, and once teardown has begun.
    gate: AtomicU32,
    /// `1` while an ISR invocation is between its entry and exit stores.
    busy: AtomicU32,
    /// Input-register location of the A pin.
    reg_a: PinReg,
    /// Input-register location of the B pin.
    reg_b: PinReg,
    /// GPIO number of the A pin, captured at construction.
    pin_a: i32,
    /// GPIO number of the B pin, captured at construction.
    pin_b: i32,
}

// SAFETY: every field except `decoder` is an atomic or plain `Copy` data.
// `decoder` is only accessed by whichever side owns it under the gate/busy
// protocol documented on `IsrContext`, which excludes concurrent access across
// cores and against the ISR.
unsafe impl Sync for IsrContext {}

/// Largest alignment `heap_caps_malloc` guarantees (its blocks are 4-byte aligned).
const HEAP_CAPS_ALIGN: usize = 4;

// `IsrContextBox` does not over-align the allocation, so the type must not need more
// than `heap_caps_malloc` provides.
const _: () = assert!(core::mem::align_of::<IsrContext>() <= HEAP_CAPS_ALIGN);

/// Owning pointer to an [`IsrContext`] in internal RAM.
///
/// Like `Box<IsrContext>`, but the memory comes from `heap_caps_malloc` with `MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT`, which cannot return PSRAM.
/// Dropping it runs the context's destructor and calls `heap_caps_free`; teardown code that must leak holds it in a `ManuallyDrop` and simply does not drop it.
struct IsrContextBox {
    /// Non-null, aligned (see [`HEAP_CAPS_ALIGN`]), initialised, and owned.
    ptr: NonNull<IsrContext>,
}

impl IsrContextBox {
    /// Moves `value` into a fresh internal-RAM allocation.
    ///
    /// Returns `None` if no internal RAM is available; `value` is then dropped.
    fn new(value: IsrContext) -> Option<Self> {
        // SAFETY: plain allocation call; the size is that of `IsrContext`, and
        // the result is checked for NULL before use.
        let raw = unsafe {
            esp_idf_svc::sys::heap_caps_malloc(
                core::mem::size_of::<IsrContext>(),
                esp_idf_svc::sys::MALLOC_CAP_INTERNAL | esp_idf_svc::sys::MALLOC_CAP_8BIT,
            )
        };
        let ptr = NonNull::new(raw.cast::<IsrContext>())?;
        // SAFETY: `ptr` is a fresh allocation of `size_of::<IsrContext>()` bytes
        // aligned to at least `HEAP_CAPS_ALIGN`, which the const assertion above
        // shows is enough for `IsrContext`; nothing else refers to it, and it
        // holds no value that needs dropping.
        unsafe { ptr.as_ptr().write(value) };
        Some(Self { ptr })
    }

    /// Raw pointer to the context, with the provenance of the allocation.
    fn as_ptr(&self) -> *mut IsrContext {
        self.ptr.as_ptr()
    }
}

impl Deref for IsrContextBox {
    type Target = IsrContext;

    fn deref(&self) -> &IsrContext {
        // SAFETY: `ptr` is non-null, aligned and initialised (see `new`), and
        // stays allocated until `drop`, which needs `&mut self`.
        unsafe { self.ptr.as_ref() }
    }
}

impl Drop for IsrContextBox {
    fn drop(&mut self) {
        // SAFETY: `ptr` holds an initialised `IsrContext` allocated by
        // `heap_caps_malloc` in `new`, is dropped exactly once (here), and is
        // never used again. The destructor runs before the memory is freed.
        unsafe {
            core::ptr::drop_in_place(self.ptr.as_ptr());
            esp_idf_svc::sys::heap_caps_free(self.ptr.as_ptr().cast::<c_void>());
        }
    }
}

// SAFETY: `IsrContextBox` uniquely owns its `IsrContext` exactly as a
// `Box<IsrContext>` does, and `IsrContext` is `Send` (and `Sync`, above), so
// moving or sharing the owner across threads is as sound as for the `Box`.
unsafe impl Send for IsrContextBox {}
// SAFETY: as for `Send`; shared access only yields `&IsrContext`, which is `Sync`.
unsafe impl Sync for IsrContextBox {}

/// Waits until no ISR invocation is in flight, bounded by [`IDLE_SPIN_LIMIT`].
///
/// Returns `false` on timeout. The caller must have closed `ctx.gate` first,
/// otherwise a fresh invocation can start right after this returns.
fn wait_idle(ctx: &IsrContext) -> bool {
    for _ in 0..IDLE_SPIN_LIMIT {
        if ctx.busy.load(Ordering::SeqCst) == 0 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

/// ISR body — shared by both the A and B pin interrupts.
///
/// Placed inline into [`encoder_isr_trampoline`] (and thus into IRAM). Reads
/// the pin levels from the GPIO input register, feeds the quadrature decoder
/// and publishes the results through atomics. It performs no allocation, no
/// logging, no indexing and no checked arithmetic (each of which could pull in
/// a flash-resident call), takes no lock and never blocks.
///
/// Atomics are restricted to 32-bit `load` / `store`: on RISC-V without the
/// `A` extension (C3) those lower to plain accesses or to `__atomic_*_4`
/// helpers that ESP-IDF keeps in IRAM, whereas read-modify-write on narrower
/// types is not guaranteed to be.
#[inline(always)]
fn encoder_isr(ctx: &IsrContext) {
    ctx.busy.store(1, Ordering::SeqCst);
    if ctx.gate.load(Ordering::SeqCst) != 0 {
        let a = ctx.reg_a.is_high();
        let b = ctx.reg_b.is_high();

        // SAFETY: the gate is open and `busy` is already published, so under
        // the protocol on `IsrContext` the ISR is the sole accessor of
        // `decoder`. Only one core runs this ISR (the GPIO service routes every
        // pin interrupt to the core that installed it), so invocations do not
        // overlap each other either.
        let decoder = unsafe { &mut *ctx.decoder.get() };
        let _ = decoder.update(a, b);

        ctx.position.store(decoder.position(), Ordering::Relaxed);
        ctx.edges.store(decoder.edge_count(), Ordering::Relaxed);
        ctx.skipped
            .store(decoder.skipped_count(), Ordering::Relaxed);
        ctx.isr_count.store(
            ctx.isr_count.load(Ordering::Relaxed).wrapping_add(1),
            Ordering::Relaxed,
        );
    }
    ctx.busy.store(0, Ordering::Release);
}

/// C-ABI trampoline registered with `gpio_isr_handler_add` for both the A and
/// B pins.
///
/// It lives in `.iram1.rustyfarian_rotary_isr` (and, on Xtensa, its literal pool in `.iram1.rustyfarian_rotary_isr.literal`), which the ESP-IDF linker script places in `.iram0.text`.
/// The exported symbol name `rustyfarian_rotary_isr` is fixed so `just check-isr-placement` can find it; `#[inline(never)]` keeps it a real symbol.
///
/// # Safety
///
/// Called directly by the ESP-IDF GPIO ISR dispatcher on a hardware edge.
/// `arg` must be the `*mut c_void` produced from a live `&IsrContext` — the
/// same pointer is registered for both pins in `QuadratureEncoder::new_with_config`.
/// The referenced `IsrContext` must remain valid for every call to this
/// function until both pins have been disarmed and the teardown barriers
/// (gate/busy quiesce, plus IPC on dual-core) have completed;
/// `QuadratureEncoder::drop` upholds this ordering.
/// The body only reaches into `IsrContext` through atomics and, under the gate/busy protocol, the decoder; it allocates nothing and calls no blocking or non-reentrant ESP-IDF API.
///
/// `arg` may be NULL: ESP-IDF v6.1's `gpio_isr_loop` (`gpio.c` lines
/// 531-532, the same code as v5.3.3) tests `gpio_isr_func[n].fn != NULL` and
/// then calls `fn(gpio_isr_func[n].args)`, loading `fn` and `args` separately
/// with no lock, while `gpio_isr_handler_remove` (lines 608-619) nulls both
/// under a spinlock the dispatcher never takes. A remove that lands between
/// the two loads therefore yields a call with a NULL `arg`, which is ignored
/// here.
///
/// This safety argument depends on that `gpio.c` source and must be
/// re-verified on every ESP-IDF bump (`ESP_IDF_VERSION` in
/// `.cargo/config.toml`).
#[unsafe(link_section = ".iram1.rustyfarian_rotary_isr")]
#[unsafe(export_name = "rustyfarian_rotary_isr")]
#[inline(never)]
unsafe extern "C" fn encoder_isr_trampoline(arg: *mut c_void) {
    if arg.is_null() {
        // A NULL arg means `gpio_isr_handler_remove` raced the dispatcher's
        // separate `fn` / `args` loads.
        // There is no context to decode into, so there is nothing to do.
        return;
    }
    // SAFETY: `arg` is non-null and, per the contract above, points at a
    // live `IsrContext` (kept alive by the `Drop` barriers).
    let ctx = unsafe { &*arg.cast::<IsrContext>() };
    encoder_isr(ctx);
}

/// No-op callback for the IPC teardown barrier.
#[cfg(not(esp_idf_freertos_unicore))]
extern "C" fn noop_ipc(_arg: *mut c_void) {}

/// Waits until every GPIO ISR dispatch that was in flight on either core has
/// returned. Returns `true` if the barrier completed on both cores.
///
/// Why this is needed (ESP-IDF v6.1, `components/esp_driver_gpio/src/gpio.c`,
/// the same code as v5.3.3): `gpio_isr_loop` (lines 531-532) runs
/// `if (gpio_isr_func[n].fn != NULL) gpio_isr_func[n].fn(gpio_isr_func[n].args);`
/// with plain, lock-free, separate loads of `fn` and `args` and no copy.
/// `gpio_isr_handler_remove` (lines 608-619) only nulls them under
/// `gpio_spinlock`, which the dispatcher never takes. The ISR service runs on
/// the core of the first `gpio_install_isr_service` caller (lines 662-663),
/// and IDF does not expose that core id. So on a dual-core chip a `Drop` on
/// the *other* core can free the context after the ISR core has loaded `args`
/// but before the trampoline has executed its first store to `busy`, a window
/// the gate/busy handshake cannot see (an ISR that has not run yet has
/// published nothing).
///
/// The IPC task of a core only runs once any ISR in flight on that core has
/// returned, so a blocking no-op IPC call to each core proves no dispatch
/// that loaded the old `args` is still pending. Both cores are covered because
/// the ISR core is unknown; calling it for the current core from task context
/// is fine.
///
/// This argument depends on the `gpio.c` source above and must be re-verified
/// on every ESP-IDF bump (`ESP_IDF_VERSION` in `.cargo/config.toml`).
///
/// Must be called from task context with the scheduler running (not from an
/// ISR, not with the scheduler suspended).
#[cfg(not(esp_idf_freertos_unicore))]
fn ipc_isr_barrier() -> bool {
    let mut ok = true;
    for core in 0..2u32 {
        // SAFETY: `noop_ipc` is a `'static` `extern "C"` fn that ignores its
        // NULL argument; the call blocks until it has run on `core`.
        let ret = unsafe {
            esp_idf_svc::sys::esp_ipc_call_blocking(core, Some(noop_ipc), core::ptr::null_mut())
        };
        if ret != esp_idf_svc::sys::ESP_OK {
            log::error!("esp_ipc_call_blocking(core {core}) failed: {ret}");
            ok = false;
        }
    }
    ok
}

/// Single-core FreeRTOS build: the GPIO ISR service and `Drop` (task context)
/// share one core, so a task cannot run while a dispatch is mid-flight and
/// no cross-core barrier is needed.
#[cfg(esp_idf_freertos_unicore)]
fn ipc_isr_barrier() -> bool {
    true
}

/// Final step of teardown: closes the gate, waits out any in-flight ISR, then
/// frees the context, or leaks it if freeing cannot be proven safe.
///
/// - `disarmed`: both `gpio_intr_disable` and `gpio_isr_handler_remove`
///   succeeded for every pin that may have had a handler registered. If not,
///   the handler may still hold the old context pointer and the next edge
///   would read freed memory, so the context is leaked.
/// - `needs_ipc_barrier`: `false` only when no handler was ever registered
///   with the context pointer (nothing can dispatch to it), which lets the
///   constructor skip the IPC barrier.
///
/// Leaking one small allocation is always safe; freeing wrongly is not, so any
/// doubt leaks (logged at error level).
///
/// Must be called from task context, with the scheduler running, after the
/// pins have been disarmed. It must not be called inside a critical section,
/// with interrupts masked on either core, from an IPC callback, or with the
/// scheduler suspended: `esp_ipc_call_blocking` would block indefinitely.
fn release_ctx(ctx: &mut ManuallyDrop<IsrContextBox>, disarmed: bool, needs_ipc_barrier: bool) {
    // Close the gate: an ISR that still runs (or fires despite the disarm)
    // backs off without touching the decoder.
    ctx.gate.store(0, Ordering::SeqCst);

    if !disarmed {
        log::error!("rotary teardown: GPIO disarm failed; leaking the ISR context");
        return;
    }

    // Barrier 1: any invocation that already published `busy` has finished.
    if !wait_idle(ctx) {
        log::error!(
            "rotary teardown: ISR still busy after the spin limit; leaking the ISR context"
        );
        return;
    }

    // Barrier 2 (dual-core): covers a dispatch that loaded `args` but has not
    // yet published `busy`.
    if !needs_ipc_barrier || ipc_isr_barrier() {
        // SAFETY: every handler is removed, no ISR is in flight on any core,
        // and `release_ctx` is called at most once per context. This runs
        // `IsrContextBox::drop`, which drops the context and frees the memory.
        unsafe { ManuallyDrop::drop(ctx) };
    } else {
        // `Drop` cannot return an error. Freeing without the barrier risks a
        // use-after-free in ISR context, so leak.
        log::error!("rotary teardown: IPC barrier failed; leaking the ISR context");
    }
}

/// How this crate last installed the process-wide GPIO ISR service.
///
/// ESP-IDF offers no accessor for the flags an installed service uses, so the
/// only installation we can vouch for is one we made ourselves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IsrServiceState {
    /// Not installed by this crate with `ESP_INTR_FLAG_IRAM` (never installed,
    /// installed by this crate with flags `0`, or installed by other code).
    Unknown,
    /// Installed by this crate with `ESP_INTR_FLAG_IRAM`.
    OursIram,
}

/// Whether this build puts flash-resident calls on the ISR path.
///
/// At `opt-level = 0` (see build.rs) the atomics and `read_volatile` are
/// out-of-line calls.
/// Debug assertions add `core` UB-check calls: panic paths at opt-level 1 and
/// `s`, an out-of-line `read_volatile` at `z`.
/// Such an ISR must never be dispatched by a GPIO ISR service installed with
/// `ESP_INTR_FLAG_IRAM`.
const ISR_NOT_FLASH_FREE: bool = cfg!(any(opt_level_0, debug_assertions));

/// Guards [`IsrServiceState`]. Constructors run in task context, so a std
/// `Mutex` is fine; it is never touched from the ISR.
static ISR_SERVICE: Mutex<IsrServiceState> = Mutex::new(IsrServiceState::Unknown);

/// Installs the shared ESP-IDF GPIO ISR service, if not already installed.
///
/// Default mode (`iram == false`): installs with flags `0`;
/// `ESP_ERR_INVALID_STATE` is treated as success, since another driver (or a
/// previous `QuadratureEncoder`) already installed the service. In a build whose ISR
/// is flash-free, a default-mode encoder works on that service whatever its
/// flags.
/// In a build whose ISR is not flash-free ([`ISR_NOT_FLASH_FREE`]) no existing
/// service is accepted: only a service this very call installs with flags `0`
/// is known not to carry `ESP_INTR_FLAG_IRAM`, which would run the ISR with
/// the cache off. `ESP_ERR_INVALID_STATE` then fails with
/// [`EncoderError::IramIsrUnoptimisedBuild`].
/// No record of an earlier flags-`0` install is trusted, because the
/// application may have uninstalled that service and installed another since.
/// If it does so after this call, the handlers registered here are gone with
/// the old service, so the ISR is not dispatched by the new one.
///
/// IRAM mode (`iram == true`): installs with `ESP_INTR_FLAG_IRAM`.
/// `ESP_ERR_INVALID_STATE` is success only if this crate made the IRAM install
/// itself earlier; otherwise the already-installed service may have flags `0`
/// and the call fails with [`EncoderError::IsrServiceAlreadyInstalled`]
/// rather than silently running non-IRAM.
/// A service uninstalled behind this crate's back (`gpio_uninstall_isr_service`) while an IRAM install is recorded is not noticed here.
/// IDF offers no accessor for the installed flags, so the stale record cannot be told from a live one.
/// If nothing reinstalls the service, the following `gpio_isr_handler_add` fails with an [`EncoderError::Isr`]; if `esp-idf-hal` reinstalls it with flags `0`, IRAM mode runs on a non-IRAM service without an error.
/// The application therefore must not uninstall the service while IRAM mode is in use (see the module docs).
fn install_isr_service(iram: bool) -> Result<(), EncoderError> {
    if iram && ISR_NOT_FLASH_FREE {
        // `new_with_config` rejects this before touching anything; kept here
        // so the function is safe on its own.
        return Err(EncoderError::IramIsrUnoptimisedBuild);
    }

    let mut state = ISR_SERVICE.lock().unwrap_or_else(PoisonError::into_inner);

    if iram && *state == IsrServiceState::OursIram {
        // Our own IRAM install is still in place. Skipping the call avoids an
        // error-level log line from IDF for the tolerated second install.
        return Ok(());
    }

    let flags = if iram {
        esp_idf_svc::sys::ESP_INTR_FLAG_IRAM as i32
    } else {
        0
    };
    // SAFETY: `gpio_install_isr_service` takes an interrupt-allocation flags
    // bitmask (`0` selects the default flags). It has no pointer arguments
    // and no lifetime requirements beyond being called before
    // `gpio_isr_handler_add`, which is upheld by only calling it here, ahead
    // of `arm_gpio_isr`.
    let ret = unsafe { esp_idf_svc::sys::gpio_install_isr_service(flags) };

    if ret == esp_idf_svc::sys::ESP_OK {
        *state = if iram {
            IsrServiceState::OursIram
        } else {
            IsrServiceState::Unknown
        };
        Ok(())
    } else if ret == esp_idf_svc::sys::ESP_ERR_INVALID_STATE {
        if iram {
            Err(EncoderError::IsrServiceAlreadyInstalled)
        } else if ISR_NOT_FLASH_FREE {
            // The existing service may carry `ESP_INTR_FLAG_IRAM` (IDF cannot
            // say, and no earlier install of ours proves it is still the same
            // service), and this build's ISR calls flash-resident code.
            Err(EncoderError::IramIsrUnoptimisedBuild)
        } else {
            Ok(())
        }
    } else {
        Err(EncoderError::Isr {
            call: "gpio_install_isr_service",
            pin: -1,
            code: ret,
        })
    }
}

/// Failure from [`arm_gpio_isr`], recording whether a handler may have been
/// registered with the context pointer before the failure.
struct ArmFailure {
    error: EncoderError,
    /// `false` only if the failure happened before `gpio_isr_handler_add`
    /// stored the handler. In ESP-IDF v6.1 (as in v5.3.3) that call fails only
    /// in its two `GPIO_CHECK`s (`gpio.c:595-596`), before it stores the
    /// handler; like the other `gpio.c` arguments, re-verify on every ESP-IDF
    /// bump.
    handler_may_be_registered: bool,
}

/// Arms a persistent `AnyEdge` GPIO interrupt on `pin`, routing it to
/// `trampoline` with `ctx_ptr` as its `void*` argument.
///
/// Executes the ESP-IDF sequence `gpio_set_intr_type` →
/// `gpio_isr_handler_add` → `gpio_intr_enable`, returning on the first
/// failure.
///
/// # Safety
///
/// `ctx_ptr` must point to a live `IsrContext` that remains valid for as long
/// as this pin's interrupt stays armed, i.e. until [`disarm_gpio_isr`] is
/// called for the same pin. `trampoline` must be a valid, ISR-safe
/// `extern "C"` function pointer.
unsafe fn arm_gpio_isr(
    pin: i32,
    trampoline: unsafe extern "C" fn(*mut c_void),
    ctx_ptr: *mut c_void,
) -> Result<(), ArmFailure> {
    // SAFETY: `pin` is a valid GPIO number (captured from a live `PinDriver`
    // by the caller); this only writes hardware interrupt-configuration
    // registers for that pin.
    let ret = unsafe {
        esp_idf_svc::sys::gpio_set_intr_type(
            pin,
            esp_idf_svc::sys::gpio_int_type_t_GPIO_INTR_ANYEDGE,
        )
    };
    if ret != esp_idf_svc::sys::ESP_OK {
        return Err(ArmFailure {
            error: EncoderError::Isr {
                call: "gpio_set_intr_type",
                pin,
                code: ret,
            },
            handler_may_be_registered: false,
        });
    }

    // SAFETY: `trampoline` is a `'static` `extern "C"` fn satisfying the ISR
    // ABI; `ctx_ptr` is valid for the duration the caller's safety contract
    // guarantees (upheld by `QuadratureEncoder::new_with_config` / `QuadratureEncoder::drop`).
    let ret = unsafe { esp_idf_svc::sys::gpio_isr_handler_add(pin, Some(trampoline), ctx_ptr) };
    if ret != esp_idf_svc::sys::ESP_OK {
        return Err(ArmFailure {
            error: EncoderError::Isr {
                call: "gpio_isr_handler_add",
                pin,
                code: ret,
            },
            handler_may_be_registered: false,
        });
    }

    // SAFETY: enables the interrupt line just registered above on a valid
    // GPIO number; no aliasing or lifetime hazard.
    let ret = unsafe { esp_idf_svc::sys::gpio_intr_enable(pin) };
    if ret != esp_idf_svc::sys::ESP_OK {
        return Err(ArmFailure {
            error: EncoderError::Isr {
                call: "gpio_intr_enable",
                pin,
                code: ret,
            },
            handler_may_be_registered: true,
        });
    }

    log::debug!("GPIO {pin}: AnyEdge persistent ISR armed");
    Ok(())
}

/// Best-effort teardown of a single pin's `AnyEdge` ISR — the inverse of
/// [`arm_gpio_isr`]. Disables the interrupt, then removes the handler.
///
/// Returns `true` only if both ESP-IDF calls succeeded. Callers must not free
/// the context a failed pin was armed with.
///
/// Both ESP-IDF calls are idempotent, so this is safe to invoke on a pin that
/// was only *partially* armed (or never armed at all): if `arm_gpio_isr`
/// failed at its final `gpio_intr_enable` step, `gpio_isr_handler_add` had
/// already committed the handler, and this removes it. Failures are logged,
/// never masked — a warning on a never-armed pin is harmless diagnostic
/// noise.
///
/// # Safety
///
/// `pin` must be a valid GPIO number, or one that was previously passed to
/// [`arm_gpio_isr`].
#[must_use]
unsafe fn disarm_gpio_isr(pin: i32) -> bool {
    // SAFETY: disabling and removing an ISR handler on a pin that may or may
    // not currently have one registered is well-defined and idempotent in
    // ESP-IDF; both calls are safe to make from ordinary (non-ISR) context.
    let r1 = unsafe { esp_idf_svc::sys::gpio_intr_disable(pin) };
    let r2 = unsafe { esp_idf_svc::sys::gpio_isr_handler_remove(pin) };
    if r1 != esp_idf_svc::sys::ESP_OK || r2 != esp_idf_svc::sys::ESP_OK {
        log::warn!(
            "Encoder teardown (GPIO {pin}): gpio_intr_disable={r1} gpio_isr_handler_remove={r2}"
        );
    }
    r1 == esp_idf_svc::sys::ESP_OK && r2 == esp_idf_svc::sys::ESP_OK
}

/// Errors returned by [`Encoder::new`] / [`Encoder::new_with_config`] and
/// [`QuadratureEncoder::new`] / [`QuadratureEncoder::new_with_config`].
#[non_exhaustive]
#[derive(Debug)]
pub enum EncoderError {
    /// `steps_per_detent` was `0`. [`tamer::rotary::QuadratureDecoder::new`]
    /// panics on this value, so it is rejected here before construction.
    InvalidConfig,
    /// [`EncoderConfig::iram_isr`] was requested, but the process-wide GPIO ISR
    /// service is already installed and was not installed by this crate with
    /// `ESP_INTR_FLAG_IRAM`.
    ///
    /// ESP-IDF cannot report the flags of an installed service, so it may have been installed with flags `0` (for example by `esp-idf-hal`'s `PinDriver::enable_interrupt`, which installs it lazily) and an IRAM-safe encoder cannot be guaranteed.
    /// Create the IRAM-mode [`Encoder`] before any other GPIO interrupt user.
    IsrServiceAlreadyInstalled,
    /// This crate is built at `opt-level = 0` or with debug assertions, and the ISR could be dispatched by a GPIO ISR service installed with `ESP_INTR_FLAG_IRAM`.
    ///
    /// That is the case when [`EncoderConfig::iram_isr`] is requested, and also in default mode whenever the service already exists: ESP-IDF cannot report its flags, so it may carry the IRAM flag.
    /// An earlier flags-`0` install by this crate does not count, because the service may have been replaced since.
    /// In such a build default mode therefore works for one [`Encoder`] per installed service: the one whose construction installs it.
    /// At `opt-level = 0` `core` atomics and `read_volatile` are out-of-line calls into flash, and debug assertions add flash-resident UB-check calls, which an ISR serviced with the cache off must not make.
    /// Build with `--release`, or with an `opt-level` of 1 or more and `debug-assertions = false` for this crate.
    /// A profile override for this crate alone is enough, so the application itself can stay a debug build.
    IramIsrUnoptimisedBuild,
    /// No internal RAM was available for the ISR context.
    ///
    /// The context is allocated with `MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT`, because the ISR must reach it with the flash cache off and PSRAM is cache-mapped.
    /// No pin, allocation or global state is left behind.
    NoInternalMemory,
    /// Configuring a GPIO pin as an input (`PinDriver::input`) failed.
    Pin(EspError),
    /// A raw ESP-IDF ISR-management call failed.
    Isr {
        /// The name of the failing FFI call, e.g. `"gpio_isr_handler_add"`.
        call: &'static str,
        /// The GPIO number the call targeted, or `-1` for a call (such as
        /// `gpio_install_isr_service`) that is not specific to one pin.
        pin: i32,
        /// The raw `esp_err_t` status code ESP-IDF returned.
        code: esp_err_t,
    },
}

impl fmt::Display for EncoderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig => write!(
                f,
                "invalid encoder configuration: steps_per_detent must be greater than zero \
                 and both quadrature pins must be readable from the GPIO input register"
            ),
            Self::IsrServiceAlreadyInstalled => write!(
                f,
                "GPIO ISR service already installed (flags unknown); \
                 IRAM-safe mode needs to install it first"
            ),
            Self::IramIsrUnoptimisedBuild => write!(
                f,
                "this build's encoder ISR is not flash-free and the GPIO ISR service \
                 would be, or may be, installed with ESP_INTR_FLAG_IRAM: build with --release, \
                 or opt-level 1 or more and debug-assertions = false"
            ),
            Self::NoInternalMemory => write!(
                f,
                "no internal RAM available for the ISR context \
                 (MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)"
            ),
            Self::Pin(e) => write!(f, "GPIO pin configuration failed: {e}"),
            Self::Isr { call, pin, code } => {
                if *pin < 0 {
                    write!(f, "{call}() failed: esp_err_t {code}")
                } else {
                    write!(f, "{call}(GPIO{pin}) failed: esp_err_t {code}")
                }
            }
        }
    }
}

impl std::error::Error for EncoderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pin(e) => Some(e),
            Self::InvalidConfig
            | Self::IsrServiceAlreadyInstalled
            | Self::IramIsrUnoptimisedBuild
            | Self::NoInternalMemory
            | Self::Isr { .. } => None,
        }
    }
}

impl From<EspError> for EncoderError {
    fn from(e: EspError) -> Self {
        Self::Pin(e)
    }
}

/// Encoder configuration.
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct EncoderConfig {
    /// Valid quadrature transitions per physical detent.
    ///
    /// `4` for full-step EC11 encoders (most common, one count per click).
    /// `2` for half-step encoders (two counts per click — feels sluggish on
    /// a full-step encoder, so only use if the encoder has detents every
    /// 2 electrical transitions). Must be non-zero; `0` is rejected with
    /// [`EncoderError::InvalidConfig`].
    pub steps_per_detent: u8,
    /// Button debounce window in milliseconds.
    pub debounce_ms: u64,
    /// Minimum button hold duration in milliseconds to fire a long-press event.
    pub long_press_ms: u64,
    /// Maximum gap in milliseconds between two clicks to detect a double click.
    pub double_click_ms: u64,
    /// Install the GPIO ISR service with `ESP_INTR_FLAG_IRAM`, so quadrature
    /// edges are serviced while the flash cache is off (NVS / OTA writes).
    ///
    /// Defaults to `false`: the encoder then works on a service installed with
    /// any flags, but edges during a flash-cache-off window are deferred and
    /// may coalesce.
    ///
    /// The flag is process-global: setting this promises that *every* GPIO
    /// interrupt handler in the firmware is IRAM-safe. `esp-idf-hal`'s
    /// `PinDriver` handler is not. Construction fails with
    /// [`EncoderError::IsrServiceAlreadyInstalled`] if the service already
    /// exists and was not installed by this crate with the flag. Needs a build
    /// of this crate with `opt-level` 1 or more and debug assertions off;
    /// otherwise construction fails with [`EncoderError::IramIsrUnoptimisedBuild`].
    /// In such a build the default `false` also fails with that error when
    /// the service already exists, whoever installed it.
    /// See the [module docs](self).
    pub iram_isr: bool,
}

impl Default for EncoderConfig {
    /// EC11 full-step defaults: `steps_per_detent = 4`, `debounce_ms = 50`,
    /// `long_press_ms = 1000`, `double_click_ms = 300`, `iram_isr = false`.
    fn default() -> Self {
        Self {
            steps_per_detent: 4,
            debounce_ms: 50,
            long_press_ms: 1000,
            double_click_ms: 300,
            iram_isr: false,
        }
    }
}

/// Interrupt-driven rotary encoder with a button.
///
/// A [`QuadratureEncoder`] for the A/B pins plus a polled push button.
/// Quadrature decoding runs entirely inside a GPIO ISR shared by the A and B
/// pins (see the [module docs](self)); [`Encoder::update`] only polls the
/// button for debounce/click/long-press/double-click timing.
///
/// Wire only A and B? Use [`QuadratureEncoder`] directly.
pub struct Encoder<'d> {
    // Field declaration order is part of teardown, and `Encoder` has no `Drop`
    // of its own: `quad` is declared first, so its `Drop` (interrupts disarmed,
    // ISR context released) and its pins are dropped before the button.
    // The ISR never touches the button pin.
    quad: QuadratureEncoder<'d>,
    button: PinDriver<'d, Input>,
    button_sm: ButtonDecoder,
}

impl<'d> Encoder<'d> {
    /// Creates a new encoder with the default [`EncoderConfig`] (EC11
    /// full-step).
    ///
    /// # Errors
    ///
    /// See [`new_with_config`](Encoder::new_with_config).
    pub fn new(
        pin_a: impl InputPin + OutputPin + 'd,
        pin_b: impl InputPin + OutputPin + 'd,
        button: impl InputPin + OutputPin + 'd,
    ) -> Result<Self, EncoderError> {
        Self::new_with_config(pin_a, pin_b, button, EncoderConfig::default())
    }

    /// Creates a new encoder with a custom [`EncoderConfig`].
    ///
    /// Configures all three pins as inputs with an internal pull-up, seeds
    /// the [`QuadratureDecoder`] and [`ButtonDecoder`] from a *live* read of
    /// each pin (so a button already held at construction does not register
    /// a phantom press), and arms persistent `AnyEdge` interrupts on the A
    /// and B pins.
    ///
    /// # Errors
    ///
    /// The errors are those of
    /// [`QuadratureEncoder::new_with_config`], and
    /// [`EncoderError::Pin`] is also returned if configuring the button pin as
    /// an input fails.
    /// Configuration and IRAM-mode checks run before any pin is touched.
    ///
    /// # Panics
    ///
    /// Never panics: `steps_per_detent == 0` is validated and rejected
    /// before [`QuadratureDecoder::new`] (which would otherwise panic on
    /// that input) is called.
    ///
    /// # Operational notes
    ///
    /// See [`QuadratureEncoder::new_with_config`]; they apply unchanged.
    pub fn new_with_config(
        pin_a: impl InputPin + OutputPin + 'd,
        pin_b: impl InputPin + OutputPin + 'd,
        button: impl InputPin + OutputPin + 'd,
        config: EncoderConfig,
    ) -> Result<Self, EncoderError> {
        // Validate before touching any pin or shared state; the probe decoder
        // is discarded. `QuadratureEncoder` repeats both checks.
        QuadratureDecoder::try_new(true, true, config.steps_per_detent)
            .map_err(|_| EncoderError::InvalidConfig)?;

        // Reject before touching anything.
        if config.iram_isr && ISR_NOT_FLASH_FREE {
            return Err(EncoderError::IramIsrUnoptimisedBuild);
        }

        let button = PinDriver::input(button, Pull::Up)?;
        let quad = QuadratureEncoder::new_with_config(pin_a, pin_b, config)?;

        // Seed the button decoder from a live read, so a button already held
        // at construction does not register an artificial press.
        let button_pressed = button.is_low();
        Ok(Self {
            quad,
            button,
            button_sm: ButtonDecoder::new(
                button_pressed,
                config.debounce_ms,
                config.long_press_ms,
                config.double_click_ms,
            ),
        })
    }

    /// Polls the button for debounce/click/long-press/double-click timing.
    ///
    /// Quadrature decoding is handled entirely by the GPIO ISR; this method
    /// only reads the button pin and ticks the internal [`ButtonDecoder`].
    /// `now_ms` is a monotonic millisecond timestamp — pass the same clock
    /// consistently across calls. Call this regularly (the debounce/
    /// long-press/double-click windows are measured against `now_ms`, not
    /// against call frequency, but a gesture is only ever detected on a call
    /// to `update`).
    pub fn update(&mut self, now_ms: u64) -> Option<ButtonEvent> {
        let pressed = self.button.is_low();
        self.button_sm.update(pressed, now_ms)
    }

    /// Returns the current encoder position (a lock-free atomic load).
    #[must_use]
    pub fn position(&self) -> i32 {
        self.quad.position()
    }

    /// Overwrites the encoder position and clears the decoder's internal
    /// accumulator.
    ///
    /// See [`QuadratureEncoder::set_position`] for the ISR hold-off and its limits.
    pub fn set_position(&mut self, position: i32) {
        self.quad.set_position(position);
    }

    /// Resets the encoder position to zero.
    pub fn reset(&mut self) {
        self.quad.reset();
    }

    /// Returns the current debounced (stable) button-pressed state.
    #[must_use]
    pub fn is_button_pressed(&self) -> bool {
        self.button_sm.is_pressed()
    }

    /// Total ISR invocation count since the interrupts were armed.
    ///
    /// **Diagnostic only**; see [`QuadratureEncoder::isr_count`].
    #[must_use]
    pub fn isr_count(&self) -> u32 {
        self.quad.isr_count()
    }

    /// Number of A/B level changes fed to the decoder since construction.
    ///
    /// **Diagnostic only**; see [`QuadratureEncoder::edge_count`].
    #[must_use]
    pub fn edge_count(&self) -> u32 {
        self.quad.edge_count()
    }

    /// Number of samples that skipped a Gray-code state since construction.
    ///
    /// **Diagnostic only**; see [`QuadratureEncoder::skipped_count`].
    #[must_use]
    pub fn skipped_count(&self) -> u32 {
        self.quad.skipped_count()
    }

    /// Current level of the A pin (diagnostics).
    #[must_use]
    pub fn pin_a_is_high(&self) -> bool {
        self.quad.pin_a_is_high()
    }

    /// Current level of the B pin (diagnostics).
    #[must_use]
    pub fn pin_b_is_high(&self) -> bool {
        self.quad.pin_b_is_high()
    }
}

impl RotaryEncoder for Encoder<'_> {
    fn update(&mut self, now_ms: u64) -> Option<ButtonEvent> {
        Encoder::update(self, now_ms)
    }

    fn position(&self) -> i32 {
        Encoder::position(self)
    }

    fn set_position(&mut self, position: i32) {
        Encoder::set_position(self, position);
    }

    fn reset(&mut self) {
        Encoder::reset(self);
    }

    fn is_button_pressed(&self) -> bool {
        Encoder::is_button_pressed(self)
    }
}

/// Interrupt-driven quadrature decoder: the A/B pins and the GPIO ISR, no button.
///
/// This is the encoder for boards that wire only A and B.
/// [`Encoder`] is this type plus a polled push button.
///
/// Quadrature decoding runs entirely inside a GPIO ISR shared by the A and B
/// pins (see the [module docs](self)); there is nothing to poll.
/// Only the [`steps_per_detent`](EncoderConfig::steps_per_detent) and [`iram_isr`](EncoderConfig::iram_isr) fields of [`EncoderConfig`] are used; the button timings are ignored.
///
/// `pin_a` and `pin_b` are retained as fields to keep the GPIO pins
/// configured (input + pull-up) for the encoder's lifetime, and to serve the
/// [`pin_a_is_high`](QuadratureEncoder::pin_a_is_high) /
/// [`pin_b_is_high`](QuadratureEncoder::pin_b_is_high) diagnostic reads. Interrupts are
/// registered via raw ESP-IDF FFI, *not* `PinDriver::subscribe`, so these
/// `PinDriver`s must outlive the armed interrupts — [`Drop`] tears the
/// interrupts down before the pins (and the heap-allocated ISR context) are
/// released.
pub struct QuadratureEncoder<'d> {
    pin_a: PinDriver<'d, Input>,
    pin_b: PinDriver<'d, Input>,
    /// Heap-allocated (internal RAM) so its address is stable across
    /// `new_with_config` returning `Self` by value — see [`IsrContext`]. `ManuallyDrop` so
    /// [`Drop`] can leak it when the teardown barrier fails.
    ctx: ManuallyDrop<IsrContextBox>,
}

impl<'d> QuadratureEncoder<'d> {
    /// Creates a new quadrature encoder with the default [`EncoderConfig`] (EC11
    /// full-step).
    ///
    /// # Errors
    ///
    /// See [`new_with_config`](QuadratureEncoder::new_with_config).
    pub fn new(pin_a: impl InputPin + 'd, pin_b: impl InputPin + 'd) -> Result<Self, EncoderError> {
        Self::new_with_config(pin_a, pin_b, EncoderConfig::default())
    }

    /// Creates a new quadrature encoder with a custom [`EncoderConfig`].
    ///
    /// Configures both pins as inputs with an internal pull-up, seeds
    /// the [`QuadratureDecoder`] from a *live* read of each pin, and arms
    /// persistent `AnyEdge` interrupts on the A and B pins.
    ///
    /// # Errors
    ///
    /// Returns [`EncoderError::InvalidConfig`] if
    /// `config.steps_per_detent == 0`, or if a pin number cannot be read from
    /// the chip's GPIO input registers (a pin of 32 or more on C3 / C6).
    /// Returns [`EncoderError::IsrServiceAlreadyInstalled`] if
    /// `config.iram_isr` is set and the shared GPIO ISR service already exists
    /// without a known IRAM install by this crate. Returns
    /// [`EncoderError::IramIsrUnoptimisedBuild`] if this crate is built at
    /// `opt-level = 0` or with debug assertions and either `config.iram_isr`
    /// is set (checked before any pin, allocation or global state is touched)
    /// or the GPIO ISR service already exists and was not installed by this
    /// crate with flags `0`. Returns
    /// [`EncoderError::NoInternalMemory`] if the ISR context cannot be
    /// allocated in internal RAM. Returns [`EncoderError::Pin`] if
    /// configuring either pin as an input fails. Returns
    /// [`EncoderError::Isr`] if installing the shared ESP-IDF GPIO ISR
    /// service, or arming the interrupt on either the A or B pin, fails; on
    /// this path any interrupt already armed for this instance is disarmed
    /// before returning, so no dangling ISR registration is left behind.
    ///
    /// # Panics
    ///
    /// Never panics: `steps_per_detent == 0` is validated and rejected
    /// before [`QuadratureDecoder::new`] (which would otherwise panic on
    /// that input) is called.
    ///
    /// # Operational notes
    ///
    /// - **Startup edge window.** The A/B interrupts are published atomically
    ///   take effect only after *both* are armed: the ISR gate stays closed
    ///   until then, and any edge that occurs *during* construction is
    ///   deliberately ignored. If the knob is already turning while
    ///   `new`/`new_with_config` runs, that initial motion is not counted.
    ///   Once both pins are armed, the decoder is reseeded from the live A/B
    ///   levels while the task still owns it, and then the gate opens with a
    ///   `Release` store, so steady-state decoding stays correct — only
    ///   in-construction motion is dropped.
    /// - **IRAM mode is opt-in.** With `config.iram_isr == false` edges during
    ///   a flash-cache-disabled window (an NVS or OTA write) are deferred and
    ///   coalesced, so a detent may be dropped; with `true` they are serviced
    ///   from IRAM. See the [module docs](self) for the process-global
    ///   consequences.
    /// - **Memory.** The ISR context is a small allocation made with
    ///   `heap_caps_malloc(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)` in both
    ///   modes, so it is in internal RAM even with PSRAM in the allocator.
    /// - **Optimisation.** IRAM mode needs `opt-level` 1 or more for this
    ///   crate and debug assertions off; at `opt-level = 0` the ISR would
    ///   call flash-resident `core` atomics, and debug assertions add
    ///   flash-resident UB-check calls, so the request is rejected in both
    ///   builds. Default mode is allowed in such a build only when this
    ///   call installs the GPIO ISR service itself: one encoder, created
    ///   before any other GPIO interrupt user.
    pub fn new_with_config(
        pin_a: impl InputPin + 'd,
        pin_b: impl InputPin + 'd,
        config: EncoderConfig,
    ) -> Result<Self, EncoderError> {
        // Validate before touching any pin or shared state; the probe decoder
        // is discarded and the live one is seeded later.
        QuadratureDecoder::try_new(true, true, config.steps_per_detent)
            .map_err(|_| EncoderError::InvalidConfig)?;

        // Reject before touching anything. The default-mode half of this
        // guard (an existing service of unknown flags) is in
        // `install_isr_service`.
        if config.iram_isr && ISR_NOT_FLASH_FREE {
            return Err(EncoderError::IramIsrUnoptimisedBuild);
        }

        let pin_a = PinDriver::input(pin_a, Pull::Up)?;
        let pin_b = PinDriver::input(pin_b, Pull::Up)?;

        // `PinDriver::pin()` returns `PinId` (`u8`) in esp-idf-hal 0.46 through 0.48;
        // widen to `i32` for both the `IsrContext` field and the raw
        // ESP-IDF FFI calls below, which expect `gpio_num_t`.
        let num_a = i32::from(pin_a.pin());
        let num_b = i32::from(pin_b.pin());
        let (Some(reg_a), Some(reg_b)) = (PinReg::locate(num_a), PinReg::locate(num_b)) else {
            return Err(EncoderError::InvalidConfig);
        };

        // Read the initial A/B state before arming interrupts, to seed the
        // decoder from the live hardware state rather than an assumed one.
        let initial_a = pin_a.is_high();
        let initial_b = pin_b.is_high();
        log::debug!(
            "Encoder init: A(GPIO{num_a})={initial_a} B(GPIO{num_b})={initial_b} steps_per_detent={}",
            config.steps_per_detent
        );

        // Internal RAM by construction, see `IsrContextBox`. Allocated before
        // the service is installed so a failure leaves no global state behind;
        // the pin drivers drop on the early return.
        let ctx = IsrContextBox::new(IsrContext {
            decoder: UnsafeCell::new(QuadratureDecoder::new(
                initial_a,
                initial_b,
                config.steps_per_detent,
            )),
            position: AtomicI32::new(0),
            edges: AtomicU32::new(0),
            skipped: AtomicU32::new(0),
            isr_count: AtomicU32::new(0),
            gate: AtomicU32::new(0),
            busy: AtomicU32::new(0),
            reg_a,
            reg_b,
            pin_a: num_a,
            pin_b: num_b,
        })
        .ok_or(EncoderError::NoInternalMemory)?;

        install_isr_service(config.iram_isr)?;

        // From here on `ctx` is only released through `release_ctx`, which
        // waits out any in-flight ISR dispatch (or leaks) before freeing.
        let mut ctx = ManuallyDrop::new(ctx);

        // The pointer registered with ESP-IDF for both pins. The owner keeps
        // the heap allocation stable, so this pointer stays valid for as long
        // as `ctx` (ultimately `self.ctx`) is alive.
        let ctx_ptr = ctx.as_ptr().cast::<c_void>();

        log::debug!("Configuring encoder A (GPIO {num_a})...");
        // SAFETY: `ctx_ptr` points at `ctx`, which outlives the armed
        // interrupt (`QuadratureEncoder::drop` disarms both pins and waits out the
        // quiesce and IPC barriers before the context is freed).
        // `encoder_isr_trampoline` is a `'static` ISR-safe `extern "C"` fn.
        if let Err(e) = unsafe { arm_gpio_isr(num_a, encoder_isr_trampoline, ctx_ptr) } {
            // SAFETY: pin A was, at most, partially armed by the failed call
            // above; `disarm_gpio_isr` is idempotent and safe to call
            // regardless of how far arming got.
            let disarmed = unsafe { disarm_gpio_isr(num_a) };
            // `ArmFailure::handler_may_be_registered` is false only if arming
            // failed before `gpio_isr_handler_add` stored the handler;
            // otherwise keep the IPC barrier. With no handler registered nothing can dispatch to
            // `ctx`, so a failed disarm cannot leave a dangling pointer.
            let never_registered = !e.handler_may_be_registered;
            release_ctx(&mut ctx, disarmed || never_registered, !never_registered);
            return Err(e.error);
        }

        log::debug!("Configuring encoder B (GPIO {num_b})...");
        if let Err(e) = unsafe { arm_gpio_isr(num_b, encoder_isr_trampoline, ctx_ptr) } {
            // SAFETY: pin A was fully armed above and must be disarmed so no
            // dangling ISR fires on it after this constructor returns `Err`.
            // Pin B is disarmed defensively in case it was partially armed
            // (e.g. `gpio_isr_handler_add` succeeded but `gpio_intr_enable`
            // failed) — `disarm_gpio_isr` is idempotent either way.
            // Pin A's handler was registered, so the IPC barrier is required,
            // and the context is leaked unless both pins disarmed cleanly.
            let disarmed = unsafe { disarm_gpio_isr(num_a) & disarm_gpio_isr(num_b) };
            release_ctx(&mut ctx, disarmed, true);
            return Err(e.error);
        }

        // Open the gate only now that BOTH pins are fully armed.
        // Until then the ISR returns without touching the decoder, so any edge
        // that landed on the already-armed A pin while B was being configured
        // was dropped and the levels seeded before arming may be stale.
        // The task owns the decoder while the gate is closed, so reseed it
        // from the live levels and only then open the gate.
        //
        // SAFETY: `gate == 0` here (it is only opened below), so under the
        // protocol on `IsrContext` the ISR does not touch `decoder` and this
        // is the sole access. The `Release` store below publishes the reseed.
        unsafe {
            *ctx.decoder.get() =
                QuadratureDecoder::new(reg_a.is_high(), reg_b.is_high(), config.steps_per_detent);
        }
        ctx.position.store(0, Ordering::Relaxed);
        ctx.edges.store(0, Ordering::Relaxed);
        ctx.skipped.store(0, Ordering::Relaxed);
        ctx.gate.store(1, Ordering::Release);

        Ok(Self { pin_a, pin_b, ctx })
    }

    /// Returns the current encoder position (a lock-free atomic load).
    #[must_use]
    pub fn position(&self) -> i32 {
        self.ctx.position.load(Ordering::Relaxed)
    }

    /// Overwrites the encoder position and clears the decoder's internal
    /// accumulator.
    ///
    /// The ISR is held off while the decoder is rewritten: the gate is closed,
    /// an in-flight ISR invocation is waited out, the decoder and the position
    /// mirror are written, the remembered A/B levels are reseeded from the live
    /// pins, and the gate is reopened. [`position`](QuadratureEncoder::position) returns
    /// the new value immediately. Edges that arrive in that few-microsecond
    /// window are not decoded (the same behaviour as the constructor's
    /// startup window), which can at worst cost one detent.
    ///
    /// Do not call this from an ISR, with interrupts masked, or from a task
    /// that is the only thing able to let an ISR on the other core finish; if
    /// an invocation does not finish within the spin limit the call logs an
    /// error and leaves the position unchanged.
    pub fn set_position(&mut self, position: i32) {
        let ctx = &*self.ctx;
        ctx.gate.store(0, Ordering::SeqCst);
        if wait_idle(ctx) {
            // SAFETY: the gate is closed and `busy == 0` was observed after
            // closing it (both `SeqCst`), so the ISR is neither inside nor able
            // to enter its decoder section; `&mut self` excludes other task
            // callers. See the protocol on `IsrContext`.
            let decoder = unsafe { &mut *ctx.decoder.get() };
            decoder.set_position(position);
            decoder.resync(ctx.reg_a.is_high(), ctx.reg_b.is_high());
            ctx.position.store(position, Ordering::Relaxed);
        } else {
            log::error!("Encoder::set_position: ISR still busy after the spin limit; not applied");
        }
        ctx.gate.store(1, Ordering::Release);
    }

    /// Resets the encoder position to zero.
    pub fn reset(&mut self) {
        self.set_position(0);
    }

    /// Total ISR invocation count since the interrupts were armed.
    ///
    /// **Diagnostic only** — intended for bring-up (e.g. confirming edges are
    /// arriving) and not part of the semantic contract. It counts raw ISR
    /// entries, not detents, saturates by wrapping (`u32`), and its exact value
    /// may change between versions. Do not build application logic on it; use
    /// [`position`](QuadratureEncoder::position) for motion.
    #[must_use]
    pub fn isr_count(&self) -> u32 {
        self.ctx.isr_count.load(Ordering::Relaxed)
    }

    /// Number of A/B level changes fed to the decoder since construction.
    ///
    /// **Diagnostic only** — intended for bring-up (e.g. confirming edges are
    /// arriving) and not part of the semantic contract. It counts sampled
    /// level changes, not detents; edges that coincide or bounce between two
    /// ISR samples are not counted individually. It wraps (`u32`); take
    /// deltas with `wrapping_sub`. See [`QuadratureDecoder::edge_count`].
    #[must_use]
    pub fn edge_count(&self) -> u32 {
        self.ctx.edges.load(Ordering::Relaxed)
    }

    /// Number of samples that skipped a Gray-code state since construction.
    ///
    /// **Diagnostic only** — a growing count suggests ISR invocations were
    /// coalesced (for example by a flash-cache stall) and detents may be
    /// lost; contact bounce can also add to it. It wraps (`u32`); take deltas
    /// with `wrapping_sub`. See [`QuadratureDecoder::skipped_count`].
    #[must_use]
    pub fn skipped_count(&self) -> u32 {
        self.ctx.skipped.load(Ordering::Relaxed)
    }

    /// Current level of the A pin (diagnostics).
    #[must_use]
    pub fn pin_a_is_high(&self) -> bool {
        self.pin_a.is_high()
    }

    /// Current level of the B pin (diagnostics).
    #[must_use]
    pub fn pin_b_is_high(&self) -> bool {
        self.pin_b.is_high()
    }
}

impl Drop for QuadratureEncoder<'_> {
    /// Tears down the armed interrupts before the `PinDriver`s and the
    /// heap-allocated [`IsrContext`] are released.
    ///
    /// The order is load-bearing and closes a use-after-free race between the
    /// free and an ISR that may be mid-flight. (1) Close the gate
    /// (`gate = 0`), so a late dispatch no longer touches the decoder.
    /// (2) `gpio_intr_disable` and `gpio_isr_handler_remove` both pins
    /// (best-effort; failures are logged in [`disarm_gpio_isr`], since `Drop`
    /// cannot return `Result`). (3) Spin, bounded, until `busy == 0`.
    /// (4) On dual-core builds, a blocking no-op IPC call to each core.
    /// (5) Only then free the `IsrContext` (`heap_caps_free`).
    ///
    /// Verified against ESP-IDF v6.1 and v5.3.3 (`esp_driver_gpio/src/gpio.c`,
    /// v6.1 lines): `gpio_isr_loop` (lines 531-532) loads `fn` and `args`
    /// separately with no lock and copies nothing, and `gpio_isr_handler_remove`
    /// (lines 608-619) only nulls them under `gpio_spinlock`, which the
    /// dispatcher never takes.
    /// The ISR service runs on the core of the first `gpio_install_isr_service`
    /// caller (lines 662-663).
    /// This argument depends on that source and must be re-verified on every
    /// ESP-IDF bump (`ESP_IDF_VERSION` in `.cargo/config.toml`).
    /// Consequences:
    ///
    /// - The busy spin (3) proves no [`encoder_isr`] is *inside* its body. On
    ///   single-core chips (C3, C6) that is enough: `Drop` runs in task
    ///   context on the ISR core, so no dispatch can be half-way between
    ///   loading `args` and the trampoline's first store.
    /// - On dual-core chips (ESP32, S3) a dispatch on the other core may have
    ///   loaded `args` but not yet stored `busy`, which (3) cannot see. The
    ///   IPC barrier (4) closes this: a core's IPC task only runs after any
    ///   ISR in flight on it has returned.
    /// - A dispatch that loses the race the other way is called with a NULL
    ///   `args`, which [`encoder_isr_trampoline`] ignores.
    ///
    /// If either pin fails to disarm (the handler may still hold the context
    /// pointer), the ISR stays busy past the spin limit, or the IPC barrier
    /// fails, the `IsrContext` is deliberately leaked rather than freed, and
    /// an error is logged.
    ///
    /// `Drop` must run in task context with the FreeRTOS scheduler running. It
    /// must not run inside a critical section, with interrupts masked on
    /// either core, from an IPC callback, with the scheduler suspended, or
    /// during a panic unwind on the IPC task: `esp_ipc_call_blocking` would
    /// block indefinitely.
    fn drop(&mut self) {
        self.ctx.gate.store(0, Ordering::SeqCst);

        // SAFETY: `pin_a` / `pin_b` were successfully armed together in
        // `new_with_config` — a construction failure tears itself down and
        // never produces a `QuadratureEncoder` — so both are valid,
        // previously-armed GPIO numbers.
        let disarmed = unsafe { disarm_gpio_isr(self.ctx.pin_a) & disarm_gpio_isr(self.ctx.pin_b) };

        // Quiesce, IPC barrier, then free (or leak on disarm/barrier
        // failure) — see the doc comment above.
        release_ctx(&mut self.ctx, disarmed, true);
    }
}
