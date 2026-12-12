//! Polarity: how a raw GPIO level maps to a logical active state.
//!
//! One [`Polarity`] serves both directions.
//! For inputs, [`map`](Polarity::map) turns a raw reading into a
//! [`Presence`]; for outputs, [`level`](Polarity::level) turns the wanted
//! logical state into the raw level to drive.
//!
//! ```
//! use tamer::polarity::Polarity;
//! use tamer::presence::Presence;
//!
//! assert_eq!(Polarity::ActiveLow.map(false), Presence::Present);
//! assert!(!Polarity::ActiveLow.level(true));
//! ```

use crate::presence::Presence;

/// How a raw boolean GPIO signal maps to a logical active state.
///
/// Different sensors and loads use opposite logic levels for the same
/// physical state.
/// `Polarity` bridges that gap for an input (mapping raw readings to semantic
/// [`Presence`] values) or an output (mapping a wanted state to the raw level
/// to drive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Polarity {
    /// `true` (high) means active.
    ActiveHigh,
    /// `false` (low) means active.
    ActiveLow,
}

impl Polarity {
    /// Maps a raw boolean reading to a [`Presence`] state.
    #[must_use]
    pub const fn map(self, raw: bool) -> Presence {
        if self.is_active(raw) {
            Presence::Present
        } else {
            Presence::Absent
        }
    }

    /// Returns the raw pin level that means `active` (output direction).
    ///
    /// [`ActiveHigh`](Polarity::ActiveHigh) returns `active`;
    /// [`ActiveLow`](Polarity::ActiveLow) returns `!active`.
    /// This is the same involution as [`is_active`](Polarity::is_active),
    /// read in the other direction.
    ///
    /// ```
    /// use tamer::polarity::Polarity;
    ///
    /// assert!(Polarity::ActiveHigh.level(true));
    /// assert!(!Polarity::ActiveLow.level(true));
    /// assert!(Polarity::ActiveLow.level(false));
    /// ```
    #[must_use]
    pub const fn level(self, active: bool) -> bool {
        match self {
            Polarity::ActiveHigh => active,
            Polarity::ActiveLow => !active,
        }
    }

    /// Returns whether the raw level `raw` means active (input direction).
    ///
    /// [`ActiveHigh`](Polarity::ActiveHigh) returns `raw`;
    /// [`ActiveLow`](Polarity::ActiveLow) returns `!raw`.
    ///
    /// ```
    /// use tamer::polarity::Polarity;
    ///
    /// assert!(Polarity::ActiveLow.is_active(false));
    /// assert!(!Polarity::ActiveHigh.is_active(false));
    /// ```
    #[must_use]
    pub const fn is_active(self, raw: bool) -> bool {
        match self {
            Polarity::ActiveHigh => raw,
            Polarity::ActiveLow => !raw,
        }
    }

    /// Returns `true` for [`ActiveLow`](Polarity::ActiveLow).
    ///
    /// Tiers use this to pick a pull direction or an idle level.
    ///
    /// ```
    /// use tamer::polarity::Polarity;
    ///
    /// assert!(Polarity::ActiveLow.is_active_low());
    /// assert!(!Polarity::ActiveHigh.is_active_low());
    /// ```
    #[must_use]
    pub const fn is_active_low(self) -> bool {
        match self {
            Polarity::ActiveHigh => false,
            Polarity::ActiveLow => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_active_high() {
        assert_eq!(Polarity::ActiveHigh.map(true), Presence::Present);
        assert_eq!(Polarity::ActiveHigh.map(false), Presence::Absent);
    }

    #[test]
    fn map_active_low() {
        assert_eq!(Polarity::ActiveLow.map(false), Presence::Present);
        assert_eq!(Polarity::ActiveLow.map(true), Presence::Absent);
    }

    #[test]
    fn level_active_high() {
        assert!(Polarity::ActiveHigh.level(true));
        assert!(!Polarity::ActiveHigh.level(false));
    }

    #[test]
    fn level_active_low() {
        assert!(!Polarity::ActiveLow.level(true));
        assert!(Polarity::ActiveLow.level(false));
    }

    #[test]
    fn level_is_its_own_inverse() {
        for p in [Polarity::ActiveHigh, Polarity::ActiveLow] {
            for x in [false, true] {
                assert_eq!(p.level(p.level(x)), x);
            }
        }
    }

    #[test]
    fn is_active_agrees_with_map() {
        for p in [Polarity::ActiveHigh, Polarity::ActiveLow] {
            for raw in [false, true] {
                assert_eq!(p.is_active(raw), p.map(raw) == Presence::Present);
            }
        }
    }

    #[test]
    fn is_active_low_both_variants() {
        assert!(Polarity::ActiveLow.is_active_low());
        assert!(!Polarity::ActiveHigh.is_active_low());
    }

    #[test]
    fn is_const() {
        const LEVEL: bool = Polarity::ActiveLow.level(true);
        const ACTIVE: bool = Polarity::ActiveLow.is_active(false);
        const MAPPED: Presence = Polarity::ActiveHigh.map(true);
        assert!(!LEVEL);
        assert!(ACTIVE);
        assert_eq!(MAPPED, Presence::Present);
    }

    #[test]
    fn reexport_paths_are_same_type() {
        let a: crate::polarity::Polarity = crate::presence::Polarity::ActiveLow;
        let b: crate::polarity::Polarity = crate::Polarity::ActiveLow;
        let c: crate::polarity::Polarity = crate::led::Polarity::ActiveLow;
        let d: crate::polarity::Polarity = crate::prelude::Polarity::ActiveLow;
        assert!(a == b && b == c && c == d);
    }

    #[test]
    fn derives_hold() {
        let a = Polarity::ActiveHigh;
        let b = a;
        assert_eq!(a, b);
        assert_ne!(a, Polarity::ActiveLow);
        assert_eq!(format!("{a:?}"), "ActiveHigh");
    }
}
