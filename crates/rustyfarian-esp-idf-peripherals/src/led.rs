//! GPIO LED support for the ESP-IDF tier.
//!
//! The pure items live in [`tamer::led`]; this module re-exports them and adds
//! [`output_led`], which builds the pin already at its off level, and the
//! [`OutputLed`] alias it returns (ADR-017).
//! Drive the LED from a [`Blinker`] by applying its [`output`](Blinker::output)
//! through [`Led::set_state`].

use esp_idf_hal::gpio::{Output, OutputPin, PinDriver};
use esp_idf_hal::sys::{esp, gpio_set_level, EspError};
pub use tamer::led::{Blinker, KeyState, Led, Polarity};

/// A [`Led`] on a `PinDriver` output: what [`output_led`] returns.
pub type OutputLed<'d> = Led<PinDriver<'d, Output>>;

/// Builds an [`OutputLed`] on `pin`, already at its off level.
///
/// `PinDriver::output` enables the output without writing the output latch, so
/// the latch's old value (low after reset) would be driven until the first
/// write, lighting an active-low LED (C3 GPIO 8) briefly.
/// This writes the off level into the latch first, then switches the pin to
/// output.
///
/// # Errors
///
/// Returns the ESP-IDF error if the pin cannot be an output or a write fails.
pub fn output_led<'d>(
    pin: impl OutputPin + 'd,
    polarity: Polarity,
) -> Result<OutputLed<'d>, EspError> {
    let id = pin.pin();
    let off = u32::from(polarity.level(false));
    // SAFETY: writes the GPIO output latch only; `id` comes from a pin token this
    // function owns, and ESP-IDF rejects an invalid pin with an error.
    esp!(unsafe { gpio_set_level(i32::from(id), off) })?;
    let driver = PinDriver::output(pin)?;
    Led::new(driver, polarity).map_err(|e| e.cause())
}
