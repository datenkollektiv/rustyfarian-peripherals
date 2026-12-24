//! Byte-wise line accumulator for a serial console.

/// Accumulates bytes into lines of at most `N` bytes, without allocating.
///
/// A line ends at `b'\r'`, `b'\n'` or `b"\r\n"`; the `b'\n'` of a `b"\r\n"` pair is swallowed, so each ending counts once.
/// espflash's interactive monitor sends a bare `b'\r'` for Enter, other terminals send `b'\n'` or `b"\r\n"`.
/// A line longer than `N` bytes is discarded up to the next line ending and never reported.
///
/// ```
/// use tamer::line::LineBuffer;
///
/// let mut buf = LineBuffer::<16>::new();
/// assert!(!buf.push(b'h'));
/// assert!(!buf.push(b'i'));
/// assert!(buf.push(b'\n'));
/// assert_eq!(buf.line(), Some("hi"));
/// ```
#[derive(Debug, Clone)]
pub struct LineBuffer<const N: usize> {
    buf: [u8; N],
    len: usize,
    done: bool,
    overflow: bool,
    after_cr: bool,
}

impl<const N: usize> LineBuffer<N> {
    /// Creates an empty buffer.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
            done: false,
            overflow: false,
            after_cr: false,
        }
    }

    /// Feeds one byte; returns `true` when this byte completed a line.
    ///
    /// After a completed line, the next push starts a fresh line.
    pub fn push(&mut self, byte: u8) -> bool {
        if self.done {
            self.done = false;
            self.len = 0;
        }
        let after_cr = core::mem::replace(&mut self.after_cr, byte == b'\r');
        match byte {
            b'\n' if after_cr => false,
            b'\r' | b'\n' => {
                if self.overflow {
                    self.overflow = false;
                    self.len = 0;
                    false
                } else {
                    self.done = true;
                    true
                }
            }
            _ if self.overflow => false,
            _ => {
                if let Some(slot) = self.buf.get_mut(self.len) {
                    *slot = byte;
                    self.len += 1;
                } else {
                    self.overflow = true;
                }
                false
            }
        }
    }

    /// The completed line, without its line ending.
    ///
    /// Returns `None` if the last push did not complete a line, or the line is not valid UTF-8.
    #[must_use]
    pub fn line(&self) -> Option<&str> {
        if !self.done {
            return None;
        }
        self.buf
            .get(..self.len)
            .and_then(|bytes| core::str::from_utf8(bytes).ok())
    }
}

impl<const N: usize> Default for LineBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed<const N: usize>(buf: &mut LineBuffer<N>, bytes: &[u8]) -> bool {
        let mut done = false;
        for &b in bytes {
            done = buf.push(b);
        }
        done
    }

    #[test]
    fn line_split_across_pushes() {
        let mut b = LineBuffer::<16>::new();
        assert!(!feed(&mut b, b"ab"));
        assert_eq!(b.line(), None);
        assert!(!feed(&mut b, b"c"));
        assert!(feed(&mut b, b"\n"));
        assert_eq!(b.line(), Some("abc"));
    }

    #[test]
    fn bare_cr_ends_a_line() {
        let mut b = LineBuffer::<32>::new();
        assert!(feed(&mut b, b"14:30:00 09.12.26\r"));
        assert_eq!(b.line(), Some("14:30:00 09.12.26"));
    }

    #[test]
    fn crlf_ends_a_line_once() {
        let mut b = LineBuffer::<16>::new();
        assert!(feed(&mut b, b"abc\r"));
        assert_eq!(b.line(), Some("abc"));
        assert!(!b.push(b'\n'));
        assert_eq!(b.line(), None);
        assert!(feed(&mut b, b"g\r"));
        assert_eq!(b.line(), Some("g"));
    }

    #[test]
    fn crlf_then_next_line() {
        let mut b = LineBuffer::<16>::new();
        let mut lines = 0;
        for &byte in b"one\r\ntwo\r\n" {
            if b.push(byte) {
                lines += 1;
                assert!(matches!(b.line(), Some("one" | "two")));
            }
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn two_crs_give_an_empty_second_line() {
        let mut b = LineBuffer::<16>::new();
        assert!(feed(&mut b, b"a\r"));
        assert!(b.push(b'\r'));
        assert_eq!(b.line(), Some(""));
    }

    #[test]
    fn lf_after_lf_is_an_empty_line() {
        let mut b = LineBuffer::<16>::new();
        assert!(feed(&mut b, b"a\n"));
        assert!(b.push(b'\n'));
        assert_eq!(b.line(), Some(""));
    }

    #[test]
    fn overflow_recovers_at_cr() {
        let mut b = LineBuffer::<4>::new();
        assert!(!feed(&mut b, b"abcdef\r"));
        assert!(!b.push(b'\n'));
        assert!(feed(&mut b, b"ok\r"));
        assert_eq!(b.line(), Some("ok"));
    }

    #[test]
    fn empty_line() {
        let mut b = LineBuffer::<16>::new();
        assert!(b.push(b'\n'));
        assert_eq!(b.line(), Some(""));
    }

    #[test]
    fn overflow_drops_line_and_recovers() {
        let mut b = LineBuffer::<4>::new();
        assert!(!feed(&mut b, b"abcdef"));
        assert!(!b.push(b'\n'));
        assert_eq!(b.line(), None);
        assert!(feed(&mut b, b"ok\n"));
        assert_eq!(b.line(), Some("ok"));
    }

    #[test]
    fn exactly_full_line_is_kept() {
        let mut b = LineBuffer::<4>::new();
        assert!(feed(&mut b, b"abcd\n"));
        assert_eq!(b.line(), Some("abcd"));
    }

    #[test]
    fn non_utf8_gives_none() {
        let mut b = LineBuffer::<8>::new();
        assert!(feed(&mut b, &[0xff, 0xfe, b'\n']));
        assert_eq!(b.line(), None);
    }

    #[test]
    fn resets_after_returned_line() {
        let mut b = LineBuffer::<8>::new();
        assert!(feed(&mut b, b"one\n"));
        assert!(!b.push(b't'));
        assert_eq!(b.line(), None);
        assert!(feed(&mut b, b"wo\n"));
        assert_eq!(b.line(), Some("two"));
    }

    #[test]
    fn zero_capacity_discards_everything() {
        let mut b = LineBuffer::<0>::default();
        assert!(!feed(&mut b, b"x\n"));
        assert!(b.push(b'\n'));
        assert_eq!(b.line(), Some(""));
    }
}
