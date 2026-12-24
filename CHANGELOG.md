# Changelog

All notable changes to this project will be documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
This project follows [Semantic Versioning](https://semver.org/) (pre-1.0: minor bumps may carry breaking changes).

---

## [Unreleased]

### Added
- `tamer::polarity::Polarity`, now the one polarity type; `tamer::presence::Polarity`, `tamer::Polarity` and the prelude re-export it, so existing paths keep working. New `Polarity::level` (the output-side inverse of `map`), `Polarity::is_active` and `Polarity::is_active_low`.
- `tamer::button::ButtonConfig` (also `tamer::ButtonConfig` and in the prelude): `#[non_exhaustive]` button timing, millisecond `Default` of 15 / 1000 / 300.
- `tamer::led::Led` (behind `hal`): a plain on/off LED over any `embedded-hal` `OutputPin`; `new` drives off, state changes only after a successful pin write, plus `set`, `set_state` and `release`.
- `tamer::led::Blinker`: a pure repeating on/off schedule in caller-chosen ticks that emits `KeyState`, so one app line drives a `Led` or any other keyed output; `KeyState::is_on`.
- `led::OutputLed<'d>` in both tiers, the alias `output_led` returns, and an opt-in `button` feature with a tier `button` module: `InputButton<'d>`, `input_button(pin, pull, polarity)` with the default timing, `input_button_with(pin, pull, polarity, config)` taking a `tamer::button::ButtonConfig` (15 / 1000 / 300 ms default), and re-exports of `Pull`, `Polarity` and every `tamer::button` item ([ADR-017](docs/adr/017-tier-helper-aliases.md)).
- Opt-in `led` feature and `led::output_led` in both tier crates, building the pin already at its off level (esp-idf writes the off level into the output latch before `PinDriver::output`, which would otherwise light an active-low LED briefly).
- Examples `hal_c3_blink` and `idf_c3_blink` now blink the C3 SuperMini onboard LED (GPIO 8, active low) through `Blinker` and `Led` with an identical loop, and the bench check `c3/blink`; written and link-checked, not yet run on hardware.
- Examples `{hal,idf}_c3_ds3231` and `{hal,idf}_c3_bh1750` and experimental bench checks `c3/ds3231` and `c3/bh1750` for the experimental `tamer::ds3231` and `tamer::bh1750`; written and link-checked, not yet run on hardware.
- `rustyfarian-esp-idf-peripherals`: `rotary::EncoderConfig::iram_isr` (default `false`) installs the GPIO ISR service with `ESP_INTR_FLAG_IRAM`, so quadrature edges are serviced while the flash cache is off; the flag is process-global, so every GPIO handler in the firmware must be IRAM-safe.
- `rustyfarian-esp-idf-peripherals`: `rotary::EncoderError::IsrServiceAlreadyInstalled`, returned when `iram_isr` is set and the GPIO ISR service already exists without an IRAM install by this crate.
- `rustyfarian-esp-idf-peripherals`: `rotary::EncoderError::IramIsrUnoptimisedBuild`, returned when the crate is built at `opt-level = 0` or with debug assertions (the ISR would call flash-resident atomics or UB checks) and either `iram_isr` is set, or the GPIO ISR service already exists (it may carry the IRAM flag).
- `rustyfarian-esp-idf-peripherals`: `rotary::EncoderError::NoInternalMemory`, returned when the ISR context cannot be allocated in internal RAM.
- `rustyfarian-esp-hal-peripherals`: `rotary::QuadratureEncoder<'d>`, an interrupt-driven A/B encoder with no button pin; `new(pin_a, pin_b)` and `new_with_config`, plus `position`, `set_position`, `reset`, `isr_count`, `edge_count`, `skipped_count` and the pin levels; the app's GPIO handler must be installed before it is created.
- `rustyfarian-esp-idf-peripherals`: `rotary::QuadratureEncoder<'d>`, the same constructors and methods as the esp-hal type, over the GPIO ISR; several instances may exist.
- `rustyfarian-esp-idf-peripherals`: `rotary` re-exports the whole `tamer::rotary` module with `pub use tamer::rotary::*`.
- Examples `hal_c3_quadrature` and `idf_c3_quadrature` (A=GPIO 0, B=GPIO 1) and bench check `c3-rotary/quadrature`; they rebuild and drop the encoder once at boot to prove teardown; written and link-checked, not yet run on hardware.
- `tamer::rotary::QuadratureDecoder::resync` reseeds the remembered A/B levels without touching the position or the counters.
- `tamer::rotary::SeqMailbox`, a single-producer, single-consumer latest-request cell for values consumed from an ISR.
- `tamer::ds3231` (opt-in `ds3231`, experimental, not yet verified on hardware): BCD calendar codec with a validated `DateTime` (2000 to 2099, ISO `Weekday`, 12-hour registers read correctly), the battery-backed `DailyAlarm` in the alarm-2 registers, `Status` and temperature decoding, and the blocking `Ds3231` driver (`hal`).
- `tamer::ds3231::Ds3231::init` writes nothing to a device that does not look like a DS3231 (`Error::NotDs3231`, `Error::Time`), and `set_datetime` clears the oscillator-stop flag only after the burst write succeeded.
- `tamer::bh1750` (opt-in `bh1750`, experimental, not yet verified on hardware): opcodes, `Resolution`, fixed-point `Reading` (decilux, rounded to nearest), and the blocking `Bh1750` driver (`hal`) with a non-waiting continuous mode and a one-time `measure`.
- `just test-ds3231` and `just test-bh1750`, both part of `just verify` and `just ci-test`.
- `tamer::rx8130` (opt-in `rx8130`, experimental, not yet verified on hardware): the Epson RX8130CE calendar codec with the WEEK register computed from the date, one battery-backed daily alarm on `AIE`, `Status` for the `VLF`, `AF` and `RSF` flags, and the blocking `Rx8130` driver (`hal`) whose `init(Backup)` sets up the backup supply.
- `tamer::calendar` (compiled with `ds3231` or `rx8130`): the chip-independent calendar types, `DateTime`, `Weekday`, `FieldError` and `DailyAlarm`, with the BCD, leap-year and month-length helpers that both real-time clock drivers share.
- `just test-rx8130`, part of `just verify` and `just ci-test`, covers the `rx8130` feature alone and with `hal` and `ds3231`.
- `rustyfarian-esp-hal-peripherals` and `rustyfarian-esp-idf-peripherals`: opt-in `rx8130` and `ds3231` features forward to `tamer` with `hal`, so the driver types reach a consumer through the tier crate with no tier module.
- `tamer::rx8130::Error` and `tamer::ds3231::Error` implement `core::error::Error` (with `hal`), so a driver error converts into `Box<dyn Error>` or `anyhow::Error` with `?`.
- `tamer::calendar::FieldError::Weekday`: `rx8130::parse_datetime` reports a WEEK register that names no single day, including a cold chip's `WEEK = 0`, as this variant instead of `Day`.
- `tamer::analog::read_average::<R, N>(&mut reader)` reads an `AnalogRead` `N` times back to back and returns the truncated average; `N` must be in `1..=65536`, checked at compile time, and the first read error is returned.
- `tamer::hysteresis::SchmittTrigger` (also at the root and in the prelude): `new(fall_below, rise_at, initial_high)` goes high at or above `rise_at`, goes low below `fall_below` and holds in between; it composes with `HallSensor::deviation`.
- `tamer::i2c_scan` (behind `hal`): `scan`, `probe`, `Probe::{Write, Read}`, `Presence<E>` and `name_of` find devices that acknowledge their address; every no-acknowledge is absent, any other error is a `Presence::Fault` that keeps the bus error, and an address above `0x7F` is absent without bus traffic; the module is not re-exported at the root.
- `tamer::line::LineBuffer<N>` (also at the root and in the prelude): an allocation-free line accumulator in which CR, LF and CRLF each end a line once, and over-long lines are dropped.
- `tamer::edge::EdgeLatch` (also at the root and in the prelude): turns a wrapping ISR edge counter into "fired since the last call", with an asserted-at-arm flag.
- `tamer::calendar::DailyAlarm::from_minute_of_day` and `tamer::calendar::next_minute_alarm` (under `ds3231` or `rx8130`): the daily alarm for the minute after a `DateTime`, `None` from second 58 on.

### Changed
- The eight B3F examples (`hal_*_b3f`, `idf_*_b3f`) use the tier `button::input_button` helper (default `ButtonConfig` timing) instead of a raw pin and `EdgeDetector`, require the `button` feature, and print `click`, `double click` and `long press` besides `pressed` / `released`; a button held at boot no longer prints a spurious first edge.
- `rustyfarian-esp-idf-peripherals`: in a build at `opt-level = 0` or with debug assertions, `rotary::Encoder::new` fails with `EncoderError::IramIsrUnoptimisedBuild` when the GPIO ISR service already exists, so such a build supports one encoder, created before any other GPIO interrupt user; build this crate with `opt-level` 1 or more and `debug-assertions = false` (a per-package profile override is enough) or with `--release` to lift the limit.
- `rustyfarian-esp-idf-peripherals`: the ISR context is allocated with `heap_caps_malloc(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)` in both modes, so it cannot land in PSRAM; an allocation failure returns `EncoderError::NoInternalMemory`.
- `rustyfarian-esp-idf-peripherals`: the encoder ISR is placed in IRAM (`.iram1.rustyfarian_rotary_isr`) in both modes, so a default-mode encoder is expected to also survive a service installed with the IRAM flag (release builds only; not validated on hardware).
- `rustyfarian-esp-idf-peripherals`: `Encoder::set_position` and `reset` close the ISR gate while they run, so an edge in that window is dropped; the former critical-section lock deferred it instead, so a default-mode caller can now lose a detent there.
- `rustyfarian-esp-idf-peripherals`: a pin number the GPIO input registers cannot represent (32 or more on the C3 and C6) now returns `EncoderError::InvalidConfig` in every mode.
- `rustyfarian-esp-idf-peripherals`: the ISR is the single owner of the decoder and reads the pins from the GPIO input registers; `position()`, `edge_count()` and `skipped_count()` read atomics without a lock, and `set_position` and `reset` briefly close an ISR gate.
- `rustyfarian-esp-idf-peripherals`: `Drop` quiesces the ISR with a bounded wait on a busy flag and the existing IPC barrier on dual-core chips.
- `tamer::rotary`: `QuadratureDecoder::update` decodes arithmetically instead of through a lookup table; the results are unchanged and tested against the old table over all 16 transitions.
- `rustyfarian-esp-idf-peripherals`: `esp-idf-hal` installs the GPIO ISR service lazily, so an `Encoder` with `iram_isr` set must be created before any `PinDriver::enable_interrupt`; the reverse order already failed with `INVALID_STATE` and still does.
- `rustyfarian-esp-hal-peripherals`: `rotary::InterruptEncoder` is built on `QuadratureEncoder`, and the idf `rotary::Encoder` is built on the idf `QuadratureEncoder`; both keep their public API, bounds and errors.
- `rustyfarian-esp-idf-peripherals`: the encoder construction logs (init, configuring A and B) are `debug!` instead of `info!`, so both tiers print the same boot output.
- The rotary examples simplify: `hal_{c3,c6,esp32}_rotary_isr` and `idf_{c3,c6,esp32,s3}_rotary` log `button: {:?}` instead of a five-arm match, and the idf ones use `std::time::Instant` instead of an FFI helper; the printed output is unchanged.
- `tamer::ds3231`'s `DateTime`, `Weekday`, `FieldError`, `DailyAlarm` and the calendar helpers now live in `tamer::calendar`; `ds3231` re-exports them unchanged, so existing paths keep compiling.

### Fixed
- `rustyfarian-esp-idf-peripherals`: holds `libc` below 0.2.192 (`>=0.2.190, <0.2.192`); a fresh resolve otherwise picks 0.2.192, which dropped `flock` for ESP-IDF and breaks the `esp-idf-sys` 0.39 build on every ESP-IDF target.
- `rustyfarian-esp-hal-peripherals`: holds `esp-rom-sys` at `=0.1.5`; a fresh resolve otherwise picks 0.1.6, which needs rustc 1.100 and breaks builds on the tier's MSRV 1.95 and the `esp` 1.97 toolchain.

## [0.3.0] - 2026-12-04

Wave: `2026-12`

All four crates move to the family wave 2026-12 stack (`esp-hal` 1.2.3, `esp-idf-hal` 0.48); `tamer` and `signwriter` change in version only, and no public API changes.

### Migration
- **Breaking:** `rustyfarian-esp-idf-peripherals` requires `esp-idf-hal` 0.48, `esp-idf-svc` 0.54 and `esp-idf-sys` 0.39 (`embuild` 0.33.7 or newer); its drivers take `esp-idf-hal` pins and peripherals, so the firmware moves to 0.48 with it.
- Firmware on ESP-IDF v6 adds `--cfg espidf_picolibc` to the `rustflags` of its `*-espidf` target, next to `--cfg espidf_time64`; without it `esp-idf-sys` 0.39 stops with "The ESP-IDF is built with picolibc, but the `libc` crate is not". Cargo does not read this workspace's `.cargo/config.toml` for downstream users.
- **Breaking:** `rustyfarian-esp-hal-peripherals` pins `esp-hal = "=1.2.3"` (was `=1.2.2`); a firmware that pins `esp-hal` exactly moves its pin too.

### Added
- Remote bench: `just bench-submit BOARD EXAMPLE` uploads a merged image (`just bench-image`) and the scenario to a bench host and waits for the unattended verdict, `just bench-boards` lists its boards, and `just secrets-edit` keeps the settings in a git-ignored SOPS file (`bench/README.md`).
- Bench check `c3/ir-rx`: `hal_c3_ir_rx` must decode 20 consecutive NEC frames from a C6 running `hal_c6_ir_tx`.

### Changed
- The workspace declares the family wave `2026-12` (`[workspace.metadata.rustyfarian]`) and builds against its stack: `esp-hal` 1.2.3, `esp-idf-hal` 0.48, `esp-idf-svc` 0.54, `esp-idf-sys` 0.39, `embuild` 0.33.7, ESP-IDF v6.1 with `espidf_time64` and `espidf_picolibc`.
- The ESP-IDF crates, `embassy-futures` and `critical-section` are caret requirements now (were exact pins), so the tiers combine with other libraries of the same wave; the esp-hal train stays pinned exactly.
- `esp-idf-hal` 0.48 takes an RTC-capable pad off the RTC IO mux (`rtc_gpio_deinit`) whenever a `PinDriver` is created on the ESP32, S3 and C6; nothing in these crates sets a deep-sleep hold or wake pin (source-read only), so a firmware that sets one before creating a driver on that pad re-checks it on 0.48.
- The bench runner is pinned to rustyfarian-bench `v0.9.0`, which reads `bench/bench.local.toml`.

## [0.2.1] - 2026-11-22

### Added
- `tamer::ir` (opt-in `ir`): a data-driven IR pulse codec (`PulseCodec`, NEC preset and repeat helpers, `FrameAssembler`, `carrier_ticks`, `PulseSink` / `PulseSource` with mocks), bridged to the RMT by the esp-hal tier's `ir::IrTransmitter` / `IrReceiver` with examples `hal_c3_ir_tx` / `hal_c3_ir_rx` / `hal_c6_ir_tx` (NEC only, boot log with both carrier predictions) and bench check `c6/ir-tx`; compile-verified on all four chips; C6 → C3 NEC end to end verified on hardware, the RMT carrier frequency itself still unmeasured.
- `tamer::staged`: `StagedTimer` steps a borrowed `&[Stage]` table on a caller-driven clock in `StagedMode::Once` or `Loop`, `stage()` names the stage of the latest step, and an empty table reports `Finished` on the first update.
- `tamer::sht3x` (opt-in `sht3x`): CRC and fixed-point conversion, the sans-IO `SingleShot` machine, and the `Sht3x` driver (`hal`, `measure_async` with `hal-async`) that waits out a command left in flight; examples `{hal,idf}_{c3,c6}_sht3x`, verified on hardware on the C6 (`c6/sht3x`).
- `tamer::hx711` (opt-in `hx711`, experimental, not yet verified on hardware): sign extension, `Gain`, `Calibration` with a 16-byte codec, the `LoadCellScale<N>` weigh pipeline, `InterruptMask`, and the blocking `Hx711` driver (`hal`), which completes the pulse train clock-only on a pin fault.
- Both tiers' opt-in `hx711` feature ships `hx711::MaskedSection` (esp-hal `critical_section`, ESP-IDF `IsrCriticalSection`), with examples `{hal,idf}_{c3,c6}_hx711` and bench checks `c3/hx711` / `c6/hx711`.
- `smoothing::SignedSlidingAverage<N>`, `mock::MockOutputPin`, `just test-sht3x` / `test-hx711` (both in `verify` and `ci-test`), and `just build-all-examples [filter]` (family recipe contract J26).

### Changed
- ESP-IDF examples build against ESP-IDF v6.1 (was v5.3.3), and `.cargo/config.toml` is committed, replacing `just setup-cargo-config`; the libraries pin no ESP-IDF version (they still build against v5.3.3) and downstream Cargo never reads the file.
- CI runs on the shared `rustyfarian-ci` workflows and setup actions, one `just ci-<job>` per job (`just act` runs them locally), with a per-chip `Cross-target IDF` workflow and the Xtensa toolchain at `1.97.0.0`.
- Family conventions: `setup esp|avr`, `act list`, `release-publish`, a new `semver` recipe, `ci` = `verify deny`; chip token `esp` → `esp32`; bench board `feather-v2` → `esp32-feather`, runner `v0.6.0`, git-ignored `bench/bench.local.toml`.
- Bench pogo set ([ADR-015](docs/adr/015-pogo-ports.md)): rig pages list the pogos and button pin, the EC11 check moves to `c3-rotary/rotary`; README and AGENTS frame the repo as input and output peripherals; `deny` ignores RUSTSEC-2026-0543 until `esp-idf-sys` drops `build-time`.

### Fixed
- `IrReceiver::receive` no longer loses frames after a timeout on the ESP32-C3: it now waits the configured idle time, but at least 10 ms, after aborting a reception, so a call can take up to `timeout_ms` plus that wait.

## [0.2.0] - 2026-11-12

### Added
- `signwriter` (new crate): a `no_std` driver for 128x64 I2C OLEDs that tells an SSD1306 from an SH1106 and survives hot-plug ([ADR-013](docs/adr/013-signwriter.md)).
- `tamer` sensors: an I2C `Mpu6050` driver with `TiltEstimator`, and an I2C `Bme680` driver that is experimental (not yet verified on hardware).
- `tamer` feature `hal-async`: `Bme680::measure_async` and `Mpu6050::calibrate_async` over the same sans-IO machines as the blocking runners ([ADR-010](docs/adr/010-shared-logic-ladder.md)).
- `tamer` primitives: `hotplug`, `burst`, `latch::OnceLatch`, `HallSensor::pole`, `ToneOutput::duty`, `AnalogCalibration::range_or`, `presence::SessionState`, and `mock::MockI2c`.
- `tamer::rotary`: the `RotaryEncoder` trait, `QuadratureDecoder::try_new`, and the `edge_count` / `skipped_count` diagnostics.
- `rustyfarian-esp-hal-peripherals`: the ISR-decoded `rotary::InterruptEncoder`, the async `rotary::Encoder`, and `analog::AdcReader`.
- `rustyfarian-esp-idf-peripherals`: `analog::AdcReader`, and `edge_count` / `skipped_count` on `rotary::Encoder`.
- Both tiers: board profiles (`board-*` features) that pick the I2C pins per board ([ADR-014](docs/adr/014-board-profiles.md)).
- Examples for button, rotary, OLED, MPU6050, BME680 and ADC across ESP32, C3, C6 and S3, and `tamer` on an Arduino Nano (`examples/avr-nano-tamer`).
- `just bench`: guided on-device checks through `rustyfarian-bench` ([ADR-011](docs/adr/011-adopt-rustyfarian-bench.md)), plus chip-matrix check and link recipes in CI.

### Changed
- BREAKING: `bme680::Error` and `mpu6050::Error` gain a `Sequence` variant.
- `tamer::rotary` positions wrap at the `i32` limits instead of panicking in debug builds.
- ESP32-C3 examples follow one pin map: I2C on SDA 6 / SCL 7, buzzer on GPIO 10 ([ADR-012](docs/adr/012-esp32-c3-pin-map.md)).

### Fixed
- ESP-IDF `rotary::Encoder`: no `critical_section` in the ISR, which crashed an ESP32-S3.
- ESP-IDF `rotary::Encoder`: no use-after-free on drop on dual-core chips, and no position drift from edges during `new`, `set_position` or `reset`.
- esp-hal ADC reads load the efuse init code, as ESP-IDF does.
- `tamer::bme680` decodes `par_h1`, `par_h2` and `range_sw_err` correctly.
- `tamer::mpu6050::AccelCalibration` sums no longer overflow on long runs.
- `tamer::presence` keeps `last_onset_age` exact across `restore`.

## [0.1.0] - 2026-09-26

First release: the pure `no_std` `tamer` core plus thin esp-hal and ESP-IDF hardware tiers.

### Added
- `tamer` digital inputs: `debounce`, `presence` (incl. `PresenceSession`), `rotary`, `button`, `touch` gestures.
- `tamer` analog and sensors: `analog`, `hall`, `smoothing`, `range_map`, `mpu6050`, and opt-in `tilt`.
- `tamer` outputs: `tone` sequencer and ITU-R `morse` keyer, both timing-agnostic.
- Optional `hal` feature with `embedded-hal` adapters and `MockInputPin` for host tests.
- `rustyfarian-esp-idf-peripherals`: interrupt-driven rotary `Encoder`, hardware-verified on ESP32-S3.
- `rustyfarian-esp-hal-peripherals`: skeleton that re-exports `tamer`, with chip features for C3/C6/ESP32/S3.
- ESP32-C3 examples on both tiers, plus `idf_s3_rotary`.

### Requirements
- `tamer` needs Rust 1.88+; the hardware tiers need 1.95+.
- Pinned to `esp-hal 1.2.2` and `esp-idf-hal 0.47.0` / `esp-idf-svc 0.53.0` / `esp-idf-sys 0.38.1`.
