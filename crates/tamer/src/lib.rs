#![cfg_attr(not(test), no_std)]
//! `tamer` — taming unruly hardware inputs and sequencing outputs into clean, testable logic.
//!
//! `tamer` is the pure, host-buildable core of the rustyfarian *peripherals*
//! stack. It holds the logic that has no business touching hardware —
//! debounce state machines, rotary-encoder quadrature decoding, button events
//! (press, release, long-press, double-click), and tone/duration sequencing.
//! See the [Status](#status) section for what has landed.
//!
//! The physical world is noisy. Mechanical buttons bounce; rotary encoders emit
//! ragged quadrature transitions; lines float when nothing drives them. `tamer`
//! is the act that turns that mess into a calm, predictable stream of events —
//! and, because none of that logic needs a chip, all of it can be unit-tested on
//! your laptop without an ESP32 or an ESP toolchain.
//!
//! # Rustyfarian philosophy
//!
//! This crate embodies the family principle of **extracting testable pure logic
//! from hardware-specific code** — common in application development, rare in
//! embedded Rust:
//!
//! - **Pure logic lives here.** Decoding and timing state machines are plain
//!   Rust with no hardware dependency, so they are fully host-testable.
//! - **Trait-first.** Every hardware interaction is expressed behind a trait;
//!   consumers program against the trait, not a concrete pin type.
//! - **A `Noop*` mock ships with every trait.** Downstream test suites use the
//!   crate's own mocks rather than inventing their own. Seam-free pure modules
//!   ([`hall`], [`hotplug`], [`mpu6050`], [`touch`]) have no trait to mock — the raw-sample
//!   feed itself is the test seam.
//! - **The `hal` feature is the only hardware seam.** Enabling it adds thin
//!   adapters over `embedded_hal::digital::InputPin` (and `OutputPin` for the
//!   HX711 clock) that feed the pure logic, plus the `embedded_hal::i2c::I2c` / `embedded_hal::delay::DelayNs`
//!   sensor drivers such as [`Mpu6050`]; the default build pulls in nothing
//!   hardware-related.
//! - **`hal-async` adds opt-in async runners.** It implies `hal` and pulls in
//!   `embedded-hal-async`; `Bme680::measure_async`, `Mpu6050::calibrate_async` and
//!   `Sht3x::measure_async`
//!   drive the same sans-io machines as their blocking twins, for executors
//!   such as embassy. It is not a default feature.
//!
//! The thin, chip-specific glue lives in the companion hardware crates
//! (`rustyfarian-esp-hal-peripherals` for bare-metal esp-hal, and
//! `rustyfarian-esp-idf-peripherals` for ESP-IDF / std), which re-export this
//! crate so firmware needs a single import.
//!
//! # Status
//!
//! The following primitives have landed:
//!
//! - [`analog`] — raw ADC range normalization and deadbanded analog movement,
//!   plus [`read_average`](analog::read_average), an N-sample average of an
//!   [`AnalogRead`] source.
//! - [`hysteresis`] — [`SchmittTrigger`], a threshold with a hysteresis band
//!   that does not chatter near the threshold (e.g. an LDR dark detector).
//! - [`line`](mod@line) — [`LineBuffer`], a fixed-capacity buffer that assembles a
//!   line of bytes (e.g. from a serial console).
//! - [`edge`] — [`EdgeLatch`], which turns a wrapping edge counter that an ISR
//!   increments (e.g. an RTC alarm line) into "one or more edges since the
//!   previous call"; several edges between two calls give one report.
//! - `i2c_scan` (feature `hal`) — an I2C bus address scanner (`scan`, `probe`, and
//!   the `Probe` / `Presence` types); nothing is re-exported at the root, because its `Presence<E>`
//!   would clash with [`presence::Presence`].
//! - [`debounce`] — sampled-input debounce state machine and edge detector.
//! - [`latch`] — report-once latch for persistent conditions
//! - [`hall`] — Hall-effect magnetic presence detection via configurable
//!   deviation threshold; calibrates the no-magnet midpoint from samples.
//! - [`smoothing`] — fixed-size O(1) sliding-window averages (unsigned and
//!   signed ([`SignedSlidingAverage`])) and an
//!   exponential moving average ([`EmaFilter`]) for absorbing ADC
//!   quantization noise before threshold evaluation.
//! - [`presence`] — polarity-aware debounced present / absent detection for
//!   digital sensors, plus [`PresenceSession`]:
//!   warm-up-gated session counting with dwell tracking for latched sensors
//!   such as PIR modules, with `snapshot` / `restore` of the session across a
//!   tick-base reset (e.g. deep sleep).
//! - [`range_map`] — clamped linear remap from a `u16` analog reading to a
//!   `u8` output (e.g. ADC counts to LEDC PWM duty).
//! - [`rotary`] — quadrature / Gray-code decoding with detent handling, plus the tier-agnostic [`RotaryEncoder`] trait and its `NoopRotaryEncoder` mock.
//! - [`button`] — press / release / click / double-click / long-press events,
//!   built on the [`debounce`] edge detector.
//! - [`burst`] — a transition-burst detector: a count of transitions inside a
//!   time window raises `Burst`, a quiet timeout raises `Quiet`.
//! - [`mpu6050`] — MPU6050 IMU register map, raw-burst parsing, and
//!   accelerometer offset calibration (with the sans-io [`OffsetSampler`](mpu6050::OffsetSampler)
//!   action machine); `tamer`'s first device-named module.
//!   With `hal` it adds the [`Mpu6050`] I2C driver; with `tilt`, the
//!   [`TiltEstimator`] smoothed tilt angle.
//! - `bme680` (feature `bme680`) — BME680 environmental-sensor register map,
//!   raw-block parsing, and Bosch SensorAPI v4.4.8 float compensation
//!   (temperature, pressure, humidity, gas resistance).
//!   With `hal` it adds the [`Bme680`] I2C driver.
//!   Experimental: not yet verified on hardware.
//! - `sht3x` (feature `sht3x`) — Sensirion SHT3x temperature / humidity
//!   command set, CRC-8, fixed-point conversion (centi-degrees, centi-percent,
//!   rounded to nearest), and the sans-io `SingleShot` action machine.
//!   With `hal` it adds the [`Sht3x`] I2C driver.
//!   Experimental: not yet verified on hardware.
//! - `hx711` (feature `hx711`) — HX711 load-cell ADC: sign extension, the
//!   tare / scale / temperature-compensation pipeline (`LoadCellScale`) with
//!   a 16-byte calibration codec, and the `InterruptMask` trait guarding the
//!   pulse train.
//!   With `hal` it adds the `Hx711` driver over `InputPin` and `OutputPin`.
//!   Experimental: not yet verified on hardware.
//! - `ds3231` (feature `ds3231`) — DS3231 real-time clock: BCD calendar codec
//!   with a validated `DateTime` (2000–2099, ISO weekday), the
//!   battery-backed `DailyAlarm` in the alarm-2 registers (with a
//!   `next_minute_alarm` helper in `calendar`), and status /
//!   temperature decoding.
//!   With `hal` it adds the `Ds3231` I2C driver.
//!   Experimental: not yet verified on hardware.
//! - `rx8130` (feature `rx8130`) — Epson RX8130CE real-time clock: BCD
//!   calendar codec with the one-bit-per-day week register, the
//!   battery-backed `DailyAlarm`, and flag decoding; shares the `calendar`
//!   value types with `ds3231`.
//!   With `hal` it adds the `Rx8130` I2C driver.
//!   Experimental: not yet verified on hardware.
//! - `bh1750` (feature `bh1750`) — BH1750FVI ambient-light sensor: opcodes
//!   and fixed-point lux conversion (decilux, rounded to nearest).
//!   With `hal` it adds the `Bh1750` I2C driver (continuous and one-time
//!   modes).
//!   Experimental: not yet verified on hardware.
//! - [`tone`] — a tone/duration sequencer (melody player) stepping a borrowed
//!   `&[Note]` table into [`ToneOutput`] values;
//!   `tamer`'s first output/actuator primitive, feeding a buzzer/PWM/DAC
//!   adapter downstream.
//! - [`morse`] — a Morse-code keyer stepping a borrowed message `&[u8]` into
//!   [`KeyState`] on/off values per ITU-R M.1677-1 timing;
//!   `tamer`'s second output/actuator primitive, feeding an active-buzzer/LED
//!   adapter downstream.
//! - [`staged`] — a staged step timer: a borrowed `&[Stage]` table of
//!   `count` steps of `interval_ticks` each, reported as `Step` events and,
//!   in `Once` mode, one `Finished`, or repeated forever in `Loop` mode,
//!   on a caller-driven tick clock; it only says when, never what a step does.
//! - [`polarity`] — [`Polarity`], the raw-level to logical-state mapping shared
//!   by inputs ([`presence`]) and outputs ([`led`]).
//! - [`led`] — a polarity-aware GPIO [`Led`] (`hal`) and a pure repeating
//!   [`Blinker`] that emits [`KeyState`] on a caller-driven tick clock.
//! - [`touch`] — touch event detection: raw `Down`/`Move`/`Up` contact edges
//!   plus derived `Tap`/`LongPress`/`Swipe` gestures from per-frame
//!   `Option<TouchPoint>` samples; chip-agnostic, works on controllers
//!   without a hardware gesture engine.
//! - [`hotplug`] — attach/detach decisions for a removable device from
//!   per-probe `ok` outcomes: an attach debounce window plus a consecutive
//!   failure count for detach.
//! - `ir` (feature `ir`) — an infrared pulse codec whose timings are data
//!   (standard NEC is one preset, with address/command helpers and a repeat
//!   check), plus a sans-io frame assembler that turns edge timestamps into
//!   a pulse list. Pure; the RMT/GPIO feed lives in the hardware tiers.
//!
//! Still pending (arrive on demand, driven by real downstream needs):
//!
//! - `display` — pure, host-testable UI *logic* above a `DrawTarget`, composing
//!   with [`touch`]: touch-region hit-testing first, then framebuffer dirty-rect
//!   diffing. `embedded-graphics` stays the display HAL — `tamer` grows no
//!   display trait and no `embedded-graphics` dependency, and text / layout are
//!   reused upstream. See ADR-008 for the full rationale.

/// Debounced digital input — [`Debouncer`](debounce::Debouncer),
/// [`Edge`](debounce::Edge), and [`EdgeDetector`](debounce::EdgeDetector).
///
/// Enable the `hal` feature to get the `DebouncedInput` adapter that reads
/// an `embedded-hal` `InputPin` directly.
pub mod debounce;
pub use debounce::{Debouncer, Edge, EdgeDetector};

#[cfg(feature = "hal")]
pub use debounce::DebouncedInput;

/// Analog input helpers — [`AnalogCalibration`](analog::AnalogCalibration),
/// [`AnalogRange`](analog::AnalogRange), [`AnalogValue`](analog::AnalogValue), and
/// [`AnalogInput`](analog::AnalogInput).
///
/// This module is HAL-agnostic.
/// Hardware tiers feed it raw ADC samples; host tests can use
/// [`MockAnalogRead`](analog::MockAnalogRead).
pub mod analog;
pub use analog::{
    AnalogCalibration, AnalogInput, AnalogRange, AnalogRead, AnalogSample, AnalogValue,
    MockAnalogRead,
};

/// Report-once latch — [`OnceLatch`](latch::OnceLatch).
///
/// Suppresses repeated reports of a persistent condition and re-arms when it clears.
pub mod latch;
pub use latch::OnceLatch;

/// Hall-effect magnetic presence detection — [`HallSensor`](hall::HallSensor)
/// and [`HallCalibrationError`](hall::HallCalibrationError).
///
/// Pure, HAL-agnostic threshold evaluator: feed raw ADC samples, calibrate
/// the no-magnet midpoint with
/// [`calibrate_from_samples`](hall::HallSensor::calibrate_from_samples), and
/// call [`evaluate`](hall::HallSensor::evaluate) to obtain a
/// [`Presence`](presence::Presence) reading.
pub mod hall;
pub use hall::{HallCalibrationError, HallSensor, Pole};

/// Threshold with a hysteresis band — [`SchmittTrigger`](hysteresis::SchmittTrigger).
///
/// Goes high at or above one threshold and low below a second, lower one, and
/// holds its state in between, so a value near the threshold does not chatter.
/// Feed it any `u16` level: a raw ADC reading, a smoothed one, or
/// [`HallSensor::deviation`](hall::HallSensor::deviation).
pub mod hysteresis;
pub use hysteresis::SchmittTrigger;

/// Line assembly — [`LineBuffer`](line::LineBuffer).
///
/// A fixed-capacity, allocation-free buffer that collects bytes (e.g. from a
/// serial console) into one line at a time.
pub mod line;
pub use line::LineBuffer;

/// Edge-counter latch — [`EdgeLatch`](edge::EdgeLatch).
///
/// Reports whether one or more edges were counted by an ISR on a wrapping
/// counter since the previous call; several edges give one report.
pub mod edge;
pub use edge::EdgeLatch;

/// I2C bus address scanner — `scan`, `probe`, and the `Probe` and `Presence`
/// types.
///
/// Gated behind the `hal` feature.
/// Nothing here is re-exported at the crate root or in the prelude: its
/// `Presence<E>` is a different type from the digital [`presence::Presence`].
#[cfg(feature = "hal")]
pub mod i2c_scan;

/// Sliding-window average smoothers — [`SlidingAverage`](smoothing::SlidingAverage)
/// and its signed sibling [`SignedSlidingAverage`](smoothing::SignedSlidingAverage) —
/// and exponential moving average filter — [`EmaFilter`](smoothing::EmaFilter).
///
/// `SlidingAverage` maintains a circular `[u16; N]` buffer with a running
/// `u32` sum so each `push` is O(1);
/// `SignedSlidingAverage` does the same over `i32` samples with an `i64` sum.
/// `EmaFilter` is its `f32`, exponentially-weighted sibling: a single
/// accumulator updated by `output = alpha * input + (1 - alpha) * previous`.
/// Compose with [`hall`] or any threshold-based evaluator to absorb ADC
/// quantization noise before detection.
pub mod smoothing;
pub use smoothing::{EmaFilter, SignedSlidingAverage, SlidingAverage};

/// Digital presence detection — [`Presence`](presence::Presence),
/// [`Polarity`](presence::Polarity), and
/// [`DigitalPresence`](presence::DigitalPresence) — plus
/// [`PresenceSession`](presence::PresenceSession), a warm-up-gated session
/// layer that counts sessions and measures dwell above a `Presence` stream.
///
/// Enable the `hal` feature to get the `DigitalPresenceInput` adapter that
/// reads an `embedded-hal` `InputPin` directly.
pub mod presence;

/// Polarity — [`Polarity`](polarity::Polarity), how a raw GPIO level maps to a
/// logical active state, for inputs ([`map`](polarity::Polarity::map)) and
/// outputs ([`level`](polarity::Polarity::level)).
///
/// Also reachable as [`presence::Polarity`], [`led::Polarity`] and
/// [`prelude::Polarity`].
pub mod polarity;

/// Transition-burst detection — [`BurstDetector`](burst::BurstDetector) and
/// [`BurstEvent`](burst::BurstEvent).
pub mod burst;
pub use burst::{BurstDetector, BurstEvent};
pub use presence::{
    DigitalPresence, Polarity, Presence, PresenceSession, SessionEvent, SessionPhase, SessionState,
    TriggerMode,
};

#[cfg(feature = "hal")]
pub use presence::DigitalPresenceInput;

/// Clamped linear remap from a `u16` analog reading to a `u8` output —
/// [`RangeMap`](range_map::RangeMap).
///
/// This module is HAL-agnostic and imports nothing outside `tamer`.
/// Pair it with [`analog`] (and [`smoothing`] for noisy sources) to turn a
/// raw ADC reading into a PWM duty or similar `u8` output.
pub mod range_map;
pub use range_map::RangeMap;

/// Quadrature rotary encoder decoder — [`QuadratureDecoder`](rotary::QuadratureDecoder)
/// and [`EncoderDirection`](rotary::EncoderDirection), plus the [`RotaryEncoder`](rotary::RotaryEncoder) trait and `NoopRotaryEncoder` mock.
///
/// Enable the `hal` feature to get the `QuadratureInput` adapter that reads
/// two `embedded-hal` `InputPin`s directly.
pub mod rotary;
#[cfg(not(target_arch = "avr"))]
pub use rotary::SeqMailbox;
pub use rotary::{
    DetentStepsError, EncoderDirection, NoopRotaryEncoder, QuadratureDecoder, RotaryEncoder,
};

#[cfg(feature = "hal")]
pub use rotary::QuadratureInput;

/// Button-event decoder — [`ButtonDecoder`](button::ButtonDecoder) and
/// [`ButtonEvent`](button::ButtonEvent). Debounces a press/release signal (via
/// the [`debounce`] edge detector) and emits press, release, click,
/// double-click, and long-press events.
///
/// Enable the `hal` feature to get the `ButtonInput` adapter that reads an
/// `embedded-hal` `InputPin` (active-low or active-high) directly.
pub mod button;
pub use button::{ButtonConfig, ButtonDecoder, ButtonEvent};

#[cfg(feature = "hal")]
pub use button::ButtonInput;

/// Mocks for unit-testing the `hal` adapters and drivers.
///
/// [`MockInputPin`](mock::MockInputPin) implements
/// `embedded_hal::digital::InputPin` with an `Infallible` error type.
/// [`MockOutputPin`](mock::MockOutputPin) is the `OutputPin` counterpart that counts rising edges.
/// [`MockI2c`](mock::MockI2c) replays a scripted slice of
/// [`Transaction`](mock::Transaction)s as an `embedded_hal::i2c::I2c`, and
/// [`NoopDelay`](mock::NoopDelay) is a no-op `DelayNs`.
/// Downstream crates should use them as drop-ins for real hardware in host tests.
#[cfg(feature = "hal")]
pub mod mock;

#[cfg(feature = "hal")]
pub use mock::{MockI2c, MockInputPin, MockOutputPin, NoopDelay};

/// MPU6050 IMU protocol constants, raw-burst parsing, and accelerometer
/// calibration — [`RawReading`](mpu6050::RawReading),
/// [`parse_raw`](mpu6050::parse_raw), [`AccelCalibration`](mpu6050::AccelCalibration),
/// [`AccelOffsets`](mpu6050::AccelOffsets), and [`apply_offsets`](mpu6050::apply_offsets).
///
/// The protocol types are HAL-agnostic: the caller may perform the I2C burst
/// read itself and feed the 14-byte buffer in. Enable the `hal` feature for
/// the [`Mpu6050`] driver over `embedded_hal::i2c::I2c`
/// (errors in [`mpu6050::Error`]), and the `tilt` feature for
/// `tamer::tilt`'s `atan2`-based trigonometry and the
/// [`TiltEstimator`].
pub mod mpu6050;
pub use mpu6050::{apply_offsets, parse_raw, AccelCalibration, AccelOffsets, RawReading};

#[cfg(feature = "hal")]
pub use mpu6050::Mpu6050;

#[cfg(feature = "tilt")]
pub use mpu6050::TiltEstimator;

/// Scale-free two-axis tilt-angle trigonometry —
/// [`tilt_degrees`](tilt::tilt_degrees) and [`tilt_degrees_i32`](tilt::tilt_degrees_i32).
///
/// Gated behind the `tilt` feature because `atan2` needs [`micromath`], a
/// `no_std` CORDIC approximation library — `tamer`'s only floating-point
/// trigonometry dependency. Pair with [`mpu6050`] or any other accelerometer
/// source.
#[cfg(feature = "tilt")]
pub mod tilt;

#[cfg(feature = "tilt")]
pub use tilt::{tilt_degrees, tilt_degrees_i32};

/// BME680 environmental-sensor protocol constants, raw-block parsing, and
/// compensation — `CalibrationData`, `parse_raw`, `compensate`, `Reading`,
/// `res_heat`, and `measurement_duration_us`.
///
/// Gated behind the `bme680` feature, which adds no dependency: the Bosch
/// SensorAPI v4.4.8 float path needs only `core` `f32` arithmetic. The
/// typed driver arguments [`Oversampling`] and [`IirFilter`] are
/// re-exported at the crate root; the other names stay module-scoped
/// because they would collide with [`mpu6050`]'s.
///
/// Experimental: the driver and the compensation are not yet verified on
/// hardware, so readings and the API may change in a minor release.
#[cfg(feature = "bme680")]
pub mod bme680;

#[cfg(all(feature = "bme680", feature = "hal"))]
pub use bme680::Bme680;
#[cfg(feature = "bme680")]
pub use bme680::{IirFilter, Oversampling};

/// Sensirion SHT3x (SHT30 / SHT31 / SHT35) protocol constants, CRC-8,
/// fixed-point conversion, and the sans-io `SingleShot` action machine.
///
/// Gated behind the `sht3x` feature, which adds no dependency: the output is
/// fixed point (centi-degrees Celsius, centi-percent RH), so no float code
/// is needed. The driver arguments [`Repeatability`] and, under `hal`,
/// [`Sht3x`] are re-exported at the crate root; the other names stay
/// module-scoped because `Measurement`, `Status`, `Error`, `crc8` and
/// `I2C_ADDR` would collide with [`mpu6050`]'s and [`bme680`]'s.
///
/// Experimental: not yet verified on hardware, so readings and the API may
/// change in a minor release.
#[cfg(feature = "sht3x")]
pub mod sht3x;

#[cfg(feature = "sht3x")]
pub use sht3x::Repeatability;
#[cfg(all(feature = "sht3x", feature = "hal"))]
pub use sht3x::Sht3x;

/// Avia HX711 load-cell ADC protocol constants, sign extension, the tare /
/// scale / temperature-compensation pipeline, and the `InterruptMask` trait.
///
/// Gated behind the `hx711` feature, which adds no dependency.
/// The pipeline [`LoadCellScale`] and, under `hal`, the `Hx711` driver are
/// re-exported at the crate root; the other names stay module-scoped.
/// The 60 us power-down hazard of the pulse train is handled by passing an
/// `InterruptMask` to `Hx711::read` (ADR-016).
///
/// Experimental: not yet verified on hardware, so readings and the API may
/// change in a minor release.
#[cfg(feature = "hx711")]
pub mod hx711;

#[cfg(feature = "hx711")]
pub use hx711::LoadCellScale;

#[cfg(all(feature = "hx711", feature = "hal"))]
pub use hx711::Hx711;

/// Chip-independent calendar types (`DateTime`, `DailyAlarm`, `Weekday`) and
/// BCD helpers shared by the real-time-clock modules.
///
/// Compiled when the `ds3231` or the `rx8130` feature is enabled; adds no
/// dependency. The value types are re-exported at the crate root.
#[cfg(any(feature = "ds3231", feature = "rx8130"))]
pub mod calendar;

/// Maxim DS3231 real-time clock register map, BCD calendar codec, validated
/// `DateTime`, and the battery-backed daily alarm.
///
/// Gated behind the `ds3231` feature, which adds no dependency: the codec is
/// integer only. The value types [`DateTime`], [`DailyAlarm`] and [`Weekday`]
/// and, under `hal`, the `Ds3231` driver are re-exported at the crate root;
/// the other names stay module-scoped because `Status`, `Error` and
/// `I2C_ADDR` would collide with the other device modules'.
///
/// Experimental: not yet verified on hardware, so the API may change in a
/// minor release.
#[cfg(feature = "ds3231")]
pub mod ds3231;

/// Epson RX8130CE real-time clock register map, BCD calendar codec, and the
/// battery-backed daily alarm.
///
/// Gated behind the `rx8130` feature, which adds no dependency: the codec is
/// integer only. The calendar value types come from [`calendar`] and are
/// re-exported at the crate root; under `hal` the `Rx8130` driver is too. The
/// other names stay module-scoped because `Status`, `Error` and `I2C_ADDR`
/// would collide with the other device modules'.
///
/// Experimental: not yet verified on hardware, so the API may change in a
/// minor release.
#[cfg(feature = "rx8130")]
pub mod rx8130;

#[cfg(any(feature = "ds3231", feature = "rx8130"))]
pub use calendar::{DailyAlarm, DateTime, Weekday};
#[cfg(all(feature = "ds3231", feature = "hal"))]
pub use ds3231::Ds3231;
#[cfg(all(feature = "rx8130", feature = "hal"))]
pub use rx8130::Rx8130;

/// ROHM BH1750FVI ambient-light sensor opcodes and fixed-point lux
/// conversion.
///
/// Gated behind the `bh1750` feature, which adds no dependency: the output is
/// fixed point (decilux), so no float code is needed. Under `hal` the
/// `Bh1750` driver is re-exported at the crate root; the other names stay
/// module-scoped because `Resolution`, `Reading`, `Error` and `I2C_ADDR` would
/// read ambiguously or collide there.
///
/// Experimental: not yet verified on hardware, so readings and the API may
/// change in a minor release.
#[cfg(feature = "bh1750")]
pub mod bh1750;

#[cfg(all(feature = "bh1750", feature = "hal"))]
pub use bh1750::Bh1750;

/// Tone/duration sequencer (melody player) — [`ToneSequencer`], [`Note`],
/// [`SequenceMode`], [`ToneOutput`], and [`SequenceEvent`].
///
/// This module is HAL-agnostic and imports nothing outside `tamer`; it never
/// touches a pin, PWM peripheral, or DAC. `tamer`'s first output/actuator
/// primitive — a downstream hardware adapter drives a buzzer or speaker from
/// the [`ToneOutput`] values.
pub mod tone;
pub use tone::{Note, SequenceEvent, SequenceMode, ToneOutput, ToneSequencer};

/// Morse-code keyer — [`MorseKeyer`], [`MorseMode`], [`MorseEvent`], and
/// [`KeyState`].
///
/// This module is HAL-agnostic and imports nothing outside `tamer`; it never
/// touches a pin or GPIO peripheral. `tamer`'s second output/actuator
/// primitive after [`tone`] — a downstream hardware adapter drives an active
/// buzzer or LED from the [`KeyState`] values.
pub mod morse;
pub use morse::{KeyState, MorseEvent, MorseKeyer, MorseMode};

/// Staged step timer — [`StagedTimer`], [`Stage`], [`StagedMode`], and [`StagedEvent`].
///
/// This module is HAL-agnostic and imports nothing outside `tamer`; it only
/// reports when a step is due and leaves the per-step work to the caller.
/// A schedule primitive beside [`tone`] and [`morse`].
pub mod staged;
pub use staged::{Stage, StagedEvent, StagedMode, StagedTimer};

/// GPIO LED and blinker — [`Led`](led::Led) (`hal`) and the pure
/// [`Blinker`](led::Blinker).
///
/// `Led` owns an `embedded-hal` `OutputPin` and applies a [`Polarity`] so the
/// caller thinks in on/off.
/// `Blinker` is a pin-free repeating on/off schedule on a caller-driven tick
/// clock that emits [`KeyState`], so one application line can drive a `Led` or
/// any other [`KeyState`] sink.
pub mod led;
pub use led::Blinker;

#[cfg(feature = "hal")]
pub use led::Led;

/// Touch-panel event detection — [`TouchTracker`](touch::TouchTracker),
/// [`TouchEvent`](touch::TouchEvent), [`TouchPoint`](touch::TouchPoint), and
/// [`SwipeDirection`](touch::SwipeDirection).
///
/// This module is HAL-agnostic and imports nothing outside `tamer` — no
/// `embedded-hal` touch trait exists, so the chip driver feeds decoded,
/// calibrated `Option<TouchPoint>` frames straight into the pure tracker.
/// Resistive controllers debounce the raw touched flag upstream with a
/// [`Debouncer`](debounce::Debouncer).
pub mod touch;
pub use touch::{SwipeDirection, TouchEvent, TouchPoint, TouchTracker};

/// Hot-plug attach/detach decisions — [`Hotplug`](hotplug::Hotplug) and
/// [`Transition`](hotplug::Transition).
///
/// This module is HAL-agnostic and imports nothing outside `tamer` — the
/// caller probes the bus and feeds each outcome as an `ok: bool`. Attach reuses
/// the [`presence`] debounce window; detach counts consecutive failures.
pub mod hotplug;
pub use hotplug::{Hotplug, Transition};

/// Infrared pulse codec — `PulseCodec`, `NecFrame`, `PulseBuf`, and the
/// sans-io `FrameAssembler`.
///
/// Gated behind the `ir` feature, which adds no dependency. The pulse list
/// (`&[u32]` microseconds, mark first) and the edge feed are the test seam, so
/// the `PulseSink` / `PulseSource` traits (with `MockPulseSink` / `MockPulseSource`)
/// abstract the hardware bridge. Only the headline types are re-exported at the
/// crate root; the rest stays under `tamer::ir::`.
#[cfg(feature = "ir")]
pub mod ir;

#[cfg(feature = "ir")]
pub use ir::{
    FrameAssembler, MockPulseSink, MockPulseSource, NecFrame, PulseBuf, PulseCodec, PulseSink,
    PulseSource,
};

/// Curated re-exports of the most-used types, for `use tamer::prelude::*;`.
///
/// Covers the pure types unconditionally and the `hal` adapters when the
/// `hal` feature is enabled.
pub mod prelude {
    pub use crate::analog::{
        AnalogCalibration, AnalogInput, AnalogRange, AnalogRead, AnalogSample, AnalogValue,
        MockAnalogRead,
    };
    pub use crate::burst::{BurstDetector, BurstEvent};
    pub use crate::button::{ButtonConfig, ButtonDecoder, ButtonEvent};
    pub use crate::debounce::{Debouncer, Edge, EdgeDetector};
    pub use crate::edge::EdgeLatch;
    pub use crate::hall::{HallCalibrationError, HallSensor, Pole};
    pub use crate::hotplug::{Hotplug, Transition};
    pub use crate::hysteresis::SchmittTrigger;
    pub use crate::latch::OnceLatch;
    pub use crate::led::Blinker;
    pub use crate::line::LineBuffer;
    pub use crate::morse::{MorseKeyer, MorseMode};
    pub use crate::mpu6050::{AccelCalibration, RawReading};
    pub use crate::presence::{
        DigitalPresence, Polarity, Presence, PresenceSession, SessionEvent, SessionPhase,
        SessionState, TriggerMode,
    };
    pub use crate::range_map::RangeMap;
    #[cfg(not(target_arch = "avr"))]
    pub use crate::rotary::SeqMailbox;
    pub use crate::rotary::{
        DetentStepsError, EncoderDirection, NoopRotaryEncoder, QuadratureDecoder, RotaryEncoder,
    };
    pub use crate::smoothing::{EmaFilter, SignedSlidingAverage, SlidingAverage};
    pub use crate::staged::{Stage, StagedMode, StagedTimer};
    pub use crate::tone::{Note, SequenceMode, ToneSequencer};
    pub use crate::touch::{SwipeDirection, TouchEvent, TouchPoint, TouchTracker};

    #[cfg(all(feature = "bh1750", feature = "hal"))]
    pub use crate::bh1750::Bh1750;
    #[cfg(all(feature = "bme680", feature = "hal"))]
    pub use crate::bme680::Bme680;
    #[cfg(feature = "bme680")]
    pub use crate::bme680::{IirFilter, Oversampling};
    #[cfg(feature = "hal")]
    pub use crate::button::ButtonInput;
    #[cfg(any(feature = "ds3231", feature = "rx8130"))]
    pub use crate::calendar::{DailyAlarm, DateTime, Weekday};
    #[cfg(feature = "hal")]
    pub use crate::debounce::DebouncedInput;
    #[cfg(all(feature = "ds3231", feature = "hal"))]
    pub use crate::ds3231::Ds3231;
    #[cfg(all(feature = "hx711", feature = "hal"))]
    pub use crate::hx711::Hx711;
    #[cfg(feature = "hx711")]
    pub use crate::hx711::LoadCellScale;
    #[cfg(feature = "ir")]
    pub use crate::ir::{
        FrameAssembler, MockPulseSink, MockPulseSource, NecFrame, PulseBuf, PulseCodec, PulseSink,
        PulseSource,
    };
    #[cfg(feature = "hal")]
    pub use crate::led::Led;
    #[cfg(feature = "hal")]
    pub use crate::mock::{MockI2c, MockInputPin, MockOutputPin, NoopDelay};
    #[cfg(feature = "hal")]
    pub use crate::mpu6050::Mpu6050;
    #[cfg(feature = "tilt")]
    pub use crate::mpu6050::TiltEstimator;
    #[cfg(feature = "hal")]
    pub use crate::presence::DigitalPresenceInput;
    #[cfg(feature = "hal")]
    pub use crate::rotary::QuadratureInput;
    #[cfg(feature = "sht3x")]
    pub use crate::sht3x::Repeatability;
    #[cfg(all(feature = "sht3x", feature = "hal"))]
    pub use crate::sht3x::Sht3x;
}
