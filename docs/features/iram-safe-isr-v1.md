# Feature: IRAM-Safe Interrupt Handler v1

**Status:** Implemented on the ESP-IDF tier as opt-in (`EncoderConfig::iram_isr`); not yet validated on hardware.
Host checks and the ESP-IDF builds pass; the device placement check, the bench gates under NVS and OTA writes, and the patch release are open.

## Problem

The ISR in `rustyfarian_esp_idf_peripherals::rotary::Encoder` is **not IRAM-resident**, and the driver installs the GPIO ISR service with flags `0` (no `ESP_INTR_FLAG_IRAM`).

Actual behaviour today (verified against ESP-IDF v5.3.2 and esp-idf-hal 0.47.0, 2026-10-24; the GPIO and IPC sources were re-checked against v6.1 on 2026-11-12; `IsrCriticalSection` re-read at esp-idf-hal 0.48.0 on 2026-12-04, bodies unchanged):

- ESP-IDF calls `esp_intr_noniram_disable()` before every flash-cache-off window (NVS write, OTA sector erase/write, SPIFFS).
  - Non-IRAM interrupts — including ours — are masked for the duration.
- The GPIO status bit latches, so the handler runs once the cache is back.
  - Several edges in one window coalesce into a single sample.
  - The decoder sees a skipped quadrature state and drops or misreads a detent.
  - **This is a glitch, not a crash.**
- It **does** crash if other code installs the shared GPIO ISR service with `ESP_INTR_FLAG_IRAM` first.
  - The flag is process-global and first-caller-wins.
  - Our flash-resident trampoline would then run with the cache off.
  - esp-idf-hal defaults the flag to `0`, so nothing in the current ecosystem triggers this.

Flash-resident pieces on the current ISR path, each of which must go before the IRAM flag can be set:

| Piece                                    | Where it lives                                      | Why it is flash-resident                                                                |
|:-----------------------------------------|:----------------------------------------------------|:----------------------------------------------------------------------------------------|
| `encoder_isr_trampoline` / `encoder_isr` | esp-idf tier `.text`                                | No `#[link_section]`.                                                                   |
| `QuadratureDecoder::update`              | `tamer` `.text`                                     | Monomorphic, not `#[inline(always)]`.                                                   |
| `QUAD_TABLE`                             | `tamer` `.rodata` → flash DROM                      | `static` lookup table.                                                                  |
| `gpio_get_level`                         | ESP-IDF `esp_driver_gpio`                           | Plain function; `CONFIG_GPIO_CTRL_FUNC_IN_IRAM` does not cover `get_level`.             |
| `IsrLocked::lock`                        | esp-idf-hal `IsrCriticalSection` (since 2026-10-28) | Inlined `enter`/`exit` land in flash `encoder_isr`; port callees are IRAM.              |

## Scope

Deliver an **opt-in** IRAM-safe mode for the ESP-IDF `Encoder` that keeps the handler and everything it touches in on-chip SRAM.

### Behavioral contract

- Default construction is unchanged: non-IRAM, deferred-and-coalesced edges during flash writes.
- With IRAM mode enabled, edges are serviced while the flash cache is off; no detent is dropped during NVS or OTA writes.
- IRAM mode never enables `ESP_INTR_FLAG_IRAM` behind the application's back.
  - The application opts in explicitly.
  - It thereby accepts that *every* GPIO handler in the firmware must be IRAM-safe.
- Position reads, `set_position`, `reset`, and `Drop` keep their current semantics.

### Required changes

1. **ISR placement** — tag `encoder_isr_trampoline` and `encoder_isr` with `#[link_section = ".iram1.<name>"]` (esp-idf-hal's own precedent), and make every callee `#[inline(always)]`.
2. **Arithmetic decode in `tamer`** — replace the `QUAD_TABLE` lookup with bit arithmetic on `(prev, next)`.
   - There is then no `.rodata` to relocate, and `tamer` stays placement-agnostic.
   - Mark `QuadratureDecoder::update` `#[inline(always)]`.
   - Host tests must prove the arithmetic form is bit-for-bit equivalent to the table over all 16 transitions.
3. **Direct register read** — replace `gpio_get_level` with a volatile read of `GPIO_IN_REG` / `GPIO_IN1_REG` (constants come from `esp-idf-sys`).
   - Pins ≥ 32 on ESP32 / S3 live in `IN1`; C3 / C6 have a single register.
   - Pre-compute the register address and bit mask at construction, and store them in `IsrContext`.
4. **No `critical_section` in the ISR** — the ISR becomes the sole owner of the decoder (`UnsafeCell`), publishing via atomics only.
   - `set_position` / `reset` request the change through an atomic the ISR consumes.
   - `Drop` replaces the critical-section barrier with: disable both pin interrupts, then spin on an `in_isr` atomic until clear, then remove the handlers.
   - This retires the `RefCell` panic path as well.
5. **Install flag** — in IRAM mode pass `ESP_INTR_FLAG_IRAM` to `gpio_install_isr_service`.
   - If the call returns `ESP_ERR_INVALID_STATE` (service already installed by someone else), surface a distinct error rather than silently running non-IRAM.
6. **Context memory** — `IsrContext` stays a small `Box`.
   - On S3 with PSRAM it is well under `CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL`, so it lands in internal DRAM.
   - Document this; do not add a `heap_caps` dependency.
   - **Superseded, see Deviations:** the context is now allocated with `heap_caps_malloc(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)`.
7. **Placement check** — a device-build `just` recipe that reads the symbol table of the built example.
   - It asserts the trampoline address is inside the chip's IRAM range.
   - It fails on any relocation from the ISR into flash.
   - A host-only lint is not possible; this is the honest substitute.

### Required tests

- Host: arithmetic decoder equivalence over all 16 `(prev, next)` pairs, both directions, plus the existing rotary suite unchanged.
- Host: `set_position` request/consume handshake via a mocked ISR tick.
- Device (S3 and C3): placement recipe passes; encoder survives a tight NVS write loop and an OTA download with no dropped detents and no reset.

### Deferred

- esp-hal twin: bare-metal has no flash-cache-off masking of the same shape; revisit only if a consumer reports it.
- Shared encoder trait (ADR-006) is independent and should land first if both are in flight.

## Decisions

- **Opt-in, not always-on.**
  - The IRAM flag is global and binds every other GPIO handler in the firmware.
  - Only the application can make that promise.
- **`tamer` owns the decode change, the tier owns placement.**
  - Arithmetic decode removes the data-placement question entirely and keeps `tamer` pure.
  - Link sections and register reads are tier concerns.
- **Drop the critical section from the ISR rather than relocate it.**
  - The esp-idf-hal wrappers are outside our control.
  - A single-owner design is simpler to reason about.

## As built

ESP-IDF tier (`rustyfarian-esp-idf-peripherals`):

- `rotary::EncoderConfig::iram_isr: bool`, default `false`; the struct is `#[non_exhaustive]`, so the field is additive.
- `rotary::EncoderError::IsrServiceAlreadyInstalled`, a unit variant of the `#[non_exhaustive]` error enum.
- `Encoder::new` and `Encoder::new_with_config` keep their signatures.
- The trampoline is exported as `rustyfarian_rotary_isr` in `.iram1.rustyfarian_rotary_isr`; on Xtensa its literal pool goes to `.iram1.rustyfarian_rotary_isr.literal`.
- The service is installed with `ESP_INTR_FLAG_IRAM` only when `iram_isr` is set.
- A private process-wide `Mutex` records `Unknown` or `OursIram`.
  - IRAM mode succeeds without a call when the state is `OursIram`.
  - Otherwise it calls `gpio_install_isr_service(ESP_INTR_FLAG_IRAM)`, and maps `ESP_ERR_INVALID_STATE` to `IsrServiceAlreadyInstalled`.
  - Default mode installs with flags `0` and tolerates `ESP_ERR_INVALID_STATE`.
- IDF exposes no accessor for the installed flags, so a service installed by `esp-idf-hal` with flags `0` cannot be told apart from one installed with the IRAM flag; IRAM mode treats both as the error.
- IRAM mode at `opt-level = 0` or with debug assertions is rejected with `EncoderError::IramIsrUnoptimisedBuild`, before any pin, allocation or service is touched.
  - The predicate is `cfg(any(opt_level_0, debug_assertions))` of this crate: `build.rs` reads cargo's `OPT_LEVEL` and emits `cfg(opt_level_0)` (declared with `rustc-check-cfg`) when it is `0`.
  - A dev profile with `opt-level = "z"` is therefore rejected too, unless it sets `debug-assertions = false` (see Verification so far).
  - Default mode in such a build is allowed only when the constructing call installs the service with flags `0` itself.
  - A record of an earlier flags-`0` install is not trusted: the application can uninstall that service and install an IRAM-flag one in between (third external review).
  - So such a build supports one encoder per installed service; a per-package profile override (`opt-level = 1`, `debug-assertions = false`) lifts the limit.
  - On any other existing service it returns the same error: the flags cannot be read, and a foreign IRAM-flag service would dispatch the non-flash-free ISR with the cache off (second external review).
  - Cost: in such a build a second encoder, an encoder recreated after a drop, or an encoder created after a `PinDriver` interrupt fails at construction.
- `rotary::EncoderError::NoInternalMemory` is returned when the context cannot be allocated in internal RAM.
- The context lives in a private owner, `IsrContextBox`, on `heap_caps_malloc(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)`; it is allocated before the ISR service is installed, in both modes.
- On ESP32-C3 the ISR calls `__atomic_load_4` / `__atomic_store_4`, which are in IRAM only with `CONFIG_LIBC_MISC_IN_IRAM=y` (the ESP-IDF default; `just check-isr-placement` checks direct references only and cannot see a downstream sdkconfig).
- The application must not call `gpio_uninstall_isr_service` while IRAM mode is in use: a lazy `esp-idf-hal` reinstall uses flags `0` and the stale `OursIram` record cannot detect it.

`tamer`:

- `QuadratureDecoder::update` decodes arithmetically through a private `quad_step`; the lookup table survives only as the test oracle.
- `QuadratureDecoder::resync(a, b)` reseeds the remembered levels and leaves position and counters alone.
- `tamer::rotary::SeqMailbox` (re-exported at the root and in `prelude`) is a latest-request cell built on `AtomicU32` and `AtomicI32` loads, stores and fences only; the ESP-IDF tier does not use it.
  It is compiled out on AVR, which has no 32-bit atomics.

ISR and teardown:

- `IsrLocked`, `IsrCriticalSection` and `esp_idf_hal::interrupt` are gone from the ISR path.
- `IsrContext` holds `decoder: UnsafeCell<QuadratureDecoder>` and the atomics `position`, `edges`, `skipped`, `isr_count`, `gate` and `busy`; the ISR publishes the position and the counter mirrors.
- The pins are read with a volatile read of `GPIO_IN_REG`, and of `GPIO_IN1_REG` on ESP32 and S3 for pins 32 and up.
  - A pin of 32 or more on C3 or C6 returns `InvalidConfig`.
- `Drop` closes the gate, disarms both pins, spins on `busy` with a bound, runs the IPC barrier on dual-core chips, then frees the context; any failure leaks it.

## Deviations from the design

- **`set_position` and `reset` use a gate and busy handshake, not a request atomic.**
  - A request atomic leaves `position()` stale until the next edge, and a request with no edge is never applied.
  - The implementation closes the gate, spins on `busy` (bounded at 10,000,000 spins), writes the decoder and the position mirror, reseeds the levels with `resync`, and reopens the gate.
  - On timeout it logs an error, applies nothing and reopens the gate.
  - Edges that arrive while the gate is closed are dropped, as in the constructor's startup window.
- **`Drop` uses the gate and busy handshake, not an `in_isr` spin.**
  - The order is gate closed, disarm, bounded `busy` spin, IPC barrier on dual-core, free.
  - The IPC barrier is what covers an ISR that has loaded `args` but not yet run, on dual-core chips.
- **The context is not a `Box` any more (supersedes required change 6).**
  - An external review showed that "small, therefore internal DRAM" does not hold: with `CONFIG_SPIRAM_USE_MALLOC` and `CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL=0`, or with an exhausted internal heap falling back to SPIRAM, an ordinary `Box` can land in cache-mapped PSRAM, and the ISR's first `busy` store would fault in a cache-off window.
  - `heap_caps_malloc` is already in `esp-idf-sys`, so no new dependency is added; the guarantee is by construction and the old DRAM-address hardening check is no longer needed.
  - Both modes use it, because the ISR sits in IRAM in both and default mode is documented as expected to survive a foreign IRAM-flag service.
  - Teardown is unchanged: the owner is held in a `ManuallyDrop`, `release_ctx` drops it (destructor, then `heap_caps_free`) only after the gate, busy and IPC barriers, and every leak path simply does not drop it.
- **The debug-build warning became a rejection.** A warning still installed an IRAM-flag service whose ISR calls flash-resident code.
  - It covers `opt-level = 0` and debug assertions, the two builds the placement check failed (see Verification so far).
- **`SeqMailbox` is shipped but unused by the tier.** It stays as a `tamer` API.

## Verification so far

- `just fmt`, `just verify` (tail only), `just test-all-features` (724 lib tests and 92 doctests) and `just clippy-all-features` ran on the host.
- `just ramdisk_mounted=false check-matrix-idf` passed for esp32, esp32c3, esp32c6 and esp32s3, with `clippy -D warnings`.
- `just ramdisk_mounted=false build-example idf_s3_rotary` and `idf_c3_rotary` built in release.
- Disassembly of the C3 and S3 ELFs shows no call into flash from the ISR; the C6 and ESP32 ELFs were not disassembled.
- `just check-isr-placement` with `elf=` on `idf_c3_rotary_nvs` built with per-package profile overrides (one-off `cargo` calls with `--config`, since `build-example` is release-only):
  - `opt-level` 1, `s` and `z`, default release assertions: pass.
  - `opt-level = "z"` with only overflow checks on: pass.
  - `opt-level` 0 with debug assertions and overflow checks on: fails with `core` atomics `load`/`store`, `read_volatile` and `is_null` as flash calls.
  - `opt-level` 1, `s` and `z` with debug assertions and overflow checks on: fail. At 1 and `s` the references are the UB-check panic paths (`panic_misaligned_pointer_dereference`, `panic_nounwind_fmt`) plus their message data, which run only on a violation; at `z` `read_volatile` is also an out-of-line flash call on the normal path.
  - So the cause is debug assertions (UB checks), not overflow checks; only C3 was checked.
- Remote bench, 2026-12-05, bare boards (no encoder fitted, LEDC stimulus at 400 edges/s, one NVS write per tick): `c3-rotary/rotary-nvs` and `s3/rotary-nvs` passed 5/5 steps.
  - Default mode lost 6 to 8 edges per 2 s window on the C3 and 12 on the S3.
  - IRAM mode lost none in 252 windows on either chip: about 196,000 edges and 33,000 NVS writes each, `skipped=0`, no panic or reset.
  - A remote run ticks no gate, and no physical encoder was in the loop.

## Open points

- The debug-assertion evidence is from C3 builds only; the rejection applies to every chip.
- `NoInternalMemory`, `IramIsrUnoptimisedBuild` and the new `IsrContextBox` owner are not exercised on a device.
- The bench window boundaries are counted stimulus edges, so the expected edge count is exact (`edges` equal to `exp_edges`, `drift=0`), with a signed detent check; on the remote bench `resid_us` stayed at 3 µs or less and every boundary aligned.
  - The earlier time-based expectation left one edge of rounding ambiguity (`drift` 0 or 1), which could hide a single lost edge (second external review).
  - The exact count assumes the LEDC stimulus runs at its nominal 400 edges/s against `esp_timer`; a window off by more than 0.5 ms fails on `resid_us` instead of reporting a loss.

- The host tests do not cover the gate and busy handshake in the tier; only the `SeqMailbox` handshake is host-tested.
- The placement check is unverified on the built ISR for C6 and ESP32.
- The bench stimulus (LEDC on the encoder pads, open-drain) is unverified on hardware; the NVS bench pair exists, the OTA pair is not written (it needs an example-scoped OTA partition table and `scripts/flash.sh` support).
- Installing the GPIO ISR service first makes a later `esp-idf-hal` install fail with `INVALID_STATE`; the reverse order already failed before this change.

## State

- [x] Design finalized (opt-in; arithmetic decode; direct register read; no `critical_section` in the ISR)
- [x] `tamer` arithmetic decode + `#[inline(always)]` with equivalence tests
- [x] ISR `.iram1` placement, register read, single-owner decoder, new `Drop` barrier (C3 and S3 disassembled; C6 and ESP32 not)
- [x] `ESP_INTR_FLAG_IRAM` opt-in + distinct already-installed error
- [x] Device placement-check recipe (`just check-isr-placement`; passes on S3 and C3, negative control fails; direct references only)
- [ ] Device tests (NVS write loop, OTA download) on S3 and C3
- [x] CHANGELOG entry under `[Unreleased]`
- [ ] README caveat removed for IRAM mode (kept until the bench gates pass); patch release of `rustyfarian-esp-idf-peripherals`
