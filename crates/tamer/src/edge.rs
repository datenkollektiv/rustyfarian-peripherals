//! Edge latch: turns an ISR edge counter into "fired since last call".

/// Turns a monotonically wrapping ISR edge count into "fired since last call".
///
/// The ISR only increments a counter; the main loop owns an `EdgeLatch` and feeds it the counter value.
///
/// Unlike [`crate::latch::OnceLatch`], which reports a persistent condition once, this watches a wrapping counter that an ISR increments.
/// Unlike [`crate::debounce::EdgeDetector`], which finds edges in a sampled level, it sees edges the ISR already counted.
#[derive(Debug, Clone, Copy)]
pub struct EdgeLatch {
    seen: u32,
    pending: bool,
}

impl EdgeLatch {
    /// Starts a latch at the counter value `count_now`; earlier edges are ignored.
    ///
    /// `asserted_at_arm` is true when the line was already active while arming, which leaves no edge to count.
    /// The first [`take`](Self::take) then reports once.
    #[must_use]
    pub const fn new(count_now: u32, asserted_at_arm: bool) -> Self {
        Self {
            seen: count_now,
            pending: asserted_at_arm,
        }
    }

    /// True once if the counter moved since the last call, or if the line was asserted at arm time.
    #[must_use]
    pub fn take(&mut self, count: u32) -> bool {
        let fired = count != self.seen || self.pending;
        self.seen = count;
        self.pending = false;
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_change_is_false() {
        let mut latch = EdgeLatch::new(0, false);
        assert!(!latch.take(0));
        assert!(!latch.take(0));
    }

    #[test]
    fn one_edge_fires_once() {
        let mut latch = EdgeLatch::new(0, false);
        assert!(latch.take(1));
        assert!(!latch.take(1));
    }

    #[test]
    fn several_edges_collapse_to_one() {
        let mut latch = EdgeLatch::new(0, false);
        assert!(latch.take(3));
        assert!(!latch.take(3));
    }

    #[test]
    fn wrap_around_counts() {
        let mut latch = EdgeLatch::new(u32::MAX, false);
        assert!(latch.take(0));
        assert!(!latch.take(0));
    }

    #[test]
    fn asserted_at_arm_fires_once() {
        let mut latch = EdgeLatch::new(0, true);
        assert!(latch.take(0));
        assert!(!latch.take(0));
    }

    #[test]
    fn edge_and_asserted_fire_once() {
        let mut latch = EdgeLatch::new(0, true);
        assert!(latch.take(1));
        assert!(!latch.take(1));
    }

    #[test]
    fn history_before_arming_is_ignored() {
        let mut latch = EdgeLatch::new(7, false);
        assert!(!latch.take(7));
        assert!(latch.take(8));
    }
}
