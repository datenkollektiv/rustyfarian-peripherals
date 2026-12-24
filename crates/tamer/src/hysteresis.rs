//! Threshold with a hysteresis band — [`SchmittTrigger`].
//!
//! A [`SchmittTrigger`] turns a stream of `u16` values (ADC counts, a
//! deviation, a distance) into a steady high or low decision.
//! It goes high when a value reaches `rise_at` and low when a value drops
//! below `fall_below`.
//! A value in between keeps the current state, so a reading that hovers near a
//! single threshold does not chatter.
//!
//! The hold band is half-open: `fall_below..rise_at`.
//! `fall_below` itself holds the state, while `rise_at` already goes high.
//! With both thresholds equal the band is empty and the trigger is a plain
//! comparator, `value >= threshold`.
//!
//! The trigger is a pure state machine: it reads no hardware and never
//! allocates.
//! Pair it with [`crate::smoothing::SlidingAverage`] to damp noise before the
//! decision.
//!
//! # Example
//!
//! An LDR dark detector.
//! Dark is "not high": the trigger goes low below 300 and high again at 381.
//!
//! ```
//! use tamer::hysteresis::SchmittTrigger;
//!
//! let mut ldr = SchmittTrigger::new(300, 381, true);
//! let mut dark = |reading| !ldr.update(reading);
//!
//! assert!(!dark(340)); // inside the band: still bright
//! assert!(dark(299)); // below 300: dark
//! assert!(dark(380)); // inside the band: still dark
//! assert!(!dark(381)); // at 381: bright again
//! ```
//!
//! A Hall switch with hysteresis.
//! Feed the deviation of a [`crate::hall::HallSensor`] and use its threshold
//! as the rising edge.
//!
//! ```
//! use tamer::hall::HallSensor;
//! use tamer::hysteresis::SchmittTrigger;
//!
//! let sensor = HallSensor::new(300, 2048);
//! let mut present = SchmittTrigger::new(250, sensor.threshold(), false);
//!
//! assert!(!present.update(sensor.deviation(2100))); // deviation 52
//! assert!(present.update(sensor.deviation(2348))); // deviation 300: present
//! assert!(present.update(sensor.deviation(2308))); // deviation 260: still present
//! assert!(!present.update(sensor.deviation(2297))); // deviation 249: absent
//! ```

/// A threshold with a hysteresis band over `u16` values.
///
/// A value at or above `rise_at` makes the trigger high.
/// A value below `fall_below` makes it low.
/// A value in `fall_below..rise_at` keeps the current state.
///
/// The thresholds are ordered on construction, so `fall_below <= rise_at`
/// always holds.
///
/// # Example
///
/// ```
/// use tamer::hysteresis::SchmittTrigger;
///
/// let mut trigger = SchmittTrigger::new(10, 20, false);
/// assert!(!trigger.update(15)); // inside the band: stays low
/// assert!(trigger.update(20)); // reaches rise_at: high
/// assert!(trigger.update(10)); // inside the band: stays high
/// assert!(!trigger.update(9)); // below fall_below: low
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchmittTrigger {
    fall_below: u16,
    rise_at: u16,
    high: bool,
}

impl SchmittTrigger {
    /// Creates a trigger with the given thresholds and starting state.
    ///
    /// A value below `fall_below` goes low and a value at or above `rise_at`
    /// goes high.
    /// If `fall_below` is greater than `rise_at`, the two are swapped, so the
    /// stored band is always ordered.
    /// Equal thresholds give a plain comparator, `value >= threshold`.
    /// A `rise_at` of 0 is high after any update.
    #[must_use]
    pub const fn new(fall_below: u16, rise_at: u16, initial_high: bool) -> Self {
        let (fall_below, rise_at) = if fall_below > rise_at {
            (rise_at, fall_below)
        } else {
            (fall_below, rise_at)
        };
        Self {
            fall_below,
            rise_at,
            high: initial_high,
        }
    }

    /// Feeds one value and returns whether the trigger is high afterwards.
    pub fn update(&mut self, value: u16) -> bool {
        if value >= self.rise_at {
            self.high = true;
        } else if value < self.fall_below {
            self.high = false;
        }
        self.high
    }

    /// Returns whether the trigger is currently high.
    #[must_use]
    pub const fn is_high(&self) -> bool {
        self.high
    }

    /// Returns the threshold below which a value goes low.
    #[must_use]
    pub const fn fall_below(&self) -> u16 {
        self.fall_below
    }

    /// Returns the threshold at or above which a value goes high.
    #[must_use]
    pub const fn rise_at(&self) -> u16 {
        self.rise_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hall::HallSensor;
    use crate::presence::Presence;

    /// The LDR band: low below 300, high from 381; dark means `!is_high()`.
    fn detector() -> SchmittTrigger {
        SchmittTrigger::new(300, 381, true)
    }

    #[test]
    fn starts_bright() {
        assert!(detector().is_high());
    }

    #[test]
    fn boundaries_299_300_380_381() {
        let mut d = detector();
        assert!(d.update(300), "300 is not below 300");
        assert!(!d.update(299), "299 goes dark");
        assert!(!d.update(380), "380 is below 381");
        assert!(!d.is_high());
        assert!(d.update(381), "381 goes bright");
        assert!(d.is_high());
    }

    #[test]
    fn no_chatter_inside_the_band() {
        let mut d = detector();
        d.update(100);
        for value in 300..=380 {
            assert!(!d.update(value), "dark must hold at {value}");
        }
        d.update(500);
        for value in 300..=380 {
            assert!(d.update(value), "bright must hold at {value}");
        }
    }

    #[test]
    fn first_reading_in_band_stays_bright() {
        for value in [300, 340, 380] {
            let mut d = detector();
            assert!(d.update(value));
        }
    }

    #[test]
    fn works_at_the_top_of_the_range() {
        let mut t = SchmittTrigger::new(u16::MAX - 10, u16::MAX, true);
        assert!(t.update(u16::MAX));
        assert!(!t.update(u16::MAX - 11));
        assert!(!t.update(u16::MAX - 1), "inside the band holds low");
        assert!(t.update(u16::MAX));
    }

    #[test]
    fn starts_low_and_first_reading_in_band_stays_low() {
        let t = SchmittTrigger::new(300, 381, false);
        assert!(!t.is_high());
        for value in [300, 340, 380] {
            let mut t = SchmittTrigger::new(300, 381, false);
            assert!(!t.update(value));
        }
    }

    #[test]
    fn hall_mapping_agrees_with_evaluate_on_the_rising_edge() {
        for threshold in [300, 0] {
            let sensor = HallSensor::new(threshold, 2048);
            for raw in 1700..=2400 {
                let mut t = SchmittTrigger::new(threshold, sensor.threshold(), false);
                assert_eq!(
                    t.update(sensor.deviation(raw)),
                    sensor.evaluate(raw) == Presence::Present,
                    "raw {raw}, threshold {threshold}"
                );
            }
        }
    }

    #[test]
    fn equal_thresholds_behave_as_value_at_least_t() {
        let mut t = SchmittTrigger::new(100, 100, false);
        assert!(!t.update(99));
        assert!(t.update(100));
        assert!(t.update(101));
        assert!(!t.update(99));
    }

    #[test]
    fn reversed_band_is_swapped() {
        let reversed = SchmittTrigger::new(381, 300, true);
        assert_eq!(reversed.fall_below(), 300);
        assert_eq!(reversed.rise_at(), 381);
        assert_eq!(reversed, detector());

        let mut t = reversed;
        assert!(!t.update(299));
        assert!(!t.update(380));
        assert!(t.update(381));
    }

    #[test]
    fn getters_return_the_thresholds() {
        let t = detector();
        assert_eq!(t.fall_below(), 300);
        assert_eq!(t.rise_at(), 381);
    }

    #[test]
    fn rise_at_zero_is_high_after_any_update() {
        for initial in [false, true] {
            for value in [0, 1, u16::MAX] {
                let mut t = SchmittTrigger::new(0, 0, initial);
                assert!(t.update(value));
            }
        }
    }
}
