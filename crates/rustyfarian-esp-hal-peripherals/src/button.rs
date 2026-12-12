//! GPIO button support for the esp-hal tier.
//!
//! The pure items live in [`tamer::button`]; this module re-exports them and
//! adds [`input_button`] and [`input_button_with`], which configure the pull and seed the decoder from
//! the pin's first read, and the [`InputButton`] alias it returns (ADR-017).
//! It also re-exports esp-hal's [`Pull`] and the shared [`Polarity`], so one
//! import line reads the same in both tiers.

/// esp-hal's pull configuration.
///
/// esp-hal spells the no-pull variant `None` where esp-idf-hal spells it `Floating`; `Up` and `Down` are spelled the same, so shared code should use only those.
pub use esp_hal::gpio::Pull;
use esp_hal::gpio::{Input, InputConfig, InputPin};
pub use tamer::button::*;
pub use tamer::polarity::Polarity;

/// A [`ButtonInput`] on an esp-hal [`Input`]: what [`input_button`] returns.
pub type InputButton<'d> = ButtonInput<Input<'d>>;

/// Builds an [`InputButton`] on `pin` with the given `pull` and the default timing.
///
/// Calls [`input_button_with`] with [`ButtonConfig::default()`]: 15 ms debounce,
/// 1000 ms long press and 300 ms double-click window.
/// That timing assumes a millisecond clock, so tick the button once per
/// millisecond or pass a scaled [`ButtonConfig`] to [`input_button_with`].
#[must_use]
pub fn input_button<'d>(
    pin: impl InputPin + 'd,
    pull: Pull,
    polarity: Polarity,
) -> InputButton<'d> {
    input_button_with(pin, pull, polarity, ButtonConfig::default())
}

/// Builds an [`InputButton`] on `pin` with the given `pull` and `config`.
///
/// `polarity` says which level means pressed: [`Polarity::ActiveLow`] for a
/// button that pulls the pin to ground.
/// The decoder starts in the state the pin reads at construction, so a button
/// held at boot does not emit a spurious press.
/// The `config` fields are in the caller's tick unit; [`ButtonConfig::default()`]
/// (15 / 1000 / 300 ms) assumes a millisecond clock.
///
/// esp-hal applies the pull inside `Input::new` and the first read follows
/// immediately, with no settle delay.
/// The pull resistor charges the line through its own RC, so a line with large
/// capacitance (long cable, filter capacitor) may read its previous level on
/// that first read; the decoder then reports the true state as an event after
/// the debounce time.
/// Infallible: esp-hal pin reads cannot fail.
#[must_use]
pub fn input_button_with<'d>(
    pin: impl InputPin + 'd,
    pull: Pull,
    polarity: Polarity,
    config: ButtonConfig,
) -> InputButton<'d> {
    let input = Input::new(pin, InputConfig::default().with_pull(pull));
    let active_low = polarity.is_active_low();
    // `try_from_pin` reads the level once; the read cannot fail.
    let Ok(button) = ButtonInput::try_from_pin(
        input,
        active_low,
        config.debounce,
        config.long_press,
        config.double_click,
    );
    button
}
