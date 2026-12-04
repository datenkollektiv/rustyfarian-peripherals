//! Interrupt-driven rotary-encoder driver — [`Encoder`].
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
//! # IRAM caveat (known v1 limitation)
//!
//! [`encoder_isr_trampoline`] is *not* IRAM-resident, and this driver installs
//! the GPIO ISR service *without* `ESP_INTR_FLAG_IRAM`. ESP-IDF masks every
//! non-IRAM interrupt while the flash cache is disabled (an NVS or OTA write),
//! so edges arriving in that window are **deferred, not executed from flash**:
//! the GPIO status bit latches and the handler runs once the cache is back.
//! Several edges in one window coalesce into a single sample, so the decoder
//! may drop or misread a detent during a flash write — a glitch, not a crash.
//!
//! It *does* crash if the shared GPIO ISR service was installed with
//! `ESP_INTR_FLAG_IRAM` by other code before this driver ran (the flag is
//! process-global and first-caller-wins): the flash-resident handler then
//! executes with the cache off. `esp-idf-hal` defaults that flag to `0`; do
//! not enable it elsewhere in an application that also uses this encoder.
//! An IRAM-safe variant is roadmapped as an opt-in follow-up.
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
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

use esp_idf_hal::gpio::{Input, InputPin, OutputPin, PinDriver, Pull};
use esp_idf_hal::interrupt::IsrCriticalSection;
use esp_idf_sys::{esp_err_t, EspError};

use tamer::button::ButtonDecoder;
pub use tamer::button::ButtonEvent;
use tamer::rotary::QuadratureDecoder;
pub use tamer::rotary::{EncoderDirection, NoopRotaryEncoder, RotaryEncoder};

/// A value guarded by an ISR-safe [`IsrCriticalSection`].
///
/// This is deliberately *not* `critical_section::Mutex`: on ESP-IDF the
/// `critical-section` provider (`esp-idf-hal`'s `EspCriticalSection`, enabled
/// via `esp-idf-svc`'s `critical-section` feature) is a FreeRTOS recursive
/// mutex. Taking or giving it from an ISR is invalid — the ISR acts as
/// whichever task it interrupted, so it can block inside the ISR, wake a
/// waiting task from ISR context (the `xTaskRemoveFromEventList` crash seen on
/// ESP32-S3), or "recursively" re-enter a section the interrupted task holds.
///
/// [`IsrCriticalSection`] masks interrupts on the calling core and, on
/// dual-core chips, also takes a `portMUX_TYPE` spinlock
/// (`xPortEnterCriticalTimeout` / `vPortExitCritical`, the functions behind
/// `portENTER_CRITICAL_ISR`); on C3 / C6 (no mux branch in esp-idf-hal) it only
/// masks interrupts (`vPortEnterCritical`). Both are valid in ISR and task context. While a task
/// holds it, the ISR cannot run on that core; while the ISR holds it, a task
/// (or ISR) on the other core spins until it is released.
///
/// The section nests on the same core, so [`lock`](Self::lock) must never be
/// called re-entrantly on the same instance (that would alias the `&mut T`).
/// No closure in this module calls it again.
struct IsrLocked<T> {
    cs: IsrCriticalSection,
    value: UnsafeCell<T>,
}

// SAFETY: every access to `value` goes through `lock`, which holds `cs` and is
// therefore mutually exclusive across cores and against ISRs on the same core.
unsafe impl<T: Send> Sync for IsrLocked<T> {}

impl<T> IsrLocked<T> {
    fn new(value: T) -> Self {
        Self {
            cs: IsrCriticalSection::new(),
            value: UnsafeCell::new(value),
        }
    }

    /// Runs `f` with exclusive access to the value, inside the critical
    /// section. Keep `f` short: interrupts are masked on this core for its
    /// whole duration.
    fn lock<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let _guard = self.cs.enter();
        // SAFETY: `cs` is held for the lifetime of this borrow, and `lock` is
        // never called re-entrantly (see the type docs).
        f(unsafe { &mut *self.value.get() })
    }
}

/// Per-instance state shared between the GPIO ISR and the owning [`Encoder`].
///
/// Allocated once on the heap (`Box<IsrContext>`) so its address is stable
/// for the lifetime of the armed interrupts: a `*mut c_void` pointer to this
/// struct is registered with `gpio_isr_handler_add` for both the A and B
/// pins. It must never be embedded by value in [`Encoder`], because
/// `Encoder::new_with_config` returning `Self` by value would move it and
/// invalidate the pointer already handed to ESP-IDF.
struct IsrContext {
    /// The quadrature decoder, guarded by an ISR-safe critical section so the
    /// ISR and (via [`Encoder::set_position`] / [`Encoder::reset`]) the main
    /// task never observe a torn update. The ISR's whole body runs inside this
    /// lock, which is what makes it the teardown barrier in `release_ctx`.
    decoder: IsrLocked<QuadratureDecoder>,
    /// Accumulated encoder position, mirrored out of `decoder` on every
    /// confirmed detent so [`Encoder::position`] is a lock-free atomic load.
    position: AtomicI32,
    /// Total ISR invocations since the interrupts were armed (diagnostics).
    isr_count: AtomicU32,
    /// Tombstone flag: `false` before both pins are fully armed and after
    /// [`Encoder::drop`] begins teardown. The ISR checks this first and
    /// returns immediately when `false`, so it never touches `decoder` /
    /// `position` / `isr_count` outside the window in which they are known
    /// to be alive and consistent.
    armed: AtomicBool,
    /// GPIO number of the A pin, captured at construction.
    pin_a: i32,
    /// GPIO number of the B pin, captured at construction.
    pin_b: i32,
}

/// ISR body — shared by both the A and B pin interrupts.
///
/// Reads current GPIO levels via `gpio_get_level` (safe in ISR context),
/// feeds the quadrature decoder, and mirrors any confirmed detent onto the
/// atomic position counter. Performs no allocation, no clock reads, and no
/// blocking calls; the lock can briefly spin while task code on the other core
/// holds it (a few instructions in `set_position` or the teardown barrier).
///
/// The entire body — the tombstone check *and* every subsequent touch of
/// `ctx` — runs inside a single `ctx.decoder.lock` call. This is
/// load-bearing, not just a locking convenience for `decoder`: [`Drop`]'s
/// teardown barrier is itself a `ctx.decoder.lock(|_| {})` call, and the
/// [`IsrLocked`] section is mutually exclusive across cores. Keeping every
/// access to `ctx` inside the same section means the `Drop` barrier cannot
/// return — and therefore cannot let `ctx` be freed — while any invocation of
/// this function that has already entered the section is still running.
/// Splitting `ctx` accesses across multiple sections (or leaving any of them
/// outside one entirely) would reopen a window in which `Drop` observes no
/// contention, frees `ctx`, and a not-yet-finished ISR invocation then
/// touches freed memory.
///
/// It must never use `critical_section::with`: on ESP-IDF that is a FreeRTOS
/// mutex and is not ISR-safe (see [`IsrLocked`]).
fn encoder_isr(ctx: &IsrContext) {
    ctx.decoder.lock(|decoder| {
        // Tombstone check: bail out before touching anything else if the
        // `Encoder` is not yet fully armed or is mid-teardown.
        if !ctx.armed.load(Ordering::Acquire) {
            return;
        }

        // SAFETY: gpio_get_level reads a GPIO input-level hardware register
        // directly; this is safe to call from interrupt context. `ctx.pin_a`
        // / `ctx.pin_b` are valid GPIO numbers captured from live
        // `PinDriver`s in `Encoder::new_with_config`, before either
        // interrupt was armed.
        let a = unsafe { esp_idf_svc::sys::gpio_get_level(ctx.pin_a) } != 0;
        let b = unsafe { esp_idf_svc::sys::gpio_get_level(ctx.pin_b) } != 0;

        // The mirror's `fetch_add` / `fetch_sub` wrap like the decoder's position.
        if let Some(direction) = decoder.update(a, b) {
            match direction {
                EncoderDirection::Clockwise => {
                    ctx.position.fetch_add(1, Ordering::Relaxed);
                }
                EncoderDirection::CounterClockwise => {
                    ctx.position.fetch_sub(1, Ordering::Relaxed);
                }
            }
        }

        ctx.isr_count.fetch_add(1, Ordering::Relaxed);
    });
}

/// C-ABI trampoline registered with `gpio_isr_handler_add` for both the A and
/// B pins.
///
/// # Safety
///
/// Called directly by the ESP-IDF GPIO ISR dispatcher on a hardware edge.
/// `arg` must be the `*mut c_void` produced from a live `&IsrContext` — the
/// same pointer is registered for both pins in `Encoder::new_with_config`.
/// The referenced `IsrContext` must remain valid for every call to this
/// function until both pins have been disarmed and the teardown barriers
/// (critical section, plus IPC on dual-core) have completed;
/// `Encoder::drop` upholds this
/// ordering. The function body only reaches into `IsrContext` through
/// atomics and an ISR-safe [`IsrLocked`] section, allocates nothing, and calls no
/// blocking or non-reentrant ESP-IDF API, so it is safe to execute in
/// interrupt context.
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
/// but before it has entered [`encoder_isr`]'s critical section, a window the
/// lock barrier cannot see.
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

/// Final step of teardown: publishes the tombstone, waits out any in-flight
/// ISR, then frees the context, or leaks it if freeing cannot be proven safe.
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
fn release_ctx(ctx: &mut ManuallyDrop<Box<IsrContext>>, disarmed: bool, needs_ipc_barrier: bool) {
    // Tombstone: an ISR that still runs (or fires despite the disarm) sees
    // `armed == false` and returns without touching the context.
    ctx.armed.store(false, Ordering::Release);

    if !disarmed {
        log::error!("rotary teardown: GPIO disarm failed; leaking the ISR context");
        return;
    }

    // Barrier 1 (single-core argument, defence in depth on dual-core): cannot
    // return until any `encoder_isr` already inside its single `IsrLocked`
    // section has exited. On dual-core this spins (interrupts masked on this
    // core) rather than blocking, so the ISR never has to wake a task.
    ctx.decoder.lock(|_| {});

    // Barrier 2 (dual-core): covers a dispatch that loaded `args` but has not
    // yet entered `encoder_isr`'s critical section.
    if !needs_ipc_barrier || ipc_isr_barrier() {
        // SAFETY: every handler is removed, no ISR is in flight on any core,
        // and `release_ctx` is called at most once per context.
        unsafe { ManuallyDrop::drop(ctx) };
    } else {
        // `Drop` cannot return an error. Freeing without the barrier risks a
        // use-after-free in ISR context, so leak.
        log::error!("rotary teardown: IPC barrier failed; leaking the ISR context");
    }
}

/// Installs the shared ESP-IDF GPIO ISR service, if not already installed.
///
/// `ESP_ERR_INVALID_STATE` is treated as success: it means another driver
/// (or a previous `Encoder`) already installed the process-wide service.
fn install_isr_service() -> Result<(), EncoderError> {
    // SAFETY: `gpio_install_isr_service` takes an interrupt-allocation flags
    // bitmask (`0` selects the default flags). It has no pointer arguments
    // and no lifetime requirements beyond being called before
    // `gpio_isr_handler_add`, which is upheld by only calling it here, ahead
    // of `arm_gpio_isr`.
    let ret = unsafe { esp_idf_svc::sys::gpio_install_isr_service(0) };
    if ret != esp_idf_svc::sys::ESP_OK && ret != esp_idf_svc::sys::ESP_ERR_INVALID_STATE {
        return Err(EncoderError::Isr {
            call: "gpio_install_isr_service",
            pin: -1,
            code: ret,
        });
    }
    Ok(())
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
    // guarantees (upheld by `Encoder::new_with_config` / `Encoder::drop`).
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

    log::info!("GPIO {pin}: AnyEdge persistent ISR armed");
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

/// Errors returned by [`Encoder::new`] / [`Encoder::new_with_config`].
#[non_exhaustive]
#[derive(Debug)]
pub enum EncoderError {
    /// `steps_per_detent` was `0`. [`tamer::rotary::QuadratureDecoder::new`]
    /// panics on this value, so it is rejected here before construction.
    InvalidConfig,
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
                "invalid encoder configuration: steps_per_detent must be greater than zero"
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
            Self::InvalidConfig | Self::Isr { .. } => None,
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
}

impl Default for EncoderConfig {
    /// EC11 full-step defaults: `steps_per_detent = 4`, `debounce_ms = 50`,
    /// `long_press_ms = 1000`, `double_click_ms = 300`.
    fn default() -> Self {
        Self {
            steps_per_detent: 4,
            debounce_ms: 50,
            long_press_ms: 1000,
            double_click_ms: 300,
        }
    }
}

/// Interrupt-driven rotary encoder with a button.
///
/// Quadrature decoding runs entirely inside a GPIO ISR shared by the A and B
/// pins (see the [module docs](self)); [`Encoder::update`] only polls the
/// button for debounce/click/long-press/double-click timing.
///
/// `pin_a` and `pin_b` are retained as fields to keep the GPIO pins
/// configured (input + pull-up) for the encoder's lifetime, and to serve the
/// [`pin_a_is_high`](Encoder::pin_a_is_high) /
/// [`pin_b_is_high`](Encoder::pin_b_is_high) diagnostic reads. Interrupts are
/// registered via raw ESP-IDF FFI, *not* `PinDriver::subscribe`, so these
/// `PinDriver`s must outlive the armed interrupts — [`Drop`] tears the
/// interrupts down before the pins (and the heap-allocated ISR context) are
/// released.
pub struct Encoder<'d> {
    pin_a: PinDriver<'d, Input>,
    pin_b: PinDriver<'d, Input>,
    button: PinDriver<'d, Input>,
    button_sm: ButtonDecoder,
    /// Heap-allocated so its address is stable across `new_with_config`
    /// returning `Self` by value — see [`IsrContext`]. `ManuallyDrop` so
    /// [`Drop`] can leak it when the teardown barrier fails.
    ctx: ManuallyDrop<Box<IsrContext>>,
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
    /// Returns [`EncoderError::InvalidConfig`] if
    /// `config.steps_per_detent == 0`. Returns [`EncoderError::Pin`] if
    /// configuring any of the three pins as an input fails. Returns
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
    ///   only after *both* are armed (see the `armed` tombstone); any edge that
    ///   occurs *during* construction is deliberately ignored. If the knob is
    ///   already turning while `new`/`new_with_config` runs, that initial motion
    ///   is not counted. The decoder is reseeded from the live A/B level in the
    ///   same critical section that publishes `armed`, so steady-state decoding
    ///   stays correct — only in-construction motion is dropped.
    /// - **Not IRAM-safe (v1).** Edges during a flash-cache-disabled window
    ///   (an NVS or OTA write) are deferred and coalesced, so a detent may be
    ///   dropped; the device only crashes if the GPIO ISR service was
    ///   installed with `ESP_INTR_FLAG_IRAM` elsewhere — see the [`rotary`
    ///   module docs](crate::rotary) for the full caveat.
    pub fn new_with_config(
        pin_a: impl InputPin + OutputPin + 'd,
        pin_b: impl InputPin + OutputPin + 'd,
        button: impl InputPin + OutputPin + 'd,
        config: EncoderConfig,
    ) -> Result<Self, EncoderError> {
        // Validate before touching any pin or shared state; the probe decoder
        // is discarded and the live one is seeded later.
        QuadratureDecoder::try_new(true, true, config.steps_per_detent)
            .map_err(|_| EncoderError::InvalidConfig)?;

        let pin_a = PinDriver::input(pin_a, Pull::Up)?;
        let pin_b = PinDriver::input(pin_b, Pull::Up)?;
        let button = PinDriver::input(button, Pull::Up)?;

        // `PinDriver::pin()` returns `PinId` (`u8`) in esp-idf-hal 0.46 through 0.48;
        // widen to `i32` for both the `IsrContext` field and the raw
        // ESP-IDF FFI calls below, which expect `gpio_num_t`.
        let num_a = i32::from(pin_a.pin());
        let num_b = i32::from(pin_b.pin());

        // Read the initial A/B state before arming interrupts, to seed the
        // decoder from the live hardware state rather than an assumed one.
        let initial_a = pin_a.is_high();
        let initial_b = pin_b.is_high();
        log::info!(
            "Encoder init: A(GPIO{num_a})={initial_a} B(GPIO{num_b})={initial_b} steps_per_detent={}",
            config.steps_per_detent
        );

        let ctx = Box::new(IsrContext {
            decoder: IsrLocked::new(QuadratureDecoder::new(
                initial_a,
                initial_b,
                config.steps_per_detent,
            )),
            position: AtomicI32::new(0),
            isr_count: AtomicU32::new(0),
            armed: AtomicBool::new(false),
            pin_a: num_a,
            pin_b: num_b,
        });

        install_isr_service()?;

        // From here on `ctx` is only released through `release_ctx`, which
        // waits out any in-flight ISR dispatch (or leaks) before freeing.
        let mut ctx = ManuallyDrop::new(ctx);

        // The pointer registered with ESP-IDF for both pins. Taken from the
        // `Box`'s referent (not `Box::into_raw`) — the `Box` field on
        // `Encoder` keeps ownership and its heap allocation stable, so this
        // pointer stays valid for as long as `ctx` (ultimately `self.ctx`)
        // is alive.
        let ctx_ptr = core::ptr::from_ref::<IsrContext>(&**ctx) as *mut c_void;

        log::info!("Configuring encoder A (GPIO {num_a})...");
        // SAFETY: `ctx_ptr` points at `ctx`, which outlives the armed
        // interrupt (`Encoder::drop` disarms both pins and waits out the
        // lock and IPC barriers before the `Box` is freed).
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

        log::info!("Configuring encoder B (GPIO {num_b})...");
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

        // Publish `armed = true` only now that BOTH pins are fully armed.
        // The ISR's tombstone check (`if !armed { return }`) must never
        // observe `true` before both interrupts are ready to be serviced;
        // any edge that lands on the already-armed A pin while B is still
        // being configured is dropped by that check, so the decoder levels
        // seeded before arming may be stale by now.
        //
        // Re-read the live levels and reseed the decoder in the SAME
        // critical section that publishes `armed`, so no ISR can interleave
        // between the reseed and the publish (the ISR's whole body is one
        // critical section too). A fresh decoder is fine here: position and
        // the skipped-step state are still zero, and the atomic mirror is 0.
        ctx.decoder.lock(|decoder| {
            // SAFETY: same rationale as `encoder_isr` — `gpio_get_level`
            // reads an input-level register and `num_a` / `num_b` are valid
            // GPIO numbers taken from live `PinDriver`s.
            let a = unsafe { esp_idf_svc::sys::gpio_get_level(num_a) } != 0;
            let b = unsafe { esp_idf_svc::sys::gpio_get_level(num_b) } != 0;
            *decoder = QuadratureDecoder::new(a, b, config.steps_per_detent);
            ctx.position.store(0, Ordering::Relaxed);
            ctx.armed.store(true, Ordering::Release);
        });

        // Seed the button decoder from a live read, so a button already held
        // at construction does not register an artificial press.
        let button_pressed = button.is_low();
        Ok(Self {
            pin_a,
            pin_b,
            button,
            button_sm: ButtonDecoder::new(
                button_pressed,
                config.debounce_ms,
                config.long_press_ms,
                config.double_click_ms,
            ),
            ctx,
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
        self.ctx.position.load(Ordering::Relaxed)
    }

    /// Overwrites the encoder position and clears the decoder's internal
    /// accumulator.
    ///
    /// The atomic mirror and the decoder are written in one critical section
    /// so the ISR cannot interleave and leave a permanent offset between them.
    pub fn set_position(&mut self, position: i32) {
        self.ctx.decoder.lock(|decoder| {
            self.ctx.position.store(position, Ordering::Relaxed);
            decoder.set_position(position);
        });
    }

    /// Resets the encoder position to zero.
    pub fn reset(&mut self) {
        self.set_position(0);
    }

    /// Returns the current debounced (stable) button-pressed state.
    #[must_use]
    pub fn is_button_pressed(&self) -> bool {
        self.button_sm.is_pressed()
    }

    /// Total ISR invocation count since the interrupts were armed.
    ///
    /// **Diagnostic only** — intended for bring-up (e.g. confirming edges are
    /// arriving) and not part of the semantic contract. It counts raw ISR
    /// entries, not detents, saturates by wrapping (`u32`), and its exact value
    /// may change between versions. Do not build application logic on it; use
    /// [`position`](Encoder::position) for motion.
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
        self.ctx.decoder.lock(|d| d.edge_count())
    }

    /// Number of samples that skipped a Gray-code state since construction.
    ///
    /// **Diagnostic only** — a growing count suggests ISR invocations were
    /// coalesced (for example by a flash-cache stall) and detents may be
    /// lost; contact bounce can also add to it. It wraps (`u32`); take deltas
    /// with `wrapping_sub`. See [`QuadratureDecoder::skipped_count`].
    #[must_use]
    pub fn skipped_count(&self) -> u32 {
        self.ctx.decoder.lock(|d| d.skipped_count())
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

impl Drop for Encoder<'_> {
    /// Tears down the armed interrupts before the `PinDriver`s and the
    /// heap-allocated [`IsrContext`] are released.
    ///
    /// The order is load-bearing and closes a use-after-free race between the
    /// free and an ISR that may be mid-flight. (1) `gpio_intr_disable` both
    /// pins, (2) `gpio_isr_handler_remove` both pins (best-effort; failures
    /// are logged in [`disarm_gpio_isr`], since `Drop` cannot return
    /// `Result`), (3) store `armed = false` and take a
    /// `ctx.decoder.lock(|_| {})` barrier, (4) on dual-core builds, a
    /// blocking no-op IPC call to each core, (5) only then free the
    /// `Box<IsrContext>`.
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
    /// - The lock barrier (3) proves no [`encoder_isr`] is *inside* its
    ///   [`IsrLocked`] section. On single-core chips (C3, C6) that is enough:
    ///   `Drop` runs in task context on the ISR core, so no dispatch can be
    ///   half-way between loading `args` and entering `encoder_isr`.
    /// - On dual-core chips (ESP32, S3) a dispatch on the other core may have
    ///   loaded `args` but not yet entered the critical section, which barrier
    ///   (3) cannot see. The IPC barrier (4) closes this: a core's IPC task
    ///   only runs after any ISR in flight on it has returned.
    /// - A dispatch that loses the race the other way is called with a NULL
    ///   `args`, which [`encoder_isr_trampoline`] ignores.
    ///
    /// If either pin fails to disarm (the handler may still hold the context
    /// pointer) or the IPC barrier fails, the `IsrContext` is deliberately
    /// leaked rather than freed, and an error is logged.
    ///
    /// `Drop` must run in task context with the FreeRTOS scheduler running. It
    /// must not run inside a critical section, with interrupts masked on
    /// either core, from an IPC callback, with the scheduler suspended, or
    /// during a panic unwind on the IPC task: `esp_ipc_call_blocking` would
    /// block indefinitely.
    fn drop(&mut self) {
        // SAFETY: `pin_a` / `pin_b` were successfully armed together in
        // `new_with_config` — a construction failure tears itself down and
        // never produces an `Encoder` — so both are valid, previously-armed
        // GPIO numbers.
        let disarmed = unsafe { disarm_gpio_isr(self.ctx.pin_a) & disarm_gpio_isr(self.ctx.pin_b) };

        // Tombstone, lock barrier, IPC barrier, then free (or
        // leak on disarm/barrier failure) — see the doc comment above.
        release_ctx(&mut self.ctx, disarmed, true);
    }
}
