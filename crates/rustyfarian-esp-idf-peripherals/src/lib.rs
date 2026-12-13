//! ESP-IDF (std) hardware tier of the rustyfarian peripherals stack.
//!
//! This crate provides the `std` / ESP-IDF input drivers that bind the pure
//! input logic in [`tamer`] to real ESP32 GPIO via `esp-idf-hal`'s `PinDriver`
//! and interrupt subscriptions — debounced inputs, rotary encoders, and button
//! events for firmware running on the ESP-IDF runtime.
//!
//! Everything public in [`tamer`] is re-exported here, so firmware needs a
//! single import once drivers exist. This crate's own [`rotary`] module
//! shadows the glob-reexported `tamer::rotary` module path (Rust resolves an
//! explicit local item over a glob import unambiguously), so
//! `tamer::rotary::QuadratureDecoder` and `tamer::rotary::EncoderDirection`
//! stay reachable through this crate's flattened top-level re-export
//! (`rustyfarian_esp_idf_peripherals::QuadratureDecoder`,
//! `rustyfarian_esp_idf_peripherals::EncoderDirection`) rather than through
//! `rustyfarian_esp_idf_peripherals::rotary::`.
//! The [`analog`] module shadows `tamer::analog` the same way and re-exports
//! its items; [`analog::AdcReader`] is the one-line raw-count ADC1 reader.
//!
//! # Interrupt-driven GPIO on this tier
//!
//! Two distinct patterns show up for interrupt-driven input on `esp-idf-hal`,
//! and this crate picks between them per driver rather than standardizing on
//! one:
//!
//! - **Polled one-shot HAL subscriptions** (`PinDriver::subscribe` +
//!   `enable_interrupt`): the HAL's built-in async-notification pattern. The
//!   interrupt auto-disables after the first fire and must be explicitly
//!   re-armed, which suits a low-frequency, one-edge-at-a-time signal (e.g.
//!   waking a task on a button press) but cannot keep up with a dense,
//!   continuous edge stream.
//! - **Persistent raw-FFI interrupts** (`gpio_isr_handler_add` via
//!   `esp_idf_svc::sys`, bypassing the HAL's subscription API): registers a
//!   handler that stays armed after every edge. Required for edge-dense
//!   inputs such as quadrature rotary encoders, where a slow main-loop tick
//!   (e.g. a long display DMA transfer) could otherwise miss edges between
//!   polls. See [`rotary::Encoder`] for the reference implementation and its
//!   module docs for the full rationale, including the load-bearing
//!   ISR-teardown ordering in its `Drop` impl.
//!
//! Default to the polled `tick`/sample style (feeding a pure `tamer` state
//! machine from a fixed-cadence loop) unless a downstream project has an
//! established, hardware-verified need for zero event loss under load — that
//! is a deliberately high bar for taking on raw-FFI interrupt plumbing.
//!
//! With the `hx711` feature, [`hx711`] adds [`hx711::MaskedSection`], the
//! `IsrCriticalSection` interrupt mask for the `tamer::hx711` load-cell driver.
//!
//! With the `led` feature, [`led`] adds [`led::output_led`], which builds a
//! [`led::Led`] on a `PinDriver` output already at its off level.
//!
//! With the `button` feature, [`button`] adds [`button::input_button`] and
//! [`button::input_button_with`], which build a
//! [`button::InputButton`] with the pull set and the decoder seeded from the
//! pin.
//!
//! With a `board-*` feature, the [`board`] module names the board's I2C pins
//! and bus power (ADR-014).
//!
//! # Status
//!
//! The first driver has landed: [`rotary::Encoder`], an interrupt-driven
//! quadrature rotary encoder with a debounced push button (built on the
//! A/B-only [`rotary::QuadratureEncoder`]), which implements
//! [`tamer::rotary::RotaryEncoder`] for tier-agnostic app code. Further drivers
//! are added **downstream-driven**: when a consumer needs an input on
//! ESP-IDF, implement a thin wrapper that delegates all decoding to `tamer`.
//!
//! See `rustyfarian-esp-idf-power` for the established ESP-IDF wrapper pattern
//! (trait-first, hardware lifecycle only, logic delegated to the pure crate).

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
#[cfg(feature = "led")]
pub mod led;
pub mod rotary;

// Compile-time guard: fails to build if the concrete type stops implementing
// the shared trait. Zero cost; generates no code.
const _: () = {
    const fn assert_impl<E: tamer::rotary::RotaryEncoder>() {}
    assert_impl::<rotary::Encoder<'static>>();
};

// Conformance guard: pins the signatures of this tier's
// `rotary::QuadratureEncoder` (the esp-hal tier pins the same set), and the glob
// re-export of `tamer::rotary` still yields the tamer `QuadratureDecoder`.
// Zero cost; never called.
const _: fn() = || {
    type Quad = rotary::QuadratureEncoder<'static>;
    type A = esp_idf_hal::gpio::Gpio0<'static>;
    type B = esp_idf_hal::gpio::Gpio1<'static>;
    let _: fn(A, B) -> Result<Quad, rotary::EncoderError> = Quad::new;
    let _: fn(&Quad) -> i32 = Quad::position;
    let _: fn(&mut Quad, i32) = Quad::set_position;
    let _: fn(&mut Quad) = Quad::reset;
    let _: fn(&Quad) -> u32 = Quad::isr_count;
    let _: fn(&Quad) -> u32 = Quad::edge_count;
    let _: fn(&Quad) -> u32 = Quad::skipped_count;
    let _: fn(&Quad) -> bool = Quad::pin_a_is_high;
    let _: fn(&Quad) -> bool = Quad::pin_b_is_high;
    let _: core::marker::PhantomData<tamer::rotary::QuadratureDecoder> =
        core::marker::PhantomData::<rotary::QuadratureDecoder>;
};

// Conformance guard: pins what the `RotaryEncoder` trait does not enforce.
// The inherent diagnostics counters keep identical signatures on both tiers,
// and no local item shadows the glob-re-exported tamer `RotaryEncoder` /
// `NoopRotaryEncoder`. Zero cost; never called.
const _: fn() = || {
    type Tier = rotary::Encoder<'static>;
    let _: fn(&Tier) -> u32 = Tier::edge_count;
    let _: fn(&Tier) -> u32 = Tier::skipped_count;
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
    // Classic ESP32 GPIO4 is on ADC2; GPIO32 is its first ADC1 pin.
    #[cfg(esp32)]
    type Pin = esp_idf_hal::gpio::Gpio32<'static>;
    #[cfg(not(esp32))]
    type Pin = esp_idf_hal::gpio::Gpio4<'static>;
    assert_impl::<analog::AdcReader<'static, <Pin as esp_idf_hal::gpio::ADCPin>::AdcChannel>>();
    let _: core::marker::PhantomData<tamer::analog::MockAnalogRead> =
        core::marker::PhantomData::<analog::MockAnalogRead>;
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

// Conformance guard: the local `led` module shadows the glob re-export, so a
// `PinDriver` output must be a valid `Led` pin and the re-exports must be the
// tamer items.
#[cfg(feature = "led")]
const _: fn() = || {
    // `Led`'s `OutputPin` bound is checked by naming one of its methods.
    let _ = tamer::led::Led::<esp_idf_hal::gpio::PinDriver<'static, esp_idf_hal::gpio::Output>>::on;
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
    let _: core::marker::PhantomData<
        tamer::button::ButtonInput<esp_idf_hal::gpio::PinDriver<'static, esp_idf_hal::gpio::Input>>,
    > = core::marker::PhantomData::<button::InputButton<'static>>;
    let _: core::marker::PhantomData<tamer::button::ButtonEvent> =
        core::marker::PhantomData::<button::ButtonEvent>;
    let _: core::marker::PhantomData<tamer::button::ButtonConfig> =
        core::marker::PhantomData::<button::ButtonConfig>;
    let _: fn(
        esp_idf_hal::gpio::Gpio0<'static>,
    ) -> Result<button::InputButton<'static>, esp_idf_hal::sys::EspError> =
        |pin| button::input_button(pin, button::Pull::Up, button::Polarity::ActiveLow);
    let _: fn(
        esp_idf_hal::gpio::Gpio0<'static>,
    ) -> Result<button::InputButton<'static>, esp_idf_hal::sys::EspError> = |pin| {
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
