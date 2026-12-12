//! GPIO LED support for the esp-hal tier.
//!
//! The pure items live in [`tamer::led`]; this module re-exports them and adds
//! [`output_led`], which builds the pin already at its off level, and the
//! [`OutputLed`] alias it returns (ADR-017).
//! Drive the LED from a [`Blinker`] by applying its [`output`](Blinker::output)
//! through [`Led::set_state`].

use esp_hal::gpio::{Level, Output, OutputConfig, OutputPin};
pub use tamer::led::{Blinker, KeyState, Led, Polarity};

/// A [`Led`] on an esp-hal [`Output`]: what [`output_led`] returns.
pub type OutputLed<'d> = Led<Output<'d>>;

/// Builds an [`OutputLed`] on `pin`, already at its off level.
///
/// esp-hal latches the initial level before it enables the output driver
/// (`Output::new`), so an active-low LED on a strapping pin (C3 GPIO 8) never
/// flashes on.
/// Infallible: esp-hal pin writes cannot fail.
#[must_use]
pub fn output_led<'d>(pin: impl OutputPin + 'd, polarity: Polarity) -> OutputLed<'d> {
    let off = Level::from(polarity.level(false));
    let out = Output::new(pin, off, OutputConfig::default());
    // `Led::new` drives off again (idempotent) and cannot fail.
    let Ok(led) = Led::new(out, polarity);
    led
}
