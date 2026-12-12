//! GPIO LED and blinker.
//!
//! `Led` (feature `hal`) owns an `embedded-hal` `OutputPin` and a
//! [`Polarity`], so callers say "on" or "off" and never think about the wiring.
//! [`Blinker`] is a pure, pin-free repeating schedule on a caller-driven tick
//! clock that emits [`KeyState`], the same value a
//! [`MorseKeyer`](crate::morse::MorseKeyer) emits.
//! Because `Blinker` knows no LED type, one application line drives a `Led`
//! or any other [`KeyState`] sink.
//!
//! ```
//! # #[cfg(feature = "hal")] {
//! use tamer::led::{Blinker, Led, Polarity};
//! use tamer::mock::MockOutputPin;
//!
//! // Active-low LED: constructing it drives the pin high (off).
//! let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveLow).unwrap();
//! assert!(!led.is_on());
//!
//! let mut blinker = Blinker::new(500, 500);
//! blinker.start(0);
//! led.set_state(blinker.output()).unwrap();
//! assert!(led.is_on());
//!
//! if let Some(state) = blinker.update(500) {
//!     led.set_state(state).unwrap();
//! }
//! assert!(!led.is_on());
//! # }
//! ```

pub use crate::morse::KeyState;
pub use crate::polarity::Polarity;

#[cfg(feature = "hal")]
use embedded_hal::digital::OutputPin;

/// A GPIO LED behind an `embedded-hal` [`OutputPin`], with polarity.
///
/// `Led` owns the pin and tracks the logical state itself, so a plain
/// `OutputPin` suffices.
/// The tracked state changes only after a successful pin write.
/// It is a driver, not a pin: it does not implement `ErrorType` or
/// `OutputPin`.
///
/// ```
/// # #[cfg(feature = "hal")] {
/// use tamer::led::{Led, Polarity};
/// use tamer::mock::MockOutputPin;
///
/// let mut led = Led::new(MockOutputPin::new(true), Polarity::ActiveHigh).unwrap();
/// assert!(!led.is_on());
/// led.on().unwrap();
/// assert!(led.is_on());
/// # }
/// ```
#[cfg(feature = "hal")]
#[derive(Debug)]
pub struct Led<P: OutputPin> {
    pin: P,
    polarity: Polarity,
    on: bool,
}

#[cfg(feature = "hal")]
impl<P: OutputPin> Led<P> {
    /// Takes ownership of `pin` and drives it off (polarity-correct) before
    /// returning.
    ///
    /// # Errors
    ///
    /// Returns the pin's write error.
    /// The pin is dropped together with the error.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let led = Led::new(MockOutputPin::new(false), Polarity::ActiveLow).unwrap();
    /// assert!(led.release().is_set_high()); // active low: off is high
    /// ```
    pub fn new(pin: P, polarity: Polarity) -> Result<Self, P::Error> {
        let mut led = Self {
            pin,
            polarity,
            on: false,
        };
        led.set(false)?;
        Ok(led)
    }

    /// Turns the LED on.
    ///
    /// Idempotent, but it still writes the pin, so a caller can re-assert the
    /// level.
    /// The tracked state flips only after the write succeeds.
    ///
    /// # Errors
    ///
    /// Returns the pin's write error; the tracked state is unchanged.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveHigh).unwrap();
    /// led.on().unwrap();
    /// assert!(led.is_on());
    /// ```
    pub fn on(&mut self) -> Result<(), P::Error> {
        self.set(true)
    }

    /// Turns the LED off.
    ///
    /// Same contract as [`on`](Self::on).
    ///
    /// # Errors
    ///
    /// Returns the pin's write error; the tracked state is unchanged.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveHigh).unwrap();
    /// led.on().unwrap();
    /// led.off().unwrap();
    /// assert!(!led.is_on());
    /// ```
    pub fn off(&mut self) -> Result<(), P::Error> {
        self.set(false)
    }

    /// Flips the LED.
    ///
    /// # Errors
    ///
    /// Returns the pin's write error; the tracked state is unchanged.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveLow).unwrap();
    /// led.toggle().unwrap();
    /// assert!(led.is_on());
    /// led.toggle().unwrap();
    /// assert!(!led.is_on());
    /// ```
    pub fn toggle(&mut self) -> Result<(), P::Error> {
        self.set(!self.on)
    }

    /// Drives the LED to `on`, mapping through the [`Polarity`].
    ///
    /// # Errors
    ///
    /// Returns the pin's write error; the tracked state is unchanged.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveLow).unwrap();
    /// led.set(true).unwrap();
    /// assert!(led.is_on());
    /// assert!(!led.release().is_set_high());
    /// ```
    pub fn set(&mut self, on: bool) -> Result<(), P::Error> {
        if self.polarity.level(on) {
            self.pin.set_high()?;
        } else {
            self.pin.set_low()?;
        }
        self.on = on;
        Ok(())
    }

    /// Applies a [`KeyState`], the natural sink for
    /// [`Blinker::output`] and [`MorseKeyer::output`](crate::morse::MorseKeyer::output).
    ///
    /// # Errors
    ///
    /// Returns the pin's write error; the tracked state is unchanged.
    ///
    /// ```
    /// use tamer::led::{KeyState, Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveHigh).unwrap();
    /// led.set_state(KeyState::On).unwrap();
    /// assert!(led.is_on());
    /// led.set_state(KeyState::Off).unwrap();
    /// assert!(!led.is_on());
    /// ```
    pub fn set_state(&mut self, state: KeyState) -> Result<(), P::Error> {
        self.set(state.is_on())
    }

    /// Returns whether the LED is logically on.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let led = Led::new(MockOutputPin::new(false), Polarity::ActiveHigh).unwrap();
    /// assert!(!led.is_on());
    /// ```
    #[must_use]
    pub const fn is_on(&self) -> bool {
        self.on
    }

    /// Returns the configured [`Polarity`].
    #[must_use]
    pub const fn polarity(&self) -> Polarity {
        self.polarity
    }

    /// Releases the pin at whatever level it was last driven to.
    ///
    /// There is no implicit off.
    ///
    /// ```
    /// use tamer::led::{Led, Polarity};
    /// use tamer::mock::MockOutputPin;
    ///
    /// let mut led = Led::new(MockOutputPin::new(false), Polarity::ActiveHigh).unwrap();
    /// led.on().unwrap();
    /// assert!(led.release().is_set_high());
    /// ```
    #[must_use]
    pub fn release(self) -> P {
        self.pin
    }
}

/// Pure repeating blink schedule on a caller-driven tick clock.
///
/// `on_ticks` lit, then `off_ticks` dark, repeating until
/// [`stop`](Self::stop).
/// The tick unit is the caller's, as for
/// [`MorseKeyer`](crate::morse::MorseKeyer) and
/// [`StagedTimer`](crate::staged::StagedTimer).
///
/// The phase is computed from the tick passed to [`start`](Self::start):
/// `(now - start) % (on_ticks + off_ticks)`.
/// The schedule is never re-anchored on poll time, so a late
/// [`update`](Self::update) lands on the correct phase with no drift, skips
/// whole missed periods, and returns at most one change.
/// Only `u64` subtraction (saturating) and remainder are used on the hot path.
///
/// A new `Blinker` is inactive: [`output`](Self::output) is
/// [`KeyState::Off`] and [`update`](Self::update) returns `None` until
/// [`start`](Self::start).
/// [`start`](Self::start) loads the level at the start tick and returns
/// nothing, so apply [`output`](Self::output) once after it.
///
/// # Zero durations
///
/// Nothing panics or spins:
///
/// - `on_ticks == 0` (with any `off_ticks`): never lit; output stays off.
/// - `off_ticks == 0`, `on_ticks > 0`: solid on.
///
/// In both cases [`update`](Self::update) always returns `None`.
///
/// # Example
///
/// ```
/// use tamer::led::{Blinker, KeyState};
///
/// let mut blinker = Blinker::new(10, 20);
/// blinker.start(100);
/// assert_eq!(blinker.output(), KeyState::On);
/// assert_eq!(blinker.update(109), None);
/// assert_eq!(blinker.update(110), Some(KeyState::Off));
/// assert_eq!(blinker.update(130), Some(KeyState::On));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blinker {
    on_ticks: u64,
    off_ticks: u64,
    since: u64,
    level: KeyState,
    active: bool,
}

impl Blinker {
    /// Creates an inactive blinker: `on_ticks` lit, then `off_ticks` dark.
    ///
    /// ```
    /// use tamer::led::{Blinker, KeyState};
    ///
    /// const SLOW: Blinker = Blinker::new(500, 500);
    /// assert_eq!(SLOW.output(), KeyState::Off);
    /// assert!(!SLOW.is_active());
    /// ```
    #[must_use]
    pub const fn new(on_ticks: u64, off_ticks: u64) -> Self {
        Self {
            on_ticks,
            off_ticks,
            since: 0,
            level: KeyState::Off,
            active: false,
        }
    }

    /// Begins a cycle at `now` with the LED on (unless `on_ticks == 0`).
    ///
    /// Starting again re-anchors the phase at the new tick.
    /// Returns nothing; read [`output`](Self::output) afterwards.
    ///
    /// ```
    /// use tamer::led::{Blinker, KeyState};
    ///
    /// let mut blinker = Blinker::new(1, 1);
    /// blinker.start(7);
    /// assert!(blinker.is_active());
    /// assert_eq!(blinker.output(), KeyState::On);
    /// ```
    pub fn start(&mut self, now: u64) {
        self.level = if self.on_ticks > 0 {
            KeyState::On
        } else {
            KeyState::Off
        };
        self.active = true;
        self.since = now;
    }

    /// Stops the blinker: [`output`](Self::output) is off and
    /// [`update`](Self::update) is a no-op until [`start`](Self::start).
    ///
    /// ```
    /// use tamer::led::{Blinker, KeyState};
    ///
    /// let mut blinker = Blinker::new(1, 1);
    /// blinker.start(0);
    /// blinker.stop();
    /// assert_eq!(blinker.output(), KeyState::Off);
    /// assert_eq!(blinker.update(5), None);
    /// ```
    pub fn stop(&mut self) {
        self.active = false;
        self.level = KeyState::Off;
    }

    /// Advances to `now`.
    ///
    /// Returns `Some(level)` iff the level at `now` differs from the level
    /// before the call, otherwise `None`.
    /// A tick earlier than the start tick clamps to the start (no change).
    /// Missed periods are skipped, never replayed.
    ///
    /// ```
    /// use tamer::led::{Blinker, KeyState};
    ///
    /// let mut blinker = Blinker::new(10, 20);
    /// blinker.start(0);
    /// // 1000 % 30 == 10: the schedule is in its dark phase.
    /// assert_eq!(blinker.update(1000), Some(KeyState::Off));
    /// assert_eq!(blinker.update(1000), None);
    /// ```
    #[must_use]
    pub fn update(&mut self, now: u64) -> Option<KeyState> {
        if !self.active || self.on_ticks == 0 || self.off_ticks == 0 {
            return None;
        }
        let period = self.on_ticks.saturating_add(self.off_ticks);
        let elapsed = now.saturating_sub(self.since);
        let level = if elapsed % period < self.on_ticks {
            KeyState::On
        } else {
            KeyState::Off
        };
        if level == self.level {
            None
        } else {
            self.level = level;
            Some(level)
        }
    }

    /// Returns the current level; re-queryable every tick.
    ///
    /// ```
    /// use tamer::led::{Blinker, KeyState};
    ///
    /// assert_eq!(Blinker::new(1, 1).output(), KeyState::Off);
    /// ```
    #[must_use]
    pub const fn output(&self) -> KeyState {
        self.level
    }

    /// Returns `true` between [`start`](Self::start) and [`stop`](Self::stop).
    ///
    /// ```
    /// use tamer::led::Blinker;
    ///
    /// let mut blinker = Blinker::new(1, 1);
    /// assert!(!blinker.is_active());
    /// blinker.start(0);
    /// assert!(blinker.is_active());
    /// ```
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Returns the configured lit duration in ticks.
    #[must_use]
    pub const fn on_ticks(&self) -> u64 {
        self.on_ticks
    }

    /// Returns the configured dark duration in ticks.
    #[must_use]
    pub const fn off_ticks(&self) -> u64 {
        self.off_ticks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Blinker ---

    #[test]
    fn new_is_inactive_output_off_update_none() {
        let mut b = Blinker::new(10, 20);
        assert!(!b.is_active());
        assert_eq!(b.output(), KeyState::Off);
        assert_eq!(b.update(0), None);
        assert_eq!(b.update(1000), None);
    }

    #[test]
    fn start_loads_on_at_start_tick() {
        let mut b = Blinker::new(10, 20);
        b.start(5);
        assert!(b.is_active());
        assert_eq!(b.output(), KeyState::On);
        assert_eq!(b.update(5), None);
    }

    #[test]
    fn exact_boundary() {
        let mut b = Blinker::new(10, 20);
        b.start(100);
        assert_eq!(b.update(109), None);
        assert_eq!(b.update(110), Some(KeyState::Off));
        assert_eq!(b.update(129), None);
        assert_eq!(b.update(130), Some(KeyState::On));
        assert_eq!(b.update(139), None);
        assert_eq!(b.update(140), Some(KeyState::Off));
    }

    #[test]
    fn update_same_tick_twice_is_none() {
        let mut b = Blinker::new(10, 20);
        b.start(0);
        assert_eq!(b.update(10), Some(KeyState::Off));
        assert_eq!(b.update(10), None);
    }

    #[test]
    fn update_before_start_tick_clamps() {
        let mut b = Blinker::new(10, 20);
        b.start(100);
        assert_eq!(b.update(50), None);
        assert_eq!(b.output(), KeyState::On);
    }

    #[test]
    fn late_update_skips_whole_periods() {
        let mut b = Blinker::new(10, 20);
        b.start(0);
        assert_eq!(b.update(1000), Some(KeyState::Off)); // 1000 % 30 == 10
        assert_eq!(b.update(1020), Some(KeyState::On)); // 1020 % 30 == 0
        assert_eq!(b.update(1500), None); // 1500 % 30 == 0, already on
    }

    #[test]
    fn late_update_does_not_replay_missed_toggles() {
        let mut b = Blinker::new(10, 20);
        b.start(0);
        assert_eq!(b.update(10_000_000 + 15), Some(KeyState::Off));
        assert_eq!(b.update(10_000_000 + 15), None);
    }

    #[test]
    fn no_drift_after_many_periods() {
        let mut b = Blinker::new(10, 20);
        b.start(3);
        for k in 1..=1_000_000u64 {
            let _ = b.update(3 + k * 30);
            assert_eq!(b.output(), KeyState::On);
        }
    }

    #[test]
    fn large_ticks_near_u64_max() {
        let mut b = Blinker::new(10, 20);
        b.start(u64::MAX - 100);
        let _ = b.update(u64::MAX);
        let mut huge = Blinker::new(u64::MAX, u64::MAX);
        huge.start(0);
        // The period saturates at u64::MAX, so this is `MAX % MAX == 0`: lit.
        assert_eq!(huge.update(u64::MAX), None);
        assert_eq!(huge.update(u64::MAX - 1), None);
        assert_eq!(huge.output(), KeyState::On);
    }

    #[test]
    fn stop_behaviour() {
        let mut never = Blinker::new(10, 20);
        never.stop();
        assert!(!never.is_active());
        assert_eq!(never.output(), KeyState::Off);

        let mut b = Blinker::new(10, 20);
        b.start(0);
        b.stop();
        assert!(!b.is_active());
        assert_eq!(b.output(), KeyState::Off);
        assert_eq!(b.update(15), None);
        assert_eq!(b.update(0), None);
    }

    #[test]
    fn restart_after_stop_resets_phase() {
        let mut b = Blinker::new(10, 20);
        b.start(0);
        b.stop();
        b.start(500);
        assert_eq!(b.output(), KeyState::On);
        assert_eq!(b.update(509), None);
        assert_eq!(b.update(510), Some(KeyState::Off));
    }

    #[test]
    fn restart_while_running_re_anchors() {
        let mut b = Blinker::new(10, 20);
        b.start(0);
        assert_eq!(b.update(15), Some(KeyState::Off));
        b.start(15);
        assert_eq!(b.output(), KeyState::On);
        assert_eq!(b.update(24), None);
        assert_eq!(b.update(25), Some(KeyState::Off));
    }

    #[test]
    fn zero_on_ticks_never_lit() {
        for (on, off) in [(0, 10), (0, 0)] {
            let mut b = Blinker::new(on, off);
            b.start(0);
            assert!(b.is_active());
            assert_eq!(b.output(), KeyState::Off);
            for now in 0..100 {
                assert_eq!(b.update(now), None);
            }
            assert_eq!(b.output(), KeyState::Off);
        }
    }

    #[test]
    fn zero_off_ticks_solid_on() {
        let mut b = Blinker::new(10, 0);
        b.start(0);
        assert_eq!(b.output(), KeyState::On);
        for now in 0..100 {
            assert_eq!(b.update(now), None);
        }
        assert_eq!(b.output(), KeyState::On);
    }

    #[test]
    fn one_tick_each_toggles_every_tick() {
        let mut b = Blinker::new(1, 1);
        b.start(0);
        for now in 1..=10u64 {
            let expect = if now % 2 == 1 {
                KeyState::Off
            } else {
                KeyState::On
            };
            assert_eq!(b.update(now), Some(expect));
        }
    }

    #[test]
    fn is_copy_and_accessors() {
        const B: Blinker = Blinker::new(3, 4);
        let a = B;
        let c = a;
        assert_eq!(a, c);
        assert_eq!(c.on_ticks(), 3);
        assert_eq!(c.off_ticks(), 4);
    }

    #[test]
    fn one_app_line_serves_any_key_state_sink() {
        fn drive(b: &mut Blinker, now: u64, mut sink: impl FnMut(KeyState)) {
            if let Some(s) = b.update(now) {
                sink(s);
            }
        }
        let mut log = Vec::new();
        let mut b = Blinker::new(2, 2);
        b.start(0);
        for now in 0..8 {
            drive(&mut b, now, |s| log.push((now, s)));
        }
        assert_eq!(
            log,
            [(2, KeyState::Off), (4, KeyState::On), (6, KeyState::Off)]
        );
    }

    // --- Led ---

    #[cfg(feature = "hal")]
    mod led {
        use super::super::*;
        use core::convert::Infallible;
        use embedded_hal::digital::{ErrorType, OutputPin};

        #[derive(Debug, PartialEq, Eq)]
        struct Fault;

        impl embedded_hal::digital::Error for Fault {
            fn kind(&self) -> embedded_hal::digital::ErrorKind {
                embedded_hal::digital::ErrorKind::Other
            }
        }

        #[derive(Debug, Default)]
        struct FakePin {
            high: bool,
            fail: bool,
            log: Vec<bool>,
        }

        impl ErrorType for FakePin {
            type Error = Fault;
        }

        impl OutputPin for FakePin {
            fn set_low(&mut self) -> Result<(), Fault> {
                if self.fail {
                    return Err(Fault);
                }
                self.high = false;
                self.log.push(false);
                Ok(())
            }
            fn set_high(&mut self) -> Result<(), Fault> {
                if self.fail {
                    return Err(Fault);
                }
                self.high = true;
                self.log.push(true);
                Ok(())
            }
        }

        fn led(polarity: Polarity) -> Led<FakePin> {
            Led::new(FakePin::default(), polarity).unwrap()
        }

        #[test]
        fn new_drives_off() {
            let l = led(Polarity::ActiveHigh);
            assert!(!l.is_on());
            assert!(!l.release().high);
            let l = led(Polarity::ActiveLow);
            assert!(!l.is_on());
            assert!(l.release().high);
        }

        #[test]
        fn level_mapping_table() {
            for (pol, on, high) in [
                (Polarity::ActiveHigh, true, true),
                (Polarity::ActiveHigh, false, false),
                (Polarity::ActiveLow, true, false),
                (Polarity::ActiveLow, false, true),
            ] {
                let mut l = led(pol);
                l.set(on).unwrap();
                assert_eq!(l.is_on(), on);
                assert_eq!(l.release().high, high);
            }
        }

        #[test]
        fn on_off_mirror() {
            let mut l = led(Polarity::ActiveHigh);
            l.on().unwrap();
            assert!(l.is_on());
            l.off().unwrap();
            assert!(!l.is_on());
            let mut l = led(Polarity::ActiveLow);
            l.on().unwrap();
            assert!(!l.pin.high);
            l.off().unwrap();
            assert!(l.pin.high);
        }

        #[test]
        fn toggle_flips_state_and_pin() {
            for pol in [Polarity::ActiveHigh, Polarity::ActiveLow] {
                let mut l = led(pol);
                let start = l.pin.high;
                l.toggle().unwrap();
                assert!(l.is_on());
                assert_eq!(l.pin.high, !start);
                l.toggle().unwrap();
                assert!(!l.is_on());
                assert_eq!(l.pin.high, start);
            }
        }

        #[test]
        fn set_is_idempotent_and_still_writes_pin() {
            let mut l = led(Polarity::ActiveHigh);
            let n = l.pin.log.len();
            l.set(true).unwrap();
            l.set(true).unwrap();
            assert!(l.is_on());
            assert_eq!(l.pin.log.len(), n + 2);
        }

        #[test]
        fn set_state_maps_key_state() {
            let mut l = led(Polarity::ActiveHigh);
            l.set_state(KeyState::On).unwrap();
            assert!(l.is_on());
            l.set_state(KeyState::Off).unwrap();
            assert!(!l.is_on());
        }

        #[test]
        fn failing_write_in_new_returns_err() {
            let pin = FakePin {
                fail: true,
                ..FakePin::default()
            };
            assert_eq!(Led::new(pin, Polarity::ActiveHigh).err(), Some(Fault));
        }

        #[test]
        fn failing_writes_leave_state_unchanged_and_recover() {
            let mut l = led(Polarity::ActiveLow);
            l.pin.fail = true;
            assert_eq!(l.on(), Err(Fault));
            assert!(!l.is_on());
            l.pin.fail = false;
            l.on().unwrap();
            assert!(l.is_on());
            l.pin.fail = true;
            assert_eq!(l.off(), Err(Fault));
            assert!(l.is_on());
            assert_eq!(l.toggle(), Err(Fault));
            assert!(l.is_on());
            l.pin.fail = false;
            l.toggle().unwrap();
            assert!(!l.is_on());
        }

        #[test]
        fn release_keeps_last_level() {
            let mut l = led(Polarity::ActiveHigh);
            l.on().unwrap();
            assert!(l.release().high);
        }

        #[test]
        fn polarity_accessor() {
            assert_eq!(led(Polarity::ActiveLow).polarity(), Polarity::ActiveLow);
        }

        #[test]
        fn blinker_drives_led_over_three_periods() {
            for (pol, on_level) in [(Polarity::ActiveHigh, true), (Polarity::ActiveLow, false)] {
                let mut l = led(pol);
                let mut b = Blinker::new(2, 3);
                b.start(0);
                l.set_state(b.output()).unwrap();
                for now in 0..=15 {
                    if let Some(s) = b.update(now) {
                        l.set_state(s).unwrap();
                    }
                }
                let off_level = !on_level;
                // new (off), start (on), then three periods of off/on.
                let mut expect = vec![off_level, on_level];
                for _ in 0..3 {
                    expect.extend([off_level, on_level]);
                }
                assert_eq!(l.release().log, expect);
            }
        }

        #[test]
        fn works_with_infallible_mock() {
            let mut l = Led::new(crate::mock::MockOutputPin::new(true), Polarity::ActiveHigh)
                .unwrap_or_else(|e: Infallible| match e {});
            l.on().unwrap_or_else(|e: Infallible| match e {});
            assert!(l.is_on());
        }
    }
}
