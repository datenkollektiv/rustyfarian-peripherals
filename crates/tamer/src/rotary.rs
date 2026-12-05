//! Quadrature rotary encoder decoder — [`QuadratureDecoder`] and
//! [`EncoderDirection`].
//!
//! # Decoding
//!
//! A rotary encoder outputs two square waves (A and B) 90° out of phase.
//! Together they form a 2-bit Gray-code sequence.
//! For a typical EC11 encoder rotating clockwise, the sequence is:
//!
//! ```text
//! 11 → 01 → 00 → 10 → 11   (CW)
//! 11 → 10 → 00 → 01 → 11   (CCW)
//! ```
//!
//! # Accumulator debouncing
//!
//! Contact bounce causes rapid, spurious transitions between adjacent states.
//! Rather than emitting an event on every valid transition, the decoder
//! accumulates half-steps and only emits a position change when the
//! accumulator reaches `±steps_per_detent`.
//! Spurious transitions in the opposite direction subtract from the
//! accumulator, naturally cancelling noise without time-based logic.
//!
//! # Skipped samples
//!
//! A sample where A and B both changed at once (a 2-bit jump) carries no
//! direction, so [`QuadratureDecoder::update`] drops it.
//! The decoder still counts it in
//! [`skipped_count`](QuadratureDecoder::skipped_count), so a consumer whose
//! sampling is starved can detect that intermediate states were missed.
//!
//! # Example
//!
//! ```
//! use tamer::rotary::{EncoderDirection, QuadratureDecoder};
//!
//! let mut dec = QuadratureDecoder::new(true, true, 4);
//!
//! // CW: 11 → 01 → 00 → 10 → 11
//! dec.update(false, true);
//! dec.update(false, false);
//! dec.update(true, false);
//! assert_eq!(dec.update(true, true), Some(EncoderDirection::Clockwise));
//! assert_eq!(dec.position(), 1);
//! ```

use crate::button::ButtonEvent;
#[cfg(not(target_arch = "avr"))]
use core::sync::atomic::{fence, AtomicI32, AtomicU32, Ordering};

/// The direction of a confirmed encoder detent step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EncoderDirection {
    /// The encoder moved clockwise (position increased by 1).
    Clockwise,
    /// The encoder moved counter-clockwise (position decreased by 1).
    CounterClockwise,
}

/// Synchronous core of a rotary encoder with a push button.
///
/// This is the tier-agnostic contract shared by the ESP-IDF
/// `rustyfarian_esp_idf_peripherals::rotary::Encoder` and the esp-hal
/// `rustyfarian_esp_hal_peripherals::rotary::InterruptEncoder`.
/// Application code written against `E: RotaryEncoder` runs unchanged on either tier and against [`NoopRotaryEncoder`] on the host.
///
/// # Contract
///
/// - [`update`](Self::update) polls only the button and returns a completed gesture, if any.
///   Gestures are measured against `now_ms`, so pass the same monotonic millisecond clock on every call.
/// - [`position`](Self::position) reflects the detents decoded so far, including those that arrived while the caller was blocked.
///   Implementors decode rotation independently of the caller's polling loop (in the tiers: a GPIO interrupt).
///   Capture is still bounded by interrupt latency and by edges the implementation cannot observe.
/// - The position wraps on `i32` overflow and never panics, so callers can take deltas with `wrapping_sub`.
/// - [`set_position`](Self::set_position) overwrites the position and discards any partial detent.
/// - [`reset`](Self::reset) is `set_position(0)`.
/// - [`is_button_pressed`](Self::is_button_pressed) returns the debounced button state.
///
/// # Thread safety
///
/// The trait has no `Send` or `Sync` bound.
/// Some implementors (the esp-hal `InterruptEncoder`) are `!Send`, so generic code must not require `E: Send`.
///
/// # Not implemented by the async esp-hal `Encoder`
///
/// `rustyfarian_esp_hal_peripherals::rotary::Encoder` deliberately does **not** implement this trait.
/// Its `position()` only advances while `wait_for_step` is being polled, so behind this trait it would look like a drop-in but lose detents whenever the caller blocks.
/// Use `InterruptEncoder` on esp-hal when you need this trait.
///
/// # Out of scope
///
/// Diagnostics (`isr_count`, `edge_count`, `skipped_count`, `pin_a_is_high`, `pin_b_is_high`) and tier-specific extras (`wait_for_step`, constructors, config) stay as inherent methods on the concrete types.
/// Constructors are not part of the trait because they take tier-specific pin and peripheral types.
///
/// # Evolution
///
/// The trait is not sealed, so downstream crates may implement it.
/// New methods will only be added with default bodies.
///
/// # Examples
///
/// ```
/// use tamer::button::ButtonEvent;
/// use tamer::rotary::{NoopRotaryEncoder, RotaryEncoder};
///
/// /// Tier-agnostic knob tick: one function for ESP-IDF, esp-hal, and host tests.
/// fn on_tick<E: RotaryEncoder>(enc: &mut E, now_ms: u64) -> (i32, Option<ButtonEvent>) {
///     let event = enc.update(now_ms);
///     if event == Some(ButtonEvent::LongPress) {
///         enc.reset();
///     }
///     (enc.position(), event)
/// }
///
/// let mut enc = NoopRotaryEncoder::new();
/// enc.set_position(7);
/// assert_eq!(on_tick(&mut enc, 0), (7, None));
/// assert!(!enc.is_button_pressed());
/// ```
pub trait RotaryEncoder {
    /// Polls the button and returns a debounced press/release/gesture event, if one completed.
    ///
    /// `now_ms` is a monotonic millisecond timestamp.
    /// Call this regularly; a gesture is only ever reported on a call to `update`.
    fn update(&mut self, now_ms: u64) -> Option<ButtonEvent>;

    /// Returns the current encoder position in detents.
    ///
    /// Takes `&self` and never blocks.
    /// Overflow wraps (`i32::MAX` + 1 detent is `i32::MIN`) and must not panic.
    #[must_use]
    fn position(&self) -> i32;

    /// Overwrites the position and clears the decoder's partial-detent accumulator.
    ///
    /// Any `i32` is valid, including the extremes; later detents wrap rather than panic.
    fn set_position(&mut self, position: i32);

    /// Resets the position to zero.
    ///
    /// Equivalent to `set_position(0)`.
    fn reset(&mut self) {
        self.set_position(0);
    }

    /// Returns the current debounced (stable) button-pressed state.
    #[must_use]
    fn is_button_pressed(&self) -> bool;
}

/// Do-nothing [`RotaryEncoder`] for host tests and trait-generic code.
///
/// It never produces a button event and its button is never pressed.
/// It does honour the position contract so generic code can be exercised:
/// [`set_position`](RotaryEncoder::set_position) and [`reset`](RotaryEncoder::reset) are observable through [`position`](RotaryEncoder::position).
/// It does not decode rotation (there is no input to decode), so the position only changes through those two calls.
///
/// [`Default`] yields position `0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NoopRotaryEncoder {
    position: i32,
}

impl NoopRotaryEncoder {
    /// Creates a mock encoder at position `0`.
    #[must_use]
    pub const fn new() -> Self {
        Self { position: 0 }
    }
}

impl RotaryEncoder for NoopRotaryEncoder {
    fn update(&mut self, _now_ms: u64) -> Option<ButtonEvent> {
        None
    }

    fn position(&self) -> i32 {
        self.position
    }

    fn set_position(&mut self, position: i32) {
        self.position = position;
    }

    fn is_button_pressed(&self) -> bool {
        false
    }
}

/// Signed half-step for one `(prev, next)` state pair, where `state = A << 1 | B`.
///
/// `+1` is one CW half-step, `-1` one CCW half-step, `0` is no change or an invalid 2-bit jump.
/// Pure arithmetic: no table, no indexing, no branch, no call, so it is safe to place in RAM-resident code.
#[inline(always)]
const fn quad_step(prev: u8, next: u8) -> i32 {
    let x = (prev ^ (next >> 1)) & 1; // B_prev ^ A_next
    let y = ((prev >> 1) ^ next) & 1; // A_prev ^ B_next
    (x as i32).wrapping_sub(y as i32)
}

/// Error returned by [`QuadratureDecoder::try_new`] when `steps_per_detent`
/// is `0`.
///
/// A detent needs at least one valid transition, so `0` can never complete one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetentStepsError {
    /// `steps_per_detent` was `0`.
    Zero,
}

impl core::fmt::Display for DetentStepsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Zero => f.write_str("steps_per_detent must be greater than zero"),
        }
    }
}

impl core::error::Error for DetentStepsError {}

/// Pure quadrature decoder with accumulator-based debouncing.
///
/// Feed GPIO samples via [`update`](QuadratureDecoder::update) and read the
/// accumulated [`position`](QuadratureDecoder::position).
///
/// # Example
///
/// ```
/// use tamer::rotary::{EncoderDirection, QuadratureDecoder};
///
/// let mut dec = QuadratureDecoder::new(true, true, 4);
///
/// // One CCW detent: 11 → 10 → 00 → 01 → 11
/// dec.update(true, false);
/// dec.update(false, false);
/// dec.update(false, true);
/// assert_eq!(dec.update(true, true), Some(EncoderDirection::CounterClockwise));
/// assert_eq!(dec.position(), -1);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct QuadratureDecoder {
    last_state: u8,
    accumulator: i32,
    steps_per_detent: i32,
    position: i32,
    skipped: u32,
    edges: u32,
}

impl QuadratureDecoder {
    /// Creates a new decoder.
    ///
    /// `initial_a` / `initial_b`: current GPIO levels at construction time.
    ///
    /// `steps_per_detent`: valid quadrature transitions per physical detent.
    /// Use `4` for full-step EC11 encoders (most common), `2` for half-step.
    /// Must be greater than zero.
    ///
    /// # Panics
    ///
    /// Panics if `steps_per_detent` is `0`.
    #[must_use]
    pub fn new(initial_a: bool, initial_b: bool, steps_per_detent: u8) -> Self {
        assert!(
            steps_per_detent > 0,
            "steps_per_detent must be greater than zero, got {steps_per_detent}"
        );
        Self {
            last_state: (initial_a as u8) << 1 | initial_b as u8,
            accumulator: 0,
            steps_per_detent: i32::from(steps_per_detent),
            position: 0,
            skipped: 0,
            edges: 0,
        }
    }

    /// Creates a new decoder, rejecting `steps_per_detent == 0` instead of
    /// panicking.
    ///
    /// Arguments are as for [`new`](QuadratureDecoder::new).
    ///
    /// # Errors
    ///
    /// Returns [`DetentStepsError::Zero`] if `steps_per_detent` is `0`.
    ///
    /// # Example
    ///
    /// ```
    /// use tamer::rotary::{DetentStepsError, QuadratureDecoder};
    ///
    /// assert!(QuadratureDecoder::try_new(true, true, 4).is_ok());
    /// assert_eq!(
    ///     QuadratureDecoder::try_new(true, true, 0).unwrap_err(),
    ///     DetentStepsError::Zero
    /// );
    /// ```
    pub fn try_new(
        initial_a: bool,
        initial_b: bool,
        steps_per_detent: u8,
    ) -> Result<Self, DetentStepsError> {
        if steps_per_detent == 0 {
            return Err(DetentStepsError::Zero);
        }
        Ok(Self::new(initial_a, initial_b, steps_per_detent))
    }

    /// Feeds a new A/B sample.
    ///
    /// Returns `Some(EncoderDirection::Clockwise)` or
    /// `Some(EncoderDirection::CounterClockwise)` when the accumulator
    /// reaches a full detent.
    /// Returns `None` for partial steps, bounce, or invalid transitions.
    /// An invalid transition (both pins changed) is also counted in
    /// [`skipped_count`](QuadratureDecoder::skipped_count).
    /// A sample equal to the previous one changes nothing, so callers may
    /// feed every sample without de-duplicating; samples that differ are
    /// counted in [`edge_count`](QuadratureDecoder::edge_count).
    ///
    /// The body is placement-safe: it uses no table, indexing, checked arithmetic, division or out-of-line call, so a tier may run it from RAM-resident code (for example an interrupt handler that must survive a flash-cache-disabled window).
    #[inline(always)]
    pub fn update(&mut self, a: bool, b: bool) -> Option<EncoderDirection> {
        let prev = self.last_state;
        let state = (a as u8) << 1 | b as u8;
        self.edges = self.edges.wrapping_add((prev != state) as u32);
        self.skipped = self.skipped.wrapping_add(((prev ^ state) == 0b11) as u32);
        let step = quad_step(prev, state);
        self.last_state = state;
        self.accumulator = self.accumulator.wrapping_add(step);
        let detent = self.steps_per_detent;
        if self.accumulator >= detent {
            self.position = self.position.wrapping_add(1);
            self.accumulator = 0;
            Some(EncoderDirection::Clockwise)
        } else if self.accumulator <= detent.wrapping_neg() {
            self.position = self.position.wrapping_sub(1);
            self.accumulator = 0;
            Some(EncoderDirection::CounterClockwise)
        } else {
            None
        }
    }

    /// Returns the absolute position (increases CW, decreases CCW).
    ///
    /// The position wraps on `i32` overflow (`i32::MAX` + 1 CW detent is `i32::MIN`, and vice versa) and never panics.
    /// Use `wrapping_sub` to compute deltas across the boundary.
    #[must_use]
    #[inline(always)]
    pub fn position(&self) -> i32 {
        self.position
    }

    /// Returns how many samples skipped a Gray-code state since construction.
    ///
    /// A skipped sample is one where A and B changed at once (`00↔11` or
    /// `01↔10`): at least one intermediate state was missed, or the contacts
    /// bounced.
    /// [`update`](QuadratureDecoder::update) drops such a sample, so a
    /// growing count signals that sampling is too slow and detents may be
    /// lost — it does not prove a detent was lost.
    /// A zero count does not prove nothing was lost either: missing exactly
    /// two states lands on a valid neighbour, and a missed full cycle looks
    /// like no change.
    ///
    /// The count is monotonic, wraps at `u32::MAX`, and is not cleared by
    /// [`set_position`](QuadratureDecoder::set_position) or
    /// [`reset`](QuadratureDecoder::reset).
    /// Measure a window by taking deltas with `wrapping_sub`.
    ///
    /// # Example
    ///
    /// ```
    /// use tamer::rotary::QuadratureDecoder;
    ///
    /// let mut dec = QuadratureDecoder::new(true, true, 4);
    /// let before = dec.skipped_count();
    ///
    /// // CW 11 → 01, then the 00 sample is missed: 01 → 10 is a 2-bit jump.
    /// dec.update(false, true);
    /// assert_eq!(dec.update(true, false), None);
    /// assert_eq!(dec.skipped_count().wrapping_sub(before), 1);
    /// ```
    #[must_use]
    #[inline(always)]
    pub fn skipped_count(&self) -> u32 {
        self.skipped
    }

    /// Returns how many fed samples differed from the previous one since
    /// construction.
    ///
    /// Every changed `(a, b)` pair counts, including invalid two-bit jumps
    /// (which are also in [`skipped_count`](QuadratureDecoder::skipped_count));
    /// repeated identical samples do not.
    /// Edges that coincide or bounce between two samples are not counted
    /// individually.
    /// The count is a bring-up diagnostic, not a detent count, and it is
    /// monotonic, wraps at `u32::MAX`, and is not cleared by
    /// [`set_position`](QuadratureDecoder::set_position) or
    /// [`reset`](QuadratureDecoder::reset).
    /// Measure a window by taking deltas with `wrapping_sub`.
    ///
    /// # Example
    ///
    /// ```
    /// use tamer::rotary::QuadratureDecoder;
    ///
    /// let mut dec = QuadratureDecoder::new(true, true, 4);
    /// dec.update(true, true); // unchanged: not an edge
    /// dec.update(false, true);
    /// dec.update(false, true); // unchanged again
    /// assert_eq!(dec.edge_count(), 1);
    /// ```
    #[must_use]
    #[inline(always)]
    pub fn edge_count(&self) -> u32 {
        self.edges
    }

    /// Overwrites the absolute position and clears the accumulator.
    ///
    /// The [`skipped_count`](QuadratureDecoder::skipped_count) and
    /// [`edge_count`](QuadratureDecoder::edge_count) are preserved.
    #[inline(always)]
    pub fn set_position(&mut self, position: i32) {
        self.position = position;
        self.accumulator = 0;
    }

    /// Re-seeds the remembered A/B levels without touching position, accumulator or counters.
    ///
    /// Use it after samples were deliberately not fed (for example while a tier held its sampling gate closed), so the next [`update`](QuadratureDecoder::update) does not see the gap as an edge or a skipped state.
    ///
    /// # Example
    ///
    /// ```
    /// use tamer::rotary::QuadratureDecoder;
    ///
    /// let mut dec = QuadratureDecoder::new(true, true, 4);
    /// dec.resync(false, false);
    /// dec.update(false, false);
    /// assert_eq!(dec.edge_count(), 0);
    /// assert_eq!(dec.skipped_count(), 0);
    /// ```
    #[inline(always)]
    pub fn resync(&mut self, a: bool, b: bool) {
        self.last_state = (a as u8) << 1 | b as u8;
    }

    /// Resets the position to zero and clears the accumulator.
    ///
    /// The [`skipped_count`](QuadratureDecoder::skipped_count) and
    /// [`edge_count`](QuadratureDecoder::edge_count) are preserved.
    #[inline(always)]
    pub fn reset(&mut self) {
        self.position = 0;
        self.accumulator = 0;
    }
}

/// Single-producer, single-consumer "latest request" cell for an `i32`.
///
/// It carries a `set_position` request from a task (the producer) to an interrupt handler (the consumer) that exclusively owns a [`QuadratureDecoder`].
/// The consumer applies the request at its next tick, so the decoder never has two writers.
///
/// Only atomic `load`, `store` and `fence` are used, never read-modify-write, so the type works on targets without hardware atomics (`riscv32imc`) and runs without any library call.
/// No 64-bit atomics are used.
/// Not available on AVR, which has no 32-bit atomics.
///
/// # Protocol
///
/// - [`post`](SeqMailbox::post) is for one producer only.
///   A second producer can lose a request but cannot cause undefined behaviour.
///   Posting twice before the consumer ticks keeps the last value.
/// - [`consume`](SeqMailbox::consume) is for one consumer only and never loops.
///   If it overlaps a `post` it returns `false` and the request is applied at the next tick.
/// - [`pending`](SeqMailbox::pending) is the producer-side read-your-write probe.
///
/// # Ordering
///
/// `post` publishes with Release; `consume` and `pending` read with Acquire, so a reader that sees a request sees its value.
/// `consume` acknowledges with Release, so a producer that sees the acknowledgement also sees every store the consumer made before `consume` returned.
///
/// # Example
///
/// ```
/// use tamer::rotary::{QuadratureDecoder, SeqMailbox};
///
/// let mailbox = SeqMailbox::new();
/// let mut dec = QuadratureDecoder::new(true, true, 4);
///
/// mailbox.post(10);
/// assert_eq!(mailbox.pending(), Some(10));
///
/// // The consumer's tick:
/// assert!(mailbox.consume(|v| dec.set_position(v)));
/// assert_eq!(dec.position(), 10);
/// assert_eq!(mailbox.pending(), None);
/// assert!(!mailbox.consume(|_| unreachable!()));
/// ```
#[cfg(not(target_arch = "avr"))]
pub struct SeqMailbox {
    /// Written only by the producer: even = stable, odd = write in progress.
    req: AtomicU32,
    /// Written only by the producer.
    value: AtomicI32,
    /// Written only by the consumer: the even `req` last consumed.
    ack: AtomicU32,
}

#[cfg(not(target_arch = "avr"))]
impl SeqMailbox {
    /// Creates an empty mailbox with no pending request.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            req: AtomicU32::new(0),
            value: AtomicI32::new(0),
            ack: AtomicU32::new(0),
        }
    }

    /// Posts `value` as the latest request, replacing any unconsumed one.
    ///
    /// Producer only.
    /// Never blocks and never panics.
    #[inline(always)]
    pub fn post(&self, value: i32) {
        // Only this side writes `req`, so a plain load is enough.
        let s = self.req.load(Ordering::Relaxed);
        self.req.store(s.wrapping_add(1), Ordering::Relaxed); // odd: in progress
        fence(Ordering::Release);
        self.value.store(value, Ordering::Relaxed);
        self.req.store(s.wrapping_add(2), Ordering::Release); // even: published
    }

    /// Returns the request that has been posted but not yet consumed, if any.
    ///
    /// Intended for the producer's own thread, where it is never torn.
    /// It returns `None` when nothing is pending, and also when it overlaps a concurrent `post` (an inconsistent read).
    #[must_use]
    #[inline(always)]
    pub fn pending(&self) -> Option<i32> {
        let s1 = self.req.load(Ordering::Acquire);
        if s1 & 1 == 1 || s1 == self.ack.load(Ordering::Acquire) {
            return None;
        }
        let v = self.value.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if self.req.load(Ordering::Relaxed) == s1 {
            Some(v)
        } else {
            None
        }
    }

    /// Applies the pending request through `apply`, if there is one and it is stable.
    ///
    /// Consumer only (the interrupt handler).
    /// Returns `true` if `apply` ran.
    /// Returns `false` when nothing is pending, or when a `post` overlapped the read; in the latter case the request stays pending for the next tick.
    /// A request posted while `apply` runs is not acknowledged and is applied at the next tick.
    #[inline(always)]
    pub fn consume<F: FnOnce(i32)>(&self, apply: F) -> bool {
        let s1 = self.req.load(Ordering::Acquire);
        if s1 & 1 == 1 || s1 == self.ack.load(Ordering::Relaxed) {
            return false;
        }
        let v = self.value.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if self.req.load(Ordering::Relaxed) != s1 {
            return false;
        }
        apply(v);
        self.ack.store(s1, Ordering::Release);
        true
    }
}

#[cfg(not(target_arch = "avr"))]
impl Default for SeqMailbox {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_arch = "avr"))]
impl core::fmt::Debug for SeqMailbox {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SeqMailbox")
            .field("pending", &self.pending())
            .finish()
    }
}

/// Thin `embedded-hal` adapter that drives a [`QuadratureDecoder`] from two
/// digital input pins.
///
/// Both pins must share the same `Error` type.
/// If your HAL uses different error types for each pin, newtype-wrap the second
/// pin to unify them, or use a HAL (such as `esp-idf-hal`) that already uses a
/// single error type for all GPIO.
///
/// # Example
///
/// The example uses [`MockInputPin`](crate::mock::MockInputPin) for both
/// channels.
///
/// ```
/// # #[cfg(feature = "hal")] {
/// use tamer::rotary::{EncoderDirection, QuadratureInput};
/// use tamer::mock::MockInputPin;
///
/// let pin_a = MockInputPin::new(true);
/// let pin_b = MockInputPin::new(true);
/// let mut enc = QuadratureInput::new(pin_a, pin_b, true, true, 4);
///
/// // Drive CW: 11 → 01
/// enc.pin_a_mut().set_low();
/// assert_eq!(enc.update().unwrap(), None);
/// # }
/// ```
#[cfg(feature = "hal")]
pub struct QuadratureInput<A, B> {
    pin_a: A,
    pin_b: B,
    decoder: QuadratureDecoder,
}

#[cfg(feature = "hal")]
impl<A, B> QuadratureInput<A, B>
where
    A: embedded_hal::digital::InputPin,
    B: embedded_hal::digital::InputPin<Error = A::Error>,
{
    /// Creates a new adapter.
    ///
    /// `pin_a` / `pin_b`: the two quadrature input pins.
    ///
    /// `initial_a` / `initial_b`: the logical levels at construction time.
    /// These must match the pins' actual levels; otherwise the first
    /// [`update`](QuadratureInput::update) may register an artificial
    /// transition. Use [`try_from_pins`](QuadratureInput::try_from_pins) to
    /// seed from the live pin state instead.
    ///
    /// `steps_per_detent`: passed through to [`QuadratureDecoder::new`].
    ///
    /// # Panics
    ///
    /// Panics if `steps_per_detent` is `0`.
    /// See [`QuadratureDecoder::new`] for the invariant.
    #[must_use]
    pub fn new(pin_a: A, pin_b: B, initial_a: bool, initial_b: bool, steps_per_detent: u8) -> Self {
        Self {
            pin_a,
            pin_b,
            decoder: QuadratureDecoder::new(initial_a, initial_b, steps_per_detent),
        }
    }

    /// Creates a new adapter, seeding the decoder's initial state by reading
    /// both pins once. This avoids the desynchronization risk of passing
    /// explicit `initial_a` / `initial_b` levels to [`new`](QuadratureInput::new).
    ///
    /// # Errors
    ///
    /// Returns `Err(e)` if either initial pin read fails.
    ///
    /// # Panics
    ///
    /// Panics if `steps_per_detent` is `0`.
    pub fn try_from_pins(
        mut pin_a: A,
        mut pin_b: B,
        steps_per_detent: u8,
    ) -> Result<Self, A::Error> {
        let initial_a = pin_a.is_high()?;
        let initial_b = pin_b.is_high()?;
        Ok(Self {
            pin_a,
            pin_b,
            decoder: QuadratureDecoder::new(initial_a, initial_b, steps_per_detent),
        })
    }

    /// Reads both pins and ticks the internal [`QuadratureDecoder`].
    ///
    /// Returns `Ok(Some(direction))` on a confirmed detent step,
    /// `Ok(None)` for partial/noisy transitions,
    /// or `Err(e)` if either pin read fails.
    pub fn update(&mut self) -> Result<Option<EncoderDirection>, A::Error> {
        let a = self.pin_a.is_high()?;
        let b = self.pin_b.is_high()?;
        Ok(self.decoder.update(a, b))
    }

    /// Returns the accumulated position from the underlying decoder.
    #[must_use]
    pub fn position(&self) -> i32 {
        self.decoder.position()
    }

    /// Returns the skipped-sample count from the underlying decoder.
    ///
    /// See [`QuadratureDecoder::skipped_count`].
    #[must_use]
    pub fn skipped_count(&self) -> u32 {
        self.decoder.skipped_count()
    }

    /// Overwrites the position and clears the accumulator.
    pub fn set_position(&mut self, position: i32) {
        self.decoder.set_position(position);
    }

    /// Resets position to zero and clears the accumulator.
    pub fn reset(&mut self) {
        self.decoder.reset();
    }

    /// Returns a shared reference to pin A.
    pub fn pin_a(&self) -> &A {
        &self.pin_a
    }

    /// Returns a shared reference to pin B.
    pub fn pin_b(&self) -> &B {
        &self.pin_b
    }

    /// Returns a mutable reference to pin A.
    pub fn pin_a_mut(&mut self) -> &mut A {
        &mut self.pin_a
    }

    /// Returns a mutable reference to pin B.
    pub fn pin_b_mut(&mut self) -> &mut B {
        &mut self.pin_b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_new_rejects_zero_steps() {
        assert_eq!(
            QuadratureDecoder::try_new(true, true, 0).unwrap_err(),
            DetentStepsError::Zero
        );
    }

    #[test]
    fn try_new_accepts_valid_steps_and_matches_new() {
        for steps in [1u8, 2, 4, 255] {
            let mut a = QuadratureDecoder::try_new(true, true, steps).unwrap();
            let mut b = QuadratureDecoder::new(true, true, steps);
            for (x, y) in [(false, true), (false, false), (true, false), (true, true)] {
                assert_eq!(a.update(x, y), b.update(x, y));
            }
            assert_eq!(a.position(), b.position());
        }
    }

    #[test]
    fn detent_steps_error_displays() {
        assert_eq!(
            DetentStepsError::Zero.to_string(),
            "steps_per_detent must be greater than zero"
        );
    }

    fn decoder() -> QuadratureDecoder {
        // Start at state 11 (both pins high — typical resting detent position).
        QuadratureDecoder::new(true, true, 4)
    }

    /// Drive one full CW quadrature cycle: 11 → 01 → 00 → 10 → 11.
    fn one_cw(dec: &mut QuadratureDecoder) -> Option<EncoderDirection> {
        dec.update(false, true); // 11→01
        dec.update(false, false); // 01→00
        dec.update(true, false); // 00→10
        dec.update(true, true) // 10→11 — returns Some(Clockwise) here
    }

    /// Drive one full CCW quadrature cycle: 11 → 10 → 00 → 01 → 11.
    fn one_ccw(dec: &mut QuadratureDecoder) -> Option<EncoderDirection> {
        dec.update(true, false); // 11→10
        dec.update(false, false); // 10→00
        dec.update(false, true); // 00→01
        dec.update(true, true) // 01→11 — returns Some(CounterClockwise) here
    }

    #[test]
    fn cw_one_detent_increments_position() {
        let mut dec = decoder();
        assert_eq!(one_cw(&mut dec), Some(EncoderDirection::Clockwise));
        assert_eq!(dec.position(), 1);
    }

    #[test]
    fn ccw_one_detent_decrements_position() {
        let mut dec = decoder();
        assert_eq!(one_ccw(&mut dec), Some(EncoderDirection::CounterClockwise));
        assert_eq!(dec.position(), -1);
    }

    #[test]
    fn multiple_cw_detents_accumulate() {
        let mut dec = decoder();
        for i in 1..=5_i32 {
            assert_eq!(one_cw(&mut dec), Some(EncoderDirection::Clockwise));
            assert_eq!(dec.position(), i);
        }
    }

    #[test]
    fn multiple_ccw_detents_accumulate() {
        let mut dec = decoder();
        for i in 1..=5_i32 {
            assert_eq!(one_ccw(&mut dec), Some(EncoderDirection::CounterClockwise));
            assert_eq!(dec.position(), -i);
        }
    }

    #[test]
    fn cw_then_ccw_returns_to_zero() {
        let mut dec = decoder();
        one_cw(&mut dec);
        one_ccw(&mut dec);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn invalid_two_bit_jump_is_ignored() {
        let mut dec = decoder();
        // 11 → 00 is a 2-bit jump; must not count.
        assert_eq!(dec.update(false, false), None);
        assert_eq!(dec.position(), 0);
        // 00 → 11 is also a 2-bit jump.
        assert_eq!(dec.update(true, true), None);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn bounce_at_detent_does_not_drift() {
        let mut dec = decoder();
        // Rapid oscillation between 11 and 10 without completing a cycle.
        for _ in 0..20 {
            dec.update(true, false); // 11→10: acc = -1
            dec.update(true, true); // 10→11: acc = 0
        }
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn partial_rotation_reversed_before_detent_does_not_count() {
        let mut dec = decoder();
        // 3 steps CW (acc = 3, not yet a full detent)…
        dec.update(false, true); // 11→01: acc = 1
        dec.update(false, false); // 01→00: acc = 2
        dec.update(true, false); // 00→10: acc = 3
                                 // …then 3 steps CCW back.
        dec.update(false, false); // 10→00: acc = 2
        dec.update(false, true); // 00→01: acc = 1
        dec.update(true, true); // 01→11: acc = 0
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn set_position_mid_detent_discards_partial_cw_progress() {
        let mut dec = decoder();
        dec.update(false, true); // 11→01
        dec.update(false, false); // 01→00
        dec.update(true, false); // 00→10 — 3 of 4 transitions
        dec.set_position(42);
        assert_eq!(dec.position(), 42);
        // The 4th transition alone must not complete a detent.
        assert_eq!(dec.update(true, true), None); // 10→11
        assert_eq!(dec.position(), 42);
    }

    #[test]
    fn set_position_mid_detent_discards_partial_ccw_progress() {
        let mut dec = decoder();
        dec.update(true, false); // 11→10
        dec.update(false, false); // 10→00
        dec.update(false, true); // 00→01 — 3 of 4 transitions
        dec.set_position(42);
        assert_eq!(dec.position(), 42);
        assert_eq!(dec.update(true, true), None); // 01→11
        assert_eq!(dec.position(), 42);
    }

    #[test]
    fn reset_mid_detent_discards_partial_cw_progress() {
        let mut dec = decoder();
        one_cw(&mut dec);
        dec.update(false, true); // 11→01
        dec.update(false, false); // 01→00
        dec.update(true, false); // 00→10 — 3 of 4 transitions
        dec.reset();
        assert_eq!(dec.position(), 0);
        assert_eq!(dec.update(true, true), None); // 10→11
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn reset_mid_detent_discards_partial_ccw_progress() {
        let mut dec = decoder();
        one_ccw(&mut dec);
        dec.update(true, false); // 11→10
        dec.update(false, false); // 10→00
        dec.update(false, true); // 00→01 — 3 of 4 transitions
        dec.reset();
        assert_eq!(dec.position(), 0);
        assert_eq!(dec.update(true, true), None); // 01→11
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn position_wraps_from_max_to_min_on_cw_detent() {
        let mut dec = decoder();
        dec.set_position(i32::MAX);
        assert_eq!(one_cw(&mut dec), Some(EncoderDirection::Clockwise));
        assert_eq!(dec.position(), i32::MIN);
    }

    #[test]
    fn position_wraps_from_min_to_max_on_ccw_detent() {
        let mut dec = decoder();
        dec.set_position(i32::MIN);
        assert_eq!(one_ccw(&mut dec), Some(EncoderDirection::CounterClockwise));
        assert_eq!(dec.position(), i32::MAX);
    }

    #[test]
    fn half_step_config_counts_every_two_transitions() {
        let mut dec = QuadratureDecoder::new(true, true, 2);
        // With steps_per_detent=2, a half cycle should register.
        assert_eq!(dec.update(false, true), None); // 11→01: acc=1
        assert_eq!(dec.position(), 0);
        assert_eq!(dec.update(false, false), Some(EncoderDirection::Clockwise)); // 01→00: acc=2 → fires
        assert_eq!(dec.position(), 1);
    }

    #[test]
    #[should_panic(expected = "steps_per_detent must be greater than zero")]
    fn zero_steps_per_detent_panics() {
        let _ = QuadratureDecoder::new(false, false, 0);
    }

    #[test]
    fn max_steps_per_detent_accepted() {
        // The `i32` accumulator makes any non-zero `u8` valid — no upper bound.
        let mut dec = QuadratureDecoder::new(true, true, 255);
        // A single half-step never reaches a 255-step detent.
        assert_eq!(dec.update(false, true), None);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn sustained_rotation_never_overflows_accumulator() {
        // Degenerate/long-run input: keep turning one way for far more detents
        // than any real session. The `i32` accumulator resets to 0 every detent,
        // so it stays bounded by `steps_per_detent` (4) forever — it never
        // approaches any integer limit and never panics in a debug build. This
        // pins the no-overflow invariant so a future change to the accumulator
        // type or the reset-on-detent logic can't silently reintroduce the
        // former `i8`-era overflow bug.
        let mut dec = decoder();
        for i in 1..=100_000_i32 {
            assert_eq!(one_cw(&mut dec), Some(EncoderDirection::Clockwise));
            assert_eq!(dec.position(), i);
        }
    }

    #[test]
    fn sustained_reverse_rotation_never_overflows_accumulator() {
        // Symmetric counterpart to `sustained_rotation_never_overflows_accumulator`:
        // the same bounded-accumulator invariant must hold turning the other way,
        // so the no-overflow guarantee is pinned for both directions.
        let mut dec = decoder();
        for i in 1..=100_000_i32 {
            assert_eq!(one_ccw(&mut dec), Some(EncoderDirection::CounterClockwise));
            assert_eq!(dec.position(), -i);
        }
    }

    // --- skipped_count ---

    #[test]
    fn clean_cw_cycles_do_not_count_skips() {
        let mut dec = decoder();
        for _ in 0..3 {
            one_cw(&mut dec);
        }
        assert_eq!(dec.skipped_count(), 0);
    }

    #[test]
    fn clean_ccw_cycles_do_not_count_skips() {
        let mut dec = decoder();
        for _ in 0..3 {
            one_ccw(&mut dec);
        }
        assert_eq!(dec.skipped_count(), 0);
    }

    #[test]
    fn cw_cycle_with_missed_sample_counts_one_skip() {
        let mut dec = decoder();
        assert_eq!(dec.update(false, true), None); // 11→01
        assert_eq!(dec.update(true, false), None); // 01→10: 00 missed
        assert_eq!(dec.update(true, true), None); // 10→11: detent not reached
        assert_eq!(dec.skipped_count(), 1);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn ccw_cycle_with_missed_sample_counts_one_skip() {
        let mut dec = decoder();
        assert_eq!(dec.update(true, false), None); // 11→10
        assert_eq!(dec.update(false, true), None); // 10→01: 00 missed
        assert_eq!(dec.update(true, true), None); // 01→11: detent not reached
        assert_eq!(dec.skipped_count(), 1);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn every_two_bit_jump_counts_once() {
        // 00→11, 11→00, 01→10, 10→01
        let jumps = [
            ((false, false), (true, true)),
            ((true, true), (false, false)),
            ((false, true), (true, false)),
            ((true, false), (false, true)),
        ];
        for ((a0, b0), (a1, b1)) in jumps {
            let mut dec = QuadratureDecoder::new(a0, b0, 4);
            assert_eq!(dec.update(a1, b1), None);
            assert_eq!(dec.skipped_count(), 1);
        }
    }

    #[test]
    fn repeated_same_state_does_not_count_skips() {
        let mut dec = decoder();
        for _ in 0..10 {
            dec.update(true, true);
        }
        assert_eq!(dec.skipped_count(), 0);
    }

    #[test]
    fn reset_and_set_position_preserve_skipped_count() {
        let mut dec = decoder();
        dec.update(false, false); // 11→00: skip
        dec.reset();
        assert_eq!(dec.skipped_count(), 1);
        dec.set_position(7);
        assert_eq!(dec.skipped_count(), 1);
    }

    // --- edge_count ---

    #[test]
    fn edge_count_ignores_unchanged_samples() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        for _ in 0..5 {
            assert_eq!(dec.update(true, true), None);
        }
        assert_eq!(dec.edge_count(), 0);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn edge_count_counts_every_change_including_invalid_jumps() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        dec.update(false, true); // valid
        dec.update(true, false); // 01 -> 10: invalid jump
        dec.update(true, true); // valid
        assert_eq!(dec.edge_count(), 3);
        assert_eq!(dec.skipped_count(), 1);
    }

    #[test]
    fn edge_count_cw_and_ccw_detent_both_count_four() {
        let mut cw = QuadratureDecoder::new(true, true, 4);
        for (a, b) in [(false, true), (false, false), (true, false), (true, true)] {
            cw.update(a, b);
        }
        let mut ccw = QuadratureDecoder::new(true, true, 4);
        for (a, b) in [(true, false), (false, false), (false, true), (true, true)] {
            ccw.update(a, b);
        }
        assert_eq!(cw.position(), 1);
        assert_eq!(ccw.position(), -1);
        assert_eq!(cw.edge_count(), 4);
        assert_eq!(ccw.edge_count(), 4);
    }

    #[test]
    fn edge_count_update_return_values_unchanged_by_repeats() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        let mut got = None;
        for (a, b) in [
            (false, true),
            (false, true),
            (false, false),
            (true, false),
            (true, false),
            (true, true),
        ] {
            if let Some(d) = dec.update(a, b) {
                got = Some(d);
            }
        }
        assert_eq!(got, Some(EncoderDirection::Clockwise));
        assert_eq!(dec.edge_count(), 4);
    }

    #[test]
    fn edge_count_wraps_without_panicking() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        dec.edges = u32::MAX;
        dec.update(false, true);
        assert_eq!(dec.edge_count(), 0);
    }

    #[test]
    fn reset_and_set_position_preserve_edge_count() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        dec.update(false, true);
        dec.set_position(7);
        assert_eq!(dec.edge_count(), 1);
        dec.reset();
        assert_eq!(dec.edge_count(), 1);
    }

    #[test]
    fn skipped_count_wraps_without_panicking() {
        let mut dec = decoder();
        dec.skipped = u32::MAX;
        dec.update(false, false); // 11→00: skip
        assert_eq!(dec.skipped_count(), 0);
    }

    // --- QuadratureInput (hal adapter) ---

    #[cfg(feature = "hal")]
    mod hal_tests {
        use super::super::{EncoderDirection, QuadratureInput};
        use crate::mock::MockInputPin;

        fn enc() -> QuadratureInput<MockInputPin, MockInputPin> {
            QuadratureInput::new(
                MockInputPin::new(true),
                MockInputPin::new(true),
                true,
                true,
                4,
            )
        }

        fn drive_cw(
            enc: &mut QuadratureInput<MockInputPin, MockInputPin>,
        ) -> Option<EncoderDirection> {
            // CW: 11 → 01 → 00 → 10 → 11
            enc.pin_a_mut().set_low(); // A=0, B=1 → 01
            enc.update().unwrap();
            enc.pin_b_mut().set_low(); // A=0, B=0 → 00
            enc.update().unwrap();
            enc.pin_a_mut().set_high(); // A=1, B=0 → 10
            enc.update().unwrap();
            enc.pin_b_mut().set_high(); // A=1, B=1 → 11
            enc.update().unwrap()
        }

        fn drive_ccw(
            enc: &mut QuadratureInput<MockInputPin, MockInputPin>,
        ) -> Option<EncoderDirection> {
            // CCW: 11 → 10 → 00 → 01 → 11
            enc.pin_b_mut().set_low(); // A=1, B=0 → 10
            enc.update().unwrap();
            enc.pin_a_mut().set_low(); // A=0, B=0 → 00
            enc.update().unwrap();
            enc.pin_b_mut().set_high(); // A=0, B=1 → 01
            enc.update().unwrap();
            enc.pin_a_mut().set_high(); // A=1, B=1 → 11
            enc.update().unwrap()
        }

        #[test]
        fn hal_cw_one_detent() {
            let mut enc = enc();
            assert_eq!(drive_cw(&mut enc), Some(EncoderDirection::Clockwise));
            assert_eq!(enc.position(), 1);
        }

        #[test]
        fn hal_ccw_one_detent() {
            let mut enc = enc();
            assert_eq!(
                drive_ccw(&mut enc),
                Some(EncoderDirection::CounterClockwise)
            );
            assert_eq!(enc.position(), -1);
        }

        #[test]
        fn hal_cw_then_ccw_zero() {
            let mut enc = enc();
            drive_cw(&mut enc);
            drive_ccw(&mut enc);
            assert_eq!(enc.position(), 0);
        }

        #[test]
        fn hal_set_position() {
            let mut enc = enc();
            drive_cw(&mut enc);
            enc.set_position(10);
            assert_eq!(enc.position(), 10);
        }

        /// Drives the first three CW transitions: 11 → 01 → 00 → 10.
        fn drive_cw_partial(enc: &mut QuadratureInput<MockInputPin, MockInputPin>) {
            enc.pin_a_mut().set_low();
            enc.update().unwrap();
            enc.pin_b_mut().set_low();
            enc.update().unwrap();
            enc.pin_a_mut().set_high();
            enc.update().unwrap();
        }

        /// Drives the first three CCW transitions: 11 → 10 → 00 → 01.
        fn drive_ccw_partial(enc: &mut QuadratureInput<MockInputPin, MockInputPin>) {
            enc.pin_b_mut().set_low();
            enc.update().unwrap();
            enc.pin_a_mut().set_low();
            enc.update().unwrap();
            enc.pin_b_mut().set_high();
            enc.update().unwrap();
        }

        #[test]
        fn hal_set_position_mid_detent_discards_partial_progress() {
            let mut enc = enc();
            drive_cw_partial(&mut enc);
            enc.set_position(10);
            enc.pin_b_mut().set_high(); // 10→11
            assert_eq!(enc.update().unwrap(), None);
            assert_eq!(enc.position(), 10);

            let mut enc = self::enc();
            drive_ccw_partial(&mut enc);
            enc.set_position(10);
            enc.pin_a_mut().set_high(); // 01→11
            assert_eq!(enc.update().unwrap(), None);
            assert_eq!(enc.position(), 10);
        }

        #[test]
        fn hal_reset_mid_detent_discards_partial_progress() {
            let mut enc = enc();
            drive_cw_partial(&mut enc);
            enc.reset();
            enc.pin_b_mut().set_high(); // 10→11
            assert_eq!(enc.update().unwrap(), None);
            assert_eq!(enc.position(), 0);

            let mut enc = self::enc();
            drive_ccw_partial(&mut enc);
            enc.reset();
            enc.pin_a_mut().set_high(); // 01→11
            assert_eq!(enc.update().unwrap(), None);
            assert_eq!(enc.position(), 0);
        }

        #[test]
        fn hal_position_wraps_at_both_limits() {
            let mut enc = enc();
            enc.set_position(i32::MAX);
            assert_eq!(drive_cw(&mut enc), Some(EncoderDirection::Clockwise));
            assert_eq!(enc.position(), i32::MIN);
            assert_eq!(
                drive_ccw(&mut enc),
                Some(EncoderDirection::CounterClockwise)
            );
            assert_eq!(enc.position(), i32::MAX);
        }

        #[test]
        fn hal_reset() {
            let mut enc = enc();
            drive_cw(&mut enc);
            drive_cw(&mut enc);
            enc.reset();
            assert_eq!(enc.position(), 0);
        }

        #[test]
        fn try_from_pins_seeds_initial_state_from_hardware() {
            // Both pins rest high (state 11). Seeding from them means the
            // first CW cycle starts cleanly from the resting detent.
            let mut enc =
                QuadratureInput::try_from_pins(MockInputPin::new(true), MockInputPin::new(true), 4)
                    .unwrap();
            assert_eq!(drive_cw(&mut enc), Some(EncoderDirection::Clockwise));
            assert_eq!(enc.position(), 1);
        }

        #[test]
        fn hal_skipped_count_passes_through() {
            let mut enc = enc();
            // Both pins drop at once: 11→00 is a 2-bit jump.
            enc.pin_a_mut().set_low();
            enc.pin_b_mut().set_low();
            assert_eq!(enc.update().unwrap(), None);
            assert_eq!(enc.skipped_count(), 1);
        }

        #[test]
        fn pin_shared_ref_accessors_compile() {
            let enc = enc();
            let _ = enc.pin_a();
            let _ = enc.pin_b();
        }
    }

    mod encoder_trait {
        use super::super::*;

        fn tick<E: RotaryEncoder>(e: &mut E, now: u64) -> Option<ButtonEvent> {
            e.update(now)
        }

        #[test]
        fn noop_starts_at_zero() {
            assert_eq!(NoopRotaryEncoder::new().position(), 0);
            assert_eq!(NoopRotaryEncoder::default(), NoopRotaryEncoder::new());
        }

        #[test]
        fn noop_set_position_is_observable() {
            let mut e = NoopRotaryEncoder::new();
            e.set_position(-5);
            assert_eq!(e.position(), -5);
            e.set_position(i32::MIN);
            assert_eq!(e.position(), i32::MIN);
            e.set_position(i32::MAX);
            assert_eq!(e.position(), i32::MAX);
        }

        #[test]
        fn noop_reset_zeroes_position() {
            let mut e = NoopRotaryEncoder::new();
            e.set_position(42);
            e.reset();
            assert_eq!(e.position(), 0);
        }

        #[test]
        fn noop_update_never_emits() {
            let mut e = NoopRotaryEncoder::new();
            e.set_position(3);
            for now in [0, 1, 10_000, u64::MAX] {
                assert_eq!(e.update(now), None);
                assert_eq!(e.position(), 3);
            }
        }

        #[test]
        fn noop_button_never_pressed() {
            let mut e = NoopRotaryEncoder::new();
            assert!(!e.is_button_pressed());
            let _ = e.update(5);
            e.set_position(9);
            e.reset();
            assert!(!e.is_button_pressed());
        }

        #[test]
        fn trait_is_generic_usable() {
            let mut e = NoopRotaryEncoder::new();
            assert_eq!(tick(&mut e, 0), None);
            let d: &mut dyn RotaryEncoder = &mut e;
            assert_eq!(d.position(), 0);
        }

        #[test]
        fn noop_is_copy_and_const_new() {
            const E: NoopRotaryEncoder = NoopRotaryEncoder::new();
            let a = E;
            let b = a;
            assert_eq!(a, b);
        }

        #[test]
        fn default_reset_goes_through_set_position() {
            struct Rec {
                calls: [Option<i32>; 4],
                n: usize,
            }
            impl RotaryEncoder for Rec {
                fn update(&mut self, _: u64) -> Option<ButtonEvent> {
                    None
                }
                fn position(&self) -> i32 {
                    0
                }
                fn set_position(&mut self, p: i32) {
                    self.calls[self.n] = Some(p);
                    self.n += 1;
                }
                fn is_button_pressed(&self) -> bool {
                    false
                }
            }
            let mut r = Rec {
                calls: [None; 4],
                n: 0,
            };
            r.reset();
            assert_eq!(r.calls[0], Some(0));
            assert_eq!(r.n, 1);
        }
    }

    // Test-only oracle: the original lookup table the arithmetic decode replaced.
    /// Quadrature transition lookup table.
    ///
    /// Index: `(prev_state << 2) | curr_state` where `state = (A as u8) << 1 | B as u8`.
    ///
    /// Values: `+1` = one CW half-step, `-1` = one CCW half-step, `0` = no change
    /// (same state) or invalid transition (2-bit jump, treated as bounce/glitch).
    static QUAD_TABLE: [i8; 16] = [
        0,  // 00→00: no change
        -1, // 00→01: CCW
        1,  // 00→10: CW
        0,  // 00→11: invalid (2-bit jump)
        1,  // 01→00: CW
        0,  // 01→01: no change
        0,  // 01→10: invalid (2-bit jump)
        -1, // 01→11: CCW
        -1, // 10→00: CCW
        0,  // 10→01: invalid (2-bit jump)
        0,  // 10→10: no change
        1,  // 10→11: CW
        0,  // 11→00: invalid (2-bit jump)
        1,  // 11→01: CW
        -1, // 11→10: CCW
        0,  // 11→11: no change
    ];

    impl SeqMailbox {
        fn with_seq(n: u32) -> Self {
            let m = Self::new();
            m.req.store(n, Ordering::Relaxed);
            m.ack.store(n, Ordering::Relaxed);
            m
        }

        /// First half of `post`: leaves `req` odd.
        fn post_begin(&self) {
            let s = self.req.load(Ordering::Relaxed);
            self.req.store(s.wrapping_add(1), Ordering::Relaxed);
        }

        /// Second half of `post`, after `post_begin`.
        fn post_finish(&self, value: i32) {
            let s = self.req.load(Ordering::Relaxed);
            self.value.store(value, Ordering::Relaxed);
            self.req.store(s.wrapping_add(1), Ordering::Release);
        }
    }

    #[test]
    fn quad_step_matches_table_for_all_16_pairs() {
        for prev in 0u8..4 {
            for next in 0u8..4 {
                assert_eq!(
                    quad_step(prev, next),
                    i32::from(QUAD_TABLE[(prev << 2 | next) as usize]),
                    "prev={prev} next={next}"
                );
            }
        }
    }

    #[test]
    fn quad_step_covers_both_directions_and_invalid() {
        let (mut cw, mut ccw, mut zero, mut invalid) = (0, 0, 0, 0);
        for prev in 0u8..4 {
            for next in 0u8..4 {
                match quad_step(prev, next) {
                    1 => cw += 1,
                    -1 => ccw += 1,
                    0 => {
                        zero += 1;
                        if (prev ^ next) == 0b11 {
                            invalid += 1;
                        }
                    }
                    other => panic!("unexpected step {other}"),
                }
            }
        }
        assert_eq!((cw, ccw, zero, invalid), (4, 4, 8, 4));
    }

    /// Table-based reference decoder: the pre-arithmetic `update` body.
    struct RefDecoder {
        last: u8,
        acc: i32,
        detent: i32,
        position: i32,
        skipped: u32,
        edges: u32,
    }

    impl RefDecoder {
        fn update(&mut self, a: bool, b: bool) -> Option<EncoderDirection> {
            let state = (a as u8) << 1 | b as u8;
            self.edges = self.edges.wrapping_add(u32::from(self.last != state));
            self.skipped = self
                .skipped
                .wrapping_add(u32::from((self.last ^ state) == 0b11));
            let step = QUAD_TABLE[(self.last << 2 | state) as usize];
            self.last = state;
            self.acc += i32::from(step);
            if self.acc >= self.detent {
                self.position = self.position.wrapping_add(1);
                self.acc = 0;
                Some(EncoderDirection::Clockwise)
            } else if self.acc <= -self.detent {
                self.position = self.position.wrapping_sub(1);
                self.acc = 0;
                Some(EncoderDirection::CounterClockwise)
            } else {
                None
            }
        }
    }

    #[test]
    fn update_matches_table_oracle_over_sequences() {
        for steps in [1u8, 2, 4, 255] {
            let mut rng: u32 = 0x1234_5678 ^ u32::from(steps);
            let mut dec = QuadratureDecoder::new(true, true, steps);
            let mut reference = RefDecoder {
                last: 0b11,
                acc: 0,
                detent: i32::from(steps),
                position: 0,
                skipped: 0,
                edges: 0,
            };
            for _ in 0..10_000 {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let (a, b) = (rng & 1 == 1, rng & 2 == 2);
                assert_eq!(dec.update(a, b), reference.update(a, b));
                assert_eq!(dec.position(), reference.position);
                assert_eq!(dec.edge_count(), reference.edges);
                assert_eq!(dec.skipped_count(), reference.skipped);
            }
        }
    }

    #[test]
    fn update_never_overflows_accumulator_with_extreme_steps() {
        let mut dec = QuadratureDecoder::new(true, true, 255);
        // 400 CW half-steps: 11 -> 01 -> 00 -> 10 -> 11 repeated.
        for _ in 0..100 {
            for (a, b) in [(false, true), (false, false), (true, false), (true, true)] {
                dec.update(a, b);
            }
        }
        assert_eq!(dec.position(), 1);
    }

    #[test]
    fn resync_reseeds_levels_only() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        dec.update(false, true);
        dec.set_position(5);
        dec.resync(true, true);
        assert_eq!(
            (dec.edge_count(), dec.skipped_count(), dec.position()),
            (1, 0, 5)
        );
        dec.update(true, true);
        assert_eq!(dec.edge_count(), 1);
    }

    #[test]
    fn mailbox_post_then_consume_delivers_value_once() {
        let m = SeqMailbox::new();
        m.post(42);
        let mut got = None;
        assert!(m.consume(|v| got = Some(v)));
        assert_eq!(got, Some(42));
        assert!(!m.consume(|_| panic!("delivered twice")));
    }

    #[test]
    fn mailbox_pending_reflects_request_until_consumed() {
        let m = SeqMailbox::new();
        assert_eq!(m.pending(), None);
        m.post(7);
        assert_eq!(m.pending(), Some(7));
        assert!(m.consume(|_| {}));
        assert_eq!(m.pending(), None);
    }

    #[test]
    fn mailbox_two_posts_before_tick_last_wins() {
        let m = SeqMailbox::new();
        m.post(1);
        m.post(2);
        let mut calls = 0;
        let mut got = 0;
        assert!(m.consume(|v| {
            calls += 1;
            got = v;
        }));
        assert_eq!((calls, got), (1, 2));
        assert_eq!(m.pending(), None);
        assert!(!m.consume(|_| panic!("second delivery")));
    }

    #[test]
    fn mailbox_post_between_read_and_ack_stays_pending() {
        let m = SeqMailbox::new();
        m.post(1);
        assert!(m.consume(|_| m.post(2)));
        assert_eq!(m.pending(), Some(2));
        let mut got = None;
        assert!(m.consume(|v| got = Some(v)));
        assert_eq!(got, Some(2));
        assert_eq!(m.pending(), None);
    }

    #[test]
    fn mailbox_odd_sequence_is_skipped() {
        let m = SeqMailbox::new();
        m.post_begin();
        assert!(!m.consume(|_| panic!("applied a torn request")));
        assert_eq!(m.pending(), None);
        m.post_finish(9);
        let mut got = None;
        assert!(m.consume(|v| got = Some(v)));
        assert_eq!(got, Some(9));
    }

    #[test]
    fn mailbox_sequence_wraps() {
        let m = SeqMailbox::with_seq(u32::MAX - 1);
        for v in [1, 2, 3, 4] {
            m.post(v);
            assert_eq!(m.pending(), Some(v));
            let mut got = None;
            assert!(m.consume(|x| got = Some(x)));
            assert_eq!(got, Some(v));
            assert_eq!(m.pending(), None);
        }
    }

    #[test]
    fn set_position_handshake_via_mocked_isr_tick() {
        use core::cell::RefCell;
        let dec = RefCell::new(QuadratureDecoder::new(true, true, 4));
        let m = SeqMailbox::new();
        let mirror = AtomicI32::new(0);
        let tick = |a: bool, b: bool| {
            let mut d = dec.borrow_mut();
            m.consume(|v| {
                d.set_position(v);
                mirror.store(v, Ordering::Release);
            });
            d.update(a, b);
            mirror.store(d.position(), Ordering::Release);
        };
        let observed = || {
            m.pending()
                .unwrap_or_else(|| mirror.load(Ordering::Acquire))
        };

        m.post(100);
        assert_eq!(observed(), 100);
        // Partial detent first: the post must clear it.
        tick(false, true);
        assert_eq!(observed(), 100);
        assert_eq!(dec.borrow().position(), 100);
        // After set_position the accumulator is clear: a full detent is 4 more half-steps.
        tick(false, false);
        tick(true, false);
        assert_eq!(observed(), 100);
        tick(true, true);
        assert_eq!(observed(), 101);
        assert_eq!(dec.borrow().position(), 101);
    }

    #[test]
    fn reset_vs_concurrent_step() {
        let mut dec = QuadratureDecoder::new(true, true, 4);
        let m = SeqMailbox::new();
        dec.set_position(5);
        for (a, b) in [(false, true), (false, false), (true, false)] {
            dec.update(a, b);
        }
        m.post(0);
        m.consume(|v| dec.set_position(v));
        assert_eq!(dec.update(true, true), None);
        assert_eq!(dec.position(), 0);
    }

    #[test]
    fn mailbox_extremes() {
        let m = SeqMailbox::new();
        let mut dec = QuadratureDecoder::new(true, true, 4);
        for v in [i32::MIN, i32::MAX] {
            m.post(v);
            assert_eq!(m.pending(), Some(v));
            assert!(m.consume(|x| dec.set_position(x)));
            assert_eq!(dec.position(), v);
        }
        for (a, b) in [(false, true), (false, false), (true, false), (true, true)] {
            dec.update(a, b);
        }
        assert_eq!(dec.position(), i32::MIN);
    }

    #[test]
    fn mailbox_threaded_consumer_sees_only_posted_values() {
        use core::sync::atomic::AtomicBool;
        let m = SeqMailbox::new();
        let done = AtomicBool::new(false);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                for i in 1..=50_000i32 {
                    m.post(i * 7);
                }
                done.store(true, Ordering::Release);
            });
            let mut last = 0;
            loop {
                let finished = done.load(Ordering::Acquire);
                m.consume(|v| {
                    assert_eq!(v % 7, 0, "torn value {v}");
                    assert!(v >= last, "went backwards: {v} < {last}");
                    last = v;
                });
                if finished {
                    break;
                }
            }
            m.consume(|v| last = v);
            assert_eq!(last, 50_000 * 7);
        });
    }
}
