# Project Lore

This file records non-obvious technical discoveries: facts that caused surprising
failures, took significant time to debug, or would save a future developer 30+
minutes if known upfront.

Organise entries by topic. Keep each entry to a short paragraph: the surprising
symptom first, then the cause, then the fix.

---

## Build & Validation

**`.cargo/config.toml` is committed even though this is a library workspace; before the ESP-IDF v6.1 move it was an opt-in copy of `.cargo/config.toml.dist`.**
Cause: it carries the `ESP_IDF_VERSION` pin, the `ldproxy` linker, `build-std` and the esp-hal `-Tlinkall.x` rustflags, so a clone without it cannot link firmware.
The sibling rustyfarian repos commit theirs for the same reason (2026-11-12).
Cargo reads config only from the invoking directory, its parents and `$CARGO_HOME`, never from a dependency, so committing it cannot affect downstream users.
Its device default target is overridden by the `--target <host>` the host recipes pass, and stable cargo ignores its `[unstable]` table.
Fix: keep it tracked; override locally with an env var (`MCU=esp32c3`) or a `--config <file>` overlay instead of editing it.

**`esp-idf-sys` 0.39 does not compile on ESP-IDF v6 unless the `*-espidf` target's `rustflags` carry `--cfg espidf_picolibc`.**
Symptom: the build stops with "The ESP-IDF is built with picolibc, but the `libc` crate is not".
Cause: ESP-IDF v6 builds with picolibc by default, and `esp-idf-sys` 0.39 const-asserts that the `libc` crate was built for the same C library.
Fix: every `*-espidf` target in `.cargo/config.toml` carries the flag next to `espidf_time64` (family wave 2026-12, 2026-12-04); a firmware that sets `CONFIG_LIBC_NEWLIB=y` must leave it out, because the assert fails in that direction too.
Downstream firmware needs the flag in its own config: Cargo never reads this workspace's `.cargo/config.toml` for a dependency.

**Changing `ESP_IDF_VERSION` in a target dir that already holds an IDF build fails in `esp-idf-sys`'s build script with `CMake Error: The source ".../v6.1/components/bootloader/subproject/CMakeLists.txt" does not match the source ".../v5.3.3/..."`.**
Cause: the bootloader sub-build keeps its old `CMakeCache.txt` (reported by the sibling `rustyfarian-power` on its v6.1 move, 2026-11-12).
Fix: `just clean-idf` (or delete `<target-dir>/<triple>/*/build/esp-idf-sys-*` for the affected triples) before the first build on the new version.

**`just deny` can fail on `advisories` for crates your change never touched — suspect the esp-idf tier's deep build-dep chain, and note `Cargo.lock` is gitignored so there's no committed lock to diff against.**
Symptom: `deny` reports `advisories FAILED` (licenses/bans/sources pass), flagging crates like `crossbeam-epoch` or an `anyhow` `downcast_mut` unsoundness that appear nowhere in your diff.
Cause: RUSTSEC advisories publish continuously and `cargo deny check advisories` resolves them against the *current* graph, not your change; the esp-idf chain (`esp-idf-hal → embuild → globwalk → ignore → crossbeam-deque → crossbeam-epoch`, plus `anyhow`) periodically acquires fresh ones.
Fix: confirm the crate is in the esp-idf chain and not your new deps, then treat it as separate dependency-hygiene work — `cargo update -p <crate>` to the advisory's patched version, or a dated, commented `deny.toml` ignore if the pinned esp stack blocks it. Never silently ignore just to green a feature branch.
Confirmed 2026-07 on the `tamer::mpu6050` PR: RUSTSEC-2026-0204 and -0190 surfaced, while that PR's only new dep (`micromath`, zero transitive) was advisory-clean.

**`just check-idf` (`cargo check`) does not link, so it cannot catch a missing `critical-section` implementation — only a real device build/flash does.**
Symptom: `just check-idf` passes clean, but `just run`/`just flash` fails at link with `undefined reference to _critical_section_1_0_acquire` / `_critical_section_1_0_release` for the encoder ISR's `critical_section::with`.
Cause: two blind spots. (1) `cargo check` skips linking, so missing-symbol errors are invisible to the fast gate — `critical-section` provides only the *API* (`Mutex`, `with`); some crate must supply the *implementation* via a feature. (2) promoting the dep to `esp-idf-svc = { workspace = true }` silently dropped the donor's `features = ["critical-section"]` (a `workspace = true` dep inherits the version, not the consumer's old features).
Fix: re-declare the feature on the consuming crate — `esp-idf-svc = { workspace = true, features = ["critical-section"] }` — so esp-idf-svc supplies the FreeRTOS-backed impl (task-context only — it is *not* ISR-safe; see "ESP-IDF — critical-section backend ISR safety"). Never report "device-verified" from `check-idf` alone; run `just flash` to confirm the link.
Confirmed 2026-07 on ESP32-S3 (`idf_s3_rotary`): `check-idf` green, `just flash` failed to link, and adding the feature made the release build link and flash cleanly. See [[cargo-check-doesnt-link-critical-section]].

**`just verify` can fail a single `tamer` doctest with `no X in module` for a type that plainly exists and is re-exported — the doctest linked a stale `libtamer-*.rlib`, not your source.**
Symptom: `cargo test -p tamer --doc` reports `unresolved imports tamer::presence::PresenceSession, …` on a clean tree at a commit where the type is defined; every unit test and the other doctests pass.
Cause: `.cargo/config.toml` sends builds to `target/ide`, where several `libtamer-<hash>.rlib` accumulate across branches. Cargo treated an older one as fresh, so rustdoc's `--extern tamer=…` (visible with `cargo test -v`) pointed at an rlib built before the type existed — `strings <rlib> | grep -c PresenceSession` returned 0 for it and 63 for its newer sibling.
Fix: `touch` the source file (or `cargo clean -p tamer`) and re-run; the doctest passes once the rlib is rebuilt. Check the `--extern` path before suspecting the code. Hit 2026-09-25 on `presence-session` at `8659420`.

**A floating `nightly` satisfies `rust-version = "1.95"` yet can fail to compile the pinned esp-hal stack — `1.95.0-nightly` from January lacks features that 1.95.0 stabilised in March.**
Symptom: `just check-hal` (then `cargo +nightly … -Zbuild-std=core,alloc`) failed on `esp-sync 0.3.0` with `error[E0658]: use of unstable library feature cfg_select … this compiler was built on 2026-01-26`, while `just check-idf` on the `esp` toolchain and the stable toolchain both compiled the same crate.
Cause: Cargo compares only the numeric version, so a nightly older than a stabilisation date passes the MSRV gate and then rejects the code (the sibling `rustyfarian-ws2812` hit the same class on its AVR nightly). The RISC-V bare-metal targets have prebuilt `core` on stable, so `-Zbuild-std` — the only reason for nightly — was never needed there.
Fix: RISC-V bare-metal recipes (`check-hal`, `scripts/build-example.sh`) build on stable with the rustup target (as the sibling does); only Xtensa keeps `+esp -Zbuild-std=core,alloc`. Applied 2026-09-25 during the esp-hal 1.2.2 bump.

**An exact `esp-hal` pin does not hold its companions: a fresh resolve takes the newest `esp-rom-sys 0.1.x`, even one from the next esp-hal train with a higher MSRV.**
Symptom: CI fails before compiling with `rustc 1.97.0-nightly is not supported by ... esp-rom-sys@0.1.6 requires rustc 1.100.0` (and `esp-metadata-generated@0.7.0`), on a commit that touched no dependency; local builds pass.
Cause: `esp-hal 1.2.3` asks for `esp-rom-sys ~0.1`, the root `Cargo.lock` is git-ignored, and 0.1.6 shipped with esp-hal 1.3 on 2026-12-08.
Fix: hold the companion with a direct exact dependency (`esp-rom-sys = "=0.1.5"` in the hal tier) until the wave moves esp-hal.
`just update` reproduces CI's resolve locally.
`resolver.incompatible-rust-versions = "fallback"` is no fix: it resolves for the workspace floor (1.88) and downgrades to `esp-rom-sys 0.1.4`.

**`libc 0.2.192` breaks `esp-idf-sys 0.39.0`: it dropped `flock` for `target_os = "espidf"`, and the build-time libc check of `esp-idf-sys` still names it.**
Symptom: every ESP-IDF CI cell fails in `just ci-idf` with `error[E0425]: cannot find value flock in crate libc` at `…/out/libc_checks.rs`, on a commit that touched no dependency; `just check-idf` passes locally on a lock that still holds `libc 0.2.191`.
Cause: the root `Cargo.lock` is git-ignored, `libc 0.2.192` shipped on 2026-12-20 (rust-lang/libc#5660), and `esp-idf-sys 0.39.0` lists `flock` in `build/libc_items.rs`.
Fix: hold `libc` with the range `>=0.2.190, <0.2.192` in the idf tier until an `esp-idf-sys` release drops the check.
A bare `<0.2.192` does not hold it: Cargo keeps 0.2.192 for `esp-idf-sys` and meets the bound with a second copy, `libc 0.1.12`, which fails with `cannot find os in types`.
`RUSTYFARIAN_CI=../rustyfarian-ci just act idf:chip:c3` reproduces it, because act resolves fresh like CI.

**`just act` keeps running an old copy of a rustyfarian-ci action after the `v1` tag moves.**
Symptom: `just act xtensa` fails in `Cache esp toolchain` with `Key Validation Error: xtensa-esp-Linux-1.97.0.0-esp32,esp32s3 cannot contain commas`, a step that passes on GitHub; the log carries `Non-terminating error while running 'git clone': some refs were not updated`.
Cause: act clones each action once into `~/.cache/act/datenkollektiv-rustyfarian-ci-…@v1` and cannot update a moved tag, so the copy stays on the commit `v1` named at first use (`v1.1.0`, before the comma fix in `v1.1.1`).
Fix: run `RUSTYFARIAN_CI=../rustyfarian-ci just act <job>`, or delete the `datenkollektiv-rustyfarian-ci-*@v1` directories under `~/.cache/act`.

**A full build RAM disk makes `just check-idf` fail with a misleading `esp-idf-sys` build-script error, not an out-of-space message.**
Symptom: `failed to run custom build command for esp-idf-sys` with `cargo metadata exited with an error: could not find Cargo.toml in /Volumes/RustBuilds/targets/idf`, while the real `No space left on device (os error 28)` sits further up the log; `just build-example` may still pass because an incremental relink needs almost no space.
Cause: the 12 GiB `/Volumes/RustBuilds` is shared across all rustyfarian repos, and sibling target trees (`rustyfarian-network`, `rustyfarian-power`) fill it; `df -h /Volumes/RustBuilds` shows 100 %.
Fix: `just ramdisk prune [days]` to drop idle sibling trees, then re-run the gate; grep the full output for `os error 28` before reading the build-script error literally. Hit 2026-10-30 on the MPU6050 example twin.

**`just verify` does not lint the device examples, so a change that only breaks `just clippy-hal` stays green.**
Symptom (2026-11-08, board profiles): the OLED examples imported the feature-gated `board` module; `verify`, `check-hal`, `check-idf` and `build-matrix` all passed, but `just clippy-hal` (S3, `--lib --examples`, no board feature) failed with `could not find board`.
Fix: examples that need an optional feature declare it in `[[example]] required-features` (here an umbrella `board` feature that every `board-*` enables), so lint runs without it skip them; run `just clippy-hal` whenever examples change.

## Hardware — inputs

**KY-003 and "Hall sensor" marketplace labels are ambiguous — verify the actual chip before modeling behavior.**
KY-003 modules ship two different sensors in the same form: the A3144 (`3144xUA`) is a unipolar open-collector Schmitt *digital* switch (idles HIGH via pull-up, snaps LOW on one magnetic pole only), while SS49E (`49E`) / AH477 are linear *analog* sensors (idle ~VCC/2, proportional across both poles, need ADC + threshold).
Reading an A3144 through ADC + `tamer::hall::HallSensor` (which assumes a linear bipolar response) is the wrong abstraction: it idles near 4095, detects one polarity cleanly, and clips on the other because it never drives below ~VCC/2.
Fix: check the TO-92 marking (`3144EUA`, `SS49E`, `AH477`, …). For A3144 KY-003 modules read via `tamer::presence::DigitalPresence` (ActiveLow, 20 ms debounce), not the `tamer::hall` + ADC linear model.
Confirmed on ESP32-C3: the KY-003 shipped an A3144; switching from ADC + linear Hall to GPIO + `DigitalPresence` made its single-pole and no-magnet states cleanly distinguishable.

**The CrowPanel S3's bare EC11 skips quadrature edges only when spun flat out; a fast spin decodes cleanly, and the cause is contact bounce, not the ISR.**
Symptom (`hal_s3_rotary_isr`, 2026-11-11): a flat-out spin logged `cw=22 edges=165 skipped=3`, while a fast spin logged `ccw=26 edges=174 skipped=0`; a clean detent gives 4 edges, this knob gives 7–8.
The `HB` line in the skipping window already showed the final `pos` and `skipped=3`, so it printed after the skips, which rules out the `esp_println` critical section holding off the `Priority3` GPIO ISR.
Fix: none in firmware; bench steps say "fast but not flat out", and no check may require `edges = 4 × detents`.

## ESP-IDF — console output

**ESP-IDF (std) code that prints with bare `println!` produces no serial output from inside an infinite loop.**
`println!` writes to a buffered newlib `stdout` that is never flushed in a non-terminating loop, so the lines sit in the buffer forever; the ESP-IDF boot log and `esp_log` output bypass that buffer (direct UART), which is why only the `I (…)` boot lines reach the monitor and the program's own first line never does (the log stops dead at `Calling app_main()`).
Fix: call `esp_idf_svc::log::EspLogger::initialize_default()` once at startup and use `log::info!` instead of `println!` — `esp_log` is unbuffered, the same path the boot lines use. This matches the convention every idf example in the sibling `rustyfarian-network` repo already follows.
Confirmed on ESP32-C3 with `idf_c3_b3f`: after the switch, the `B3F button ready` line and the press/release events appear immediately.

## esp-hal vs esp-idf — ADC init code

**Without an `AdcCal*` scheme, esp-hal 1.2.2 and 1.2.3 write ADC init code 0 before every conversion instead of the efuse zero-volt value, so the same voltage reads very differently on the two tiers.**
Symptom (C3 SuperMini, 49E Hall, 2026-11-08): OUT measured 1.67 V at zero field; `idf_c3_hall_linear` calibrated to `midpoint=2345` and saw both poles, `hal_c3_hall_linear` calibrated to ~4030 and one pole clipped at 4095 (`dev` stuck at 61, below the threshold).
Earlier symptom (C3 DevKitM-1): the `poti_led` dimmer reached both rails on esp-idf but stayed in a compressed mid-range on esp-hal.
Cause: `enable_pin(..)` uses the no-op scheme `()`, whose init code is 0 (`analog/adc/riscv.rs` `read_oneshot` → `set_init_code(pin.cal_scheme.adc_cal())`); ESP-IDF's oneshot driver loads the efuse init code.
The offset is board-dependent, so a supply or wiring fault is the wrong first suspect — a meter on the pin settles it.
Fix: `enable_pin_with_cal::<_, AdcCalBasic<ADC1>>(pin, Attenuation::_11dB)` (raw units, efuse init code), now enforced by `rustyfarian-esp-hal-peripherals::analog::AdcReader`, which always loads the init code where the chip has one; the hal C3 ADC examples read through it since 2026-11-08.
Confirmed on the C3 SuperMini: `hal_c3_hall_linear` then calibrated to 2363 vs idf 2345 on the same wiring, and `just bench c3 hall-linear` passed on both tiers.
Classic ESP32 has no init code (its only scheme, `AdcCalLine`, returns mV), so `AdcReader` reads it uncalibrated; that path and `AdcCalBasic` on C6 and S3 are compile-verified only, not hardware-checked.
For rail-reaching controls, still build the map from an `AnalogCalibration` sweep rather than `0..=4095`.

## esp-hal — console output

**`esp-println` configured for `jtag-serial` is invisible on a board that only exposes its UART bridge.**
The `jtag-serial` transport routes output to the chip's internal USB Serial/JTAG controller (the native USB port), not UART0; a dev board wired through a UART-bridge chip (`/dev/cu.usbserial-*`, e.g. CP210x) with no native-USB connection shows the boot log (ROM/bootloader use UART0) but never the app's `esp-println` output. The symptom is identical to a dead program: boot lines appear, the app's first `println!` does not.
Fix: select `esp-println/uart` for the chip so output goes to UART0 and lands on the same `usbserial` bridge used to flash — or connect the board's native USB port and monitor the `/dev/cu.usbmodem*` device it enumerates. The hal tier here now selects `esp-println/auto` per chip feature (since `b370177`): native USB Serial/JTAG when a monitor is attached there, UART0 otherwise, so both port types work; `rustyfarian-network`'s hal tier uses `jtag-serial` (it assumes the native-USB port).
Confirmed on ESP32-C3 with `hal_c3_b3f`: after switching from `jtag-serial` to `uart`, output appears on `/dev/cu.usbserial-210`; `auto` keeps that behaviour on the bridge port.

**`espflash monitor --non-interactive` without a TTY captures nothing from a native USB Serial/JTAG board — it stops after `Using flash stub` and the app never prints.**
Run from a script or agent, the monitor connects through the bootloader and leaves the chip in the flash stub instead of resetting into the app.
Fix: use `just capture <seconds> <logfile>`, which hard-resets with `espflash reset` and copies the raw port with `cat`.
The port re-enumerates on reset, so the capture waits briefly for it to return, and the boot banner is still lost; print measurements periodically, not only at boot.
Confirmed on the CrowPanel 1.28" ESP32-S3 (`/dev/cu.usbmodem2101`), espflash 4.6.0.

**An ESP32-S3 on native USB Serial/JTAG can get stuck in a download state that survives every chip reset — RTS pulse, `espflash`/`esptool` hard reset, watchdog reset — and only a power cycle clears it.**
Symptom: every reset prints `rst:0x15 (USB_UART_CHIP_RESET),boot:0x10 (DOWNLOAD(USB/UART0)) … waiting for download`, while `RTC_CNTL_OPTION1` (force-download bit, `0x6000812C`) reads 0 and GPIO0 reads high in `GPIO_IN` — so it is neither the documented force-download flag nor the BOOT strap, and clearing that bit (what esptool's S3 `hard_reset` does) cannot help.
Fix: unplug and replug the board (no BOOT); afterwards `just flash`, the bench reader's open-reset and RTS pulse, `espflash board-info` and `just capture` all boot the app and arm nothing — it is not a bug in the reset code.
Trigger unconfirmed; prime suspect is two processes toggling DTR/RTS on the same port (an `espflash reset` while a pyserial reader was attached).
To tell ROM from app without resetting, open the port raw (macOS raises DTR+RTS on open, which does not reset) and write a SLIP `SYNC` frame: only the ROM answers (`07 07 12 20`); see `../rustyfarian-bench/tmp/pulse.py`.
`espflash reset --after watchdog-reset` is a silent no-op on the S3 in this state (`can_rtc_wdt_reset` fails on the strap bit).
Confirmed on the CrowPanel 1.28" ESP32-S3, espflash 4.6.0, macOS, 2026-11-06.

**On native USB Serial/JTAG, a formatted `esp_println::println!` line can stay stuck in the chip's TX FIFO until the next print — seconds late, not lost.**
`println!` emits one `write_str` per format segment and `esp-println` 0.18 sets `WR_DONE` after each, and the S3 sometimes ignores the last of those back-to-back flushes.
Symptom: the device timestamp in the line is correct, but the host receives it together with the next line; a `released` line waits for the next press.
It broke `just bench s3 b3f` step 2: the step hung on the missing `released`, and the operator's extra press then failed the settle window.
Repro (pressed, 160 ms, released, 1.5 s idle): segmented `println!` delayed 8 of 23 `released` lines by ~1.5 s, while one buffered `Printer::write_bytes` per line delayed 0 of 40 (max 55 ms).
Fix: format each line into a stack buffer and emit it with a single write; scenarios where a follow-up line arrives soon after (e.g. `rustyfarian-knob`'s `event: Click`) only mask it.
Confirmed on the CrowPanel 1.28" ESP32-S3, esp-println 0.18.0, macOS, 2026-11-07.

## ESP-IDF — interrupt subscriptions vs. persistent interrupts

**`PinDriver::subscribe` + `enable_interrupt` (HAL pattern) is one-shot and unsuitable for edge-dense inputs like rotary encoders.**
Symptom: a quadrature encoder silently drops edges under main-loop latency (display DMA, I2C reads) — the handler fires once, auto-disables, and must be re-armed, so bursts of detent edges arriving between polls are lost even though the CPU and ISR are idle.
Cause: `esp-idf-hal` 0.46's `PinDriver` interrupt subscriptions are a convenience abstraction for low-frequency, one-edge signals (e.g. waking on a button press) and do not expose the persistent registration the underlying ESP-IDF C API provides.
Fix: for edge-dense inputs, call `gpio_isr_handler_add` directly (via `esp_idf_svc::sys`) with persistent `AnyEdge` interrupts; see `rustyfarian_esp_idf_peripherals::rotary::Encoder` and ADR-005. Confirmed 2026-07 on the interrupt-encoder donation (raw FFI captured every edge; the HAL path lost half the detents/sec).

## ESP-IDF — critical-section backend ISR safety

**On ESP-IDF, `critical_section::with` is a FreeRTOS recursive mutex and must never be taken from an ISR; use `esp_idf_hal::interrupt::IsrCriticalSection` there.**
Symptom: `LoadProhibited` (EXCVADDR `0x4`) on the GPIO ISR core in `xTaskRemoveFromEventList` ← `xQueueGiveMutexRecursive` ← `EspCriticalSection::release` ← `encoder_isr`, after a few hundred cross-core `Encoder` construct/drop cycles with the knob turning (ESP32-S3, 2026-10-28).
Cause: `esp-idf-svc`'s `critical-section` feature forwards to `esp-idf-hal`'s `EspCriticalSection` (`src/task.rs:470-500`, `:780-800` in 0.47.0): `xQueueTakeMutexRecursive(.., portMAX_DELAY)` / `xQueueGiveMutexRecursive`. In an ISR the "current task" is whichever task was interrupted, so the ISR can block, wake a waiter from ISR context (the crash, when task code on the other core waits on the section), or recursively re-enter a section the interrupted task holds (a `RefCell` double borrow, even on single-core chips). The 2026-07 entry here that called this backend "ISR-safe, disables interrupts" confused it with `IsrCriticalSection` in `src/interrupt.rs`.
Fix: guard ISR-shared state with `IsrCriticalSection` (`xPortEnterCriticalTimeout` on a `portMUX_TYPE` on ESP32/S3, `vPortEnterCritical` on C3/C6 — interrupt mask plus spinlock, valid in ISR and task context), as `hx711::MaskedSection` does; the rotary ISR dropped its lock for a single-owner decoder on 2026-12-05 (ADR-006 amendment). The esp-hal tier's provider (`esp_sync::RawMutex`, interrupt mask + core-owned spinlock) *is* ISR-safe. Repeat this source check on every `esp-idf-hal` bump (see `maintenance-plan.md`).
The FreeRTOS port side was re-verified unchanged against ESP-IDF v6.1 on 2026-11-12 (Xtensa `port.c:482/509`, RISC-V `port.c:526/553/602/616`).
`IsrCriticalSection` `enter` / `exit` were re-read at esp-idf-hal 0.48.0 on 2026-12-04: the bodies are unchanged for ESP32, S3, C3 and C6, and only the `cfg` lists gained newer chips; the `task.rs` line numbers above are those of 0.47.0.

## ESP-IDF — keeping an ISR out of flash

**On the ESP32-C3, 32-bit atomic `load` / `store` in an ISR are libcalls (`__atomic_load_4`, `__atomic_store_4`), and they sit in IRAM only while `CONFIG_LIBC_MISC_IN_IRAM=y`.**
`riscv32imc` has no A extension, so even plain atomics leave the ISR's own section; the S3 inlines them.
The option defaults to `y` in ESP-IDF v6.1 (`components/esp_libc/Kconfig`) and its prompt shows only with `SPI_FLASH_AUTO_SUSPEND`.
`just check-isr-placement` follows direct references only, so it proves the callee's address in this repo's build, not in a downstream sdkconfig.

**An `.iram1` ISR written in Rust is flash-free only at `opt-level` 1 or more with debug assertions off.**
At `opt-level = 0` `core` atomics and `read_volatile` are out-of-line flash calls; `#[inline(always)]` on the `tamer` callees is what keeps those in the ISR's section at all.
Debug assertions add `core` UB-check calls even when optimised: flash panic paths at `opt-level` 1 and `s`, an out-of-line `read_volatile` at `z` (C3, placement check, 2026-12-05); overflow checks alone are harmless.
`Encoder::new_with_config` rejects `iram_isr` in both builds with `EncoderError::IramIsrUnoptimisedBuild`, so the esp-idf template's dev profile (`opt-level = "z"`) needs `debug-assertions = false` or `--release`.
In such a build a default-mode encoder also returns that error on every service its own construction did not install (so one encoder per boot; a per-package profile override lifts it): IDF cannot report the flags, and a foreign `ESP_INTR_FLAG_IRAM` service would dispatch the same ISR with the cache off.
Before the change the placement check found `QUAD_TABLE` (DROM), `gpio_get_level` and `panic_bounds_check` (IROM) on the encoder ISR path.
Fix: run `just check-isr-placement <example>` after any change to the ISR or its `tamer` callees.

**ESP-IDF cannot tell you which flags the GPIO ISR service was installed with.**
`gpio_install_isr_service` returns `ESP_ERR_INVALID_STATE` for every second install, and `esp-idf-hal` 0.48 installs lazily with flags `0` on `PinDriver::enable_interrupt`.
Fix: create the `iram_isr` `Encoder` before any `PinDriver` interrupt and never call `gpio_uninstall_isr_service` while it is in use; a later flags-`0` reinstall is undetectable.
All three are source- and disassembly-verified (2026-12-05); the `rotary-nvs` bench checks passed on a C3 and an S3 on the remote bench the same day.

**`std::thread::sleep` below one FreeRTOS tick is a busy-wait on ESP-IDF.**
`usleep` of less than a tick (10 ms at 100 Hz) spins in `esp_rom_delay_us`, so a thread above the main task's priority that sleeps 5 ms never yields: the main task stops and the task watchdog names that thread.
Fix: sleep whole ticks (`FreeRtos::delay_ms`) in any loop that must let lower priorities run.

**`gpio_set_direction` with an output mode detaches a peripheral's output signal from the pad.**
Its `gpio_output_enable` reconnects the pad to `SIG_GPIO_OUT_IDX`, so an LEDC (or other matrix) signal routed there stops arriving, without an error.
Fix: to add input or open drain to a pad a peripheral drives, call `gpio_input_enable` and `gpio_od_enable`.

**A flash-window check needs a stimulus faster than the erase is long.**
At 100 edges/s a default-mode encoder on the C3 lost nothing during NVS sector erases (stall 26 to 28 ms), so the negative control could not fail; at 400 edges/s it loses 6 to 8 edges per erase.

## esp-hal — `Delay` is quantised to whole microseconds

**esp-hal's `Delay` rounds every request to whole microseconds on the timer, so `delay_us(1)` can last under 1 µs.**
Symptom: a bit-bang phase requested as `delay_us(1)` can end within nanoseconds of a microsecond tick, so the HX711 PD_SCK high time could fall below the datasheet minimum; found in the requester's source review, since no bench run had exercised the driver yet.
Cause: esp-hal 1.2.2 (unchanged in 1.2.3) `Delay::delay` spins on `start.elapsed() < delay` (`src/delay.rs:53-57`), and `delay_nanos` rounds the request up with `div_ceil` (`src/delay.rs:70-71`).
`Instant::now()` is floored to whole microseconds (`src/time.rs:715-719`): the systimer chips C3, C6 and S3 convert through `SystemTimer::ticks_to_us` (`src/time.rs:832-833`), the classic ESP32 through `ticks / 16` (`src/time.rs:771-772`), so `delay_us(1)` lasts (0, 1] µs and `delay_us(2)` lasts (1, 2] µs.
esp-idf-hal 0.47.0 (`delay.rs` unchanged in 0.48.0) `Ets::delay_us` is the ROM `ets_delay_us` busy loop and waits the full time (`src/delay.rs:192-195`), so the same code behaves differently on the two tiers.
Fix: `tamer::hx711::PULSE_US = 2` sets both clock phases, so each phase lasts more than 1 µs on esp-hal.
Any bit-banged protocol on esp-hal must request n + 1 µs to get n µs, and esp-idf-hal `Ets` needs no such margin.
Confirmed 2026-11-19 on the HX711 review, from the pinned crate sources.

## AVR — fresh lockfile fails on the pinned nightly

**A fresh `cargo` resolution of `examples/avr-nano-tamer` fails on `nightly-2025-04-27`; seed `Cargo.lock` from `rustyfarian-ws2812`'s AVR example and let Cargo extend it.**
Symptom: a compile error in `encoding_rs` 0.8.44, which calls `slice::as_chunks`, still unstable on that nightly.
Cause: the newest `encoding_rs` is picked up by a fresh resolution, and it needs a newer toolchain than the pinned AVR nightly provides.
Fix: keep the seeded `Cargo.lock` committed (`.gitignore` has the `!examples/avr-nano-tamer/Cargo.lock` exception) and build with `--locked`. The same failure is recorded in the ws2812 lore.

## Bench — boot-time windows and ADC jitter

**A firmware window that opens at boot cannot be driven by an armed bench step: the runner resets the board when it opens the port, before the first Enter, and an armed step drops the backlog after Enter.**
Symptom (C3 SuperMini, `just bench c3 poti`, 2026-11-08): the 5 s calibration sweep ended before the operator pressed Enter, the firmware printed `falling back to full ADC range`, and the step failed; its "Retry this step?" prompt was buried under device lines, and a retry could not reopen the window anyway.
Fix: `reset = true` on the step (rustyfarian-bench v0.4.0) resets the board after Enter, so the window starts when the operator is ready and a retry resets again; the bench now also mutes device echo while it asks Retry/Continue.
Use it for any check the firmware runs once at boot (calibrations, "keep the magnet away" baselines).

**A C3 wiper at rest jitters about 85–95 raw counts peak-to-peak on both tiers, so a 32-count deadband prints nearly every sample.**
Symptom: `hal_c3_poti` printed 112 sample lines with the knob untouched (raw 3114–3210); the idf twin showed the same spread (84 vs 91 counts), so it is the signal or rig, not a tier.
Fix: `DEADBAND_COUNTS = 128` in `{hal,idf}_c3_poti`; at rest the log then shows only the ready line.

## Bench — judging counters

**A bench `reject` on a cumulative counter fails every later step and every retry once the counter moves, so judge per-window lines only.**
Symptom (`just bench s3 rotary-isr`, 2026-11-11): one skip made `HB ... skipped=1` match `reject = 'skipped=[1-9]'`, and each "Retry this step?" failed again on the next heartbeat whatever the operator did.
Fix: `reject = 'WINDOW .*skipped=[1-9]'`; also never demand an exact detent count in one window, because a window closes 1.5 s after the last detent and any pause splits the turn — require "at least N" (`cw=[1-9]\d+ ccw=0`) and ignore the short windows.

## OLED — telling an SSD1306 from an SH1106

**Both controllers answer at 0x3C and have no ID register; a RAM read-back over I2C tells them apart, because only the SH1106 can read its display RAM.**
Measured (C3 bench rig, `hal_c3_oled_identify`, 2026-11-08): write a byte to page 0, column 130 (`0xB0`, `0x02`, `0x18`, then data `0x40, v`), set the column again, then read two bytes after control `0x40`.
The SH1106 returned a dummy byte and then `v` in every successful run, for `0xA5` at column 130 and `0x5A` at column 0; the SSD1306 returned its status byte `0x45` for every read, RAM or not.
The status byte read after control `0x00` was `0x45` (SSD1306) vs `0x48` (SH1106), but values like these may differ on clones, so it is a log line, not the rule.
Plain reads on the SH1106 drift once the controller is in data mode (`0xEA`, `0xDF`, …), so always set the mode with a control byte before reading.
Rule: test with two different values; both come back → SH1106, otherwise SSD1306; column 130 is off-screen on the SH1106 and the driver init clears RAM anyway.
Confirmed with both values at column 130: `signwriter` in `hal_c3_oled` classified both modules correctly across a live swap SSD1306 → SH1106 → SSD1306.

## Bench — a floating data line passes

**An HX711 whose DT line is not driven still produces "readings": `read` sees DOUT low once, then shifts out a constant word, so a shape-only bench step passes.**
Symptom (`just bench c6 hx711`, 2026-11-20): both modes went green on both tiers while every sample was `raw=-1` (all ones) or `raw=0`.
The word flipped between runs, with bursts and saturation hints when a hand neared the wires.
`net` stayed 0 only because the tare itself was -1, and the old steps matched `raw=-?\d+ net=-?\d+`.
Cause, inferred from the values and not yet confirmed with a meter: DT (GPIO 21) floats and picks up the adjacent PD_SCK, so the ready check and the bits read whatever the coupling gives.
Fix: the `c3/hx711` and `c6/hx711` steps reject `HX711 raw=-?[01] net=` and want two rest readings within 99 counts of the tare; a live bridge never returns -1 or 0 twice in a row.
Judge a bench step on a value a dead line cannot produce, not on the line's shape.

## Bench — IR frame gap vs receive timeout

**A transmitter whose frame gap equals the receiver's blocking `receive` timeout cuts the start off every frame after the first, so a clean link fails every decode.**
Symptom (`c6/ir-tx` run 1, 2026-11-21): the C3 judge decoded one NEC frame, then logged 43-pulse frames as `not candle (HeaderMismatch) nor NEC`, 0 receive errors.
The judge re-armed `IrReceiver::receive(1000 ms)` about 29 ms after each frame (the 20 ms frame-end idle plus its log line), and the C6 waited 1000 ms after each frame.
So the timeout landed 29 ms into every next frame, and `receive` drops a frame still in flight: the header and the first 11 bits went missing, and the rest decoded cleanly.
Fix: keep the TX gap well clear of the receiver's timeout; the TX examples wait 700 ms, and run 2 decoded 28 frames in a row.
A clipped frame whose remaining marks and spaces are in tolerance points at receive windowing, not at the carrier or the optics.

---

## esp-hal — RMT RX abort needs a settle

**On the ESP32-C3, esp-hal 1.2.2 (RMT unchanged in 1.2.3) does not stop an RMT RX reception at once when the `receive` transaction is dropped.**
Symptom (C6 transmitter, C3 receiver, 2026-11-21): after a `receive` timeout, a reception re-armed within about 1 ms captured only the last one or two codes of the next frame; 1 of 15 frames decoded.
A pause of 10 ms or more after the abort captured every frame whole (16 of 16).
Fix: `IrReceiver::receive` waits after an abort for the frame-end idle time, floored at `RX_SETTLE_MIN` (10 ms), so a short `idle_us` cannot bring the loss back.
The other chips are unmeasured; the floor applies to all of them.
