#![no_std]
//! Bare-metal (esp-hal) hardware tier of the rustyfarian peripherals stack.
//!
//! This crate provides the `no_std`, bare-metal esp-hal drivers that bind the
//! pure input logic in [`tamer`] to real ESP32 GPIO — debounced inputs, rotary
//! encoders, and button events on top of `esp-hal`'s pin and interrupt APIs.
//!
//! Everything public in [`tamer`] is re-exported here, so firmware needs a
//! single import.
//! This crate's own [`rotary`] and [`analog`] modules shadow the
//! glob-reexported `tamer::rotary` / `tamer::analog` module paths (an explicit
//! local item wins over a glob import); each local module re-exports the
//! matching `tamer` items, and the flattened top-level re-export stays intact.
//! [`analog::AdcReader`] is the one-line raw-count ADC1 reader.
//! With the `ir` feature, [`ir`] adds RMT-based [`ir::IrTransmitter`] and
//! [`ir::IrReceiver`] bridges over `tamer::ir`.
//!
//! With the `hx711` feature, [`hx711`] adds [`hx711::MaskedSection`], the
//! `critical_section` interrupt mask for the `tamer::hx711` load-cell driver.
//!
//! With the `led` feature, [`led`] adds [`led::output_led`], which builds a
//! [`led::Led`] on an esp-hal `Output` already at its off level.
//!
//! With the `button` feature, [`button`] adds [`button::input_button`] and
//! [`button::input_button_with`], which build a
//! [`button::InputButton`] with the pull set and the decoder seeded from the
//! pin.
//!
//! With a `board-*` feature, the `board` module names the board's I2C pins
//! and bus power (ADR-014).
//!
//! # Status — first driver
//!
//! The first driver is the async rotary [`Encoder`](rotary::Encoder) in
//! [`rotary`], the esp-hal twin of the ESP-IDF tier's encoder. It is a thin
//! wrapper that delegates all decoding to `tamer`.
//! The sync [`InterruptEncoder`](rotary::InterruptEncoder) implements
//! [`tamer::rotary::RotaryEncoder`]; the async `Encoder` deliberately does not.
//! The chip feature
//! (`esp32c3` / `esp32c6` / `esp32` / `esp32s3`) and `build.rs` cfg seams are in
//! place. Further drivers are added **downstream-driven**: when a consumer
//! needs one, it is implemented as a thin wrapper that delegates all decoding
//! to `tamer`.
//!
//! See `rustyfarian-network`'s `rustyfarian-esp-hal-network` crate for the
//! established esp-hal feature-gating and async patterns to follow.

pub mod analog;
#[cfg(any(
    feature = "board-c3-supermini",
    feature = "board-c6-devkitc",
    feature = "board-esp32-wroom",
    feature = "board-feather-v2"
))]
pub mod board;
#[cfg(feature = "button")]
pub mod button;
#[cfg(feature = "hx711")]
pub mod hx711;
#[cfg(feature = "ir")]
pub mod ir;
#[cfg(feature = "led")]
pub mod led;
pub mod rotary;

// Compile-time guard: fails to build if the concrete type stops implementing
// the shared trait. Zero cost; generates no code.
const _: () = {
    const fn assert_impl<E: tamer::rotary::RotaryEncoder>() {}
    assert_impl::<rotary::InterruptEncoder<'static>>();
};

// Conformance guard: pins what the `RotaryEncoder` trait does not enforce.
// The inherent diagnostics counters keep identical signatures on both tiers,
// and no local item shadows the glob-re-exported tamer `RotaryEncoder` /
// `NoopRotaryEncoder`. Zero cost; never called.
const _: fn() = || {
    type Tier = rotary::InterruptEncoder<'static>;
    let _: fn(&Tier) -> u32 = Tier::edge_count;
    let _: fn(&Tier) -> u32 = Tier::skipped_count;
    // `QuadratureEncoder` is the A/B-only core; pin its constructor and methods.
    type Quad = rotary::QuadratureEncoder<'static>;
    let _: fn(
        esp_hal::peripherals::GPIO0<'static>,
        esp_hal::peripherals::GPIO1<'static>,
    ) -> Result<Quad, rotary::EncoderError> = Quad::new;
    let _: fn(&Quad) -> i32 = Quad::position;
    let _: fn(&mut Quad, i32) = Quad::set_position;
    let _: fn(&mut Quad) = Quad::reset;
    let _: fn(&Quad) -> u32 = Quad::isr_count;
    let _: fn(&Quad) -> u32 = Quad::edge_count;
    let _: fn(&Quad) -> u32 = Quad::skipped_count;
    let _: fn(&Quad) -> bool = Quad::pin_a_is_high;
    let _: fn(&Quad) -> bool = Quad::pin_b_is_high;
    let _: core::marker::PhantomData<tamer::rotary::NoopRotaryEncoder> =
        core::marker::PhantomData::<crate::NoopRotaryEncoder>;
    fn same_trait<T: crate::RotaryEncoder>() {}
    same_trait::<tamer::rotary::NoopRotaryEncoder>();
};

// Conformance guard: `analog::AdcReader` (concrete ADC1 pin) implements the
// shared `AnalogRead` trait, and `analog::MockAnalogRead` is the tamer item
// despite the local `analog` module shadowing the glob re-export.
const _: fn() = || {
    fn assert_impl<R: tamer::analog::AnalogRead>() {}
    #[cfg(esp32)]
    assert_impl::<analog::AdcReader<'static, esp_hal::peripherals::GPIO32<'static>>>();
    #[cfg(not(esp32))]
    assert_impl::<analog::AdcReader<'static, esp_hal::peripherals::GPIO4<'static>>>();
    let _: core::marker::PhantomData<tamer::analog::MockAnalogRead> =
        core::marker::PhantomData::<analog::MockAnalogRead>;
};

// Conformance guard: the local `ir` module shadows the glob re-export, so its
// `PulseCodec` must still be the tamer item.
#[cfg(feature = "ir")]
const _: fn() = || {
    let _: core::marker::PhantomData<tamer::ir::PulseCodec> =
        core::marker::PhantomData::<ir::PulseCodec>;
    // The tier types implement the shared traits, and the mocks are tamer's.
    fn assert_sink<S: tamer::ir::PulseSink>() {}
    fn assert_source<S: tamer::ir::PulseSource>() {}
    assert_sink::<ir::IrTransmitter<'static>>();
    assert_source::<ir::IrReceiver<'static>>();
    let _: core::marker::PhantomData<tamer::ir::MockPulseSink<8>> =
        core::marker::PhantomData::<ir::MockPulseSink<8>>;
    let _: core::marker::PhantomData<tamer::ir::MockPulseSource<'static>> =
        core::marker::PhantomData::<ir::MockPulseSource<'static>>;
};

// Conformance guard: the local `hx711` module shadows the glob re-export, so
// `MaskedSection` must implement the tamer `InterruptMask` and the no-op mask
// must still be the tamer item.
#[cfg(feature = "hx711")]
const _: fn() = || {
    fn assert_mask<M: tamer::hx711::InterruptMask>() {}
    assert_mask::<hx711::MaskedSection>();
    let _: core::marker::PhantomData<tamer::hx711::NoopInterruptMask> =
        core::marker::PhantomData::<hx711::NoopInterruptMask>;
};

// Conformance guard: no tier module is named `rx8130`, `ds3231` or `calendar`,
// so the glob re-export must reach the tamer RTC items. A later tier module with
// one of those names would shadow the glob unseen; this guard fails the build
// instead.
#[cfg(feature = "rx8130")]
const _: fn() = || {
    let _: core::marker::PhantomData<tamer::rx8130::Rx8130<()>> =
        core::marker::PhantomData::<crate::rx8130::Rx8130<()>>;
    let _: core::marker::PhantomData<tamer::rx8130::Backup> =
        core::marker::PhantomData::<crate::rx8130::Backup>;
    let _: core::marker::PhantomData<tamer::calendar::DateTime> =
        core::marker::PhantomData::<crate::calendar::DateTime>;
};

// Conformance guard: the same glob-reach check for the DS3231 driver.
#[cfg(feature = "ds3231")]
const _: fn() = || {
    let _: core::marker::PhantomData<tamer::ds3231::Ds3231<()>> =
        core::marker::PhantomData::<crate::ds3231::Ds3231<()>>;
    let _: core::marker::PhantomData<tamer::calendar::DateTime> =
        core::marker::PhantomData::<crate::calendar::DateTime>;
};

// Conformance guard: the local `led` module shadows the glob re-export, so an
// esp-hal `Output` must be a valid `Led` pin and the re-exports must be the
// tamer items.
#[cfg(feature = "led")]
const _: fn() = || {
    fn assert_pin<P: embedded_hal::digital::OutputPin>() {}
    assert_pin::<esp_hal::gpio::Output<'static>>();
    let _: core::marker::PhantomData<tamer::led::Blinker> =
        core::marker::PhantomData::<led::Blinker>;
    let _: core::marker::PhantomData<tamer::polarity::Polarity> =
        core::marker::PhantomData::<led::Polarity>;
};

// Conformance guard: the local `button` module shadows the glob re-export, so
// the alias must be the tamer adapter over the tier's input pin and the
// re-exports must be the tamer items.
#[cfg(feature = "button")]
const _: fn() = || {
    let _: core::marker::PhantomData<tamer::button::ButtonInput<esp_hal::gpio::Input<'static>>> =
        core::marker::PhantomData::<button::InputButton<'static>>;
    let _: core::marker::PhantomData<tamer::button::ButtonEvent> =
        core::marker::PhantomData::<button::ButtonEvent>;
    let _: core::marker::PhantomData<tamer::button::ButtonConfig> =
        core::marker::PhantomData::<button::ButtonConfig>;
    let _: fn(esp_hal::peripherals::GPIO0<'static>) -> button::InputButton<'static> =
        |pin| button::input_button(pin, button::Pull::Up, button::Polarity::ActiveLow);
    let _: fn(esp_hal::peripherals::GPIO0<'static>) -> button::InputButton<'static> = |pin| {
        button::input_button_with(
            pin,
            button::Pull::Up,
            button::Polarity::ActiveLow,
            button::ButtonConfig::default(),
        )
    };
    let _: core::marker::PhantomData<tamer::polarity::Polarity> =
        core::marker::PhantomData::<button::Polarity>;
};

#[doc(inline)]
pub use tamer::*;
