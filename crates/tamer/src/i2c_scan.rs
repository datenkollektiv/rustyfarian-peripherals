//! Scan an I2C bus for devices that acknowledge their address.
//!
//! The scanner works on any `embedded_hal::i2c::I2c` bus and needs only `core`.
//! It never allocates, and it knows nothing about a particular board.
//!
//! [`scan`](crate::i2c_scan::scan) probes each address of a range lazily and in ascending order.
//! [`probe`](crate::i2c_scan::probe) checks a single address.
//! [`name_of`](crate::i2c_scan::name_of) looks an address up in a label table that the caller supplies.
//!
//! A [`Probe::Write`](crate::i2c_scan::Probe::Write) sends the address with the write bit and no data, then stops, like Arduino's `endTransmission`.
//! A [`Probe::Read`](crate::i2c_scan::Probe::Read) reads one byte, for parts that acknowledge only reads.
//! A zero-length read is deliberately not offered.
//! esp-hal 1.2 skips it as a no-op, so it would report every address as present.
//!
//! Every no-acknowledge error means the address is absent, whatever source the HAL reports.
//! Some HALs report an estimated source, and others report `Unknown`.
//! Any other error is a bus fault; it is handed back with the address it occurred on.
//! An address above `0x7F` is not a 7-bit address, so it is reported absent and never reaches the bus.
//!
//! # Example
//!
//! ```
//! use tamer::i2c_scan::{scan, Presence, Probe};
//! use tamer::mock::{MockI2c, MockI2cError, Transaction};
//!
//! let script = [
//!     Transaction::Write { address: 0x32, bytes: &[] },
//!     Transaction::Error(MockI2cError::nack()),
//! ];
//! let mut bus = MockI2c::new(&script);
//!
//! let mut found = scan(&mut bus, 0x32..=0x33, Probe::default());
//! assert_eq!(found.next(), Some((0x32, Presence::Present)));
//! assert_eq!(found.next(), Some((0x33, Presence::Absent)));
//! assert_eq!(found.next(), None);
//! bus.done();
//! ```

use core::iter::FusedIterator;
use core::ops::RangeInclusive;
use embedded_hal::i2c::{Error, ErrorKind, I2c};

/// The highest 7-bit address.
const MAX_ADDRESS: u8 = 0x7F;

/// How to ask an address whether a device is there.
///
/// The enum is non-exhaustive, so further probes can be added without a breaking change.
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// Writes no data: START, address with the write bit, STOP.
    ///
    /// This is the default, and what Arduino's `endTransmission` does.
    #[default]
    Write,
    /// Reads one byte and discards it, for parts that acknowledge only reads.
    Read,
}

/// The outcome of probing one address.
///
/// This is the result of an address probe on a bus, and is a different type from the digital [`crate::presence::Presence`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence<E> {
    /// A device acknowledged the address.
    Present,
    /// Nothing acknowledged the address.
    Absent,
    /// The bus failed for a reason other than a missing acknowledge.
    Fault(E),
}

impl<E> Presence<E> {
    /// Returns `true` if a device acknowledged the address.
    #[must_use]
    pub const fn is_present(&self) -> bool {
        matches!(self, Self::Present)
    }
}

/// Probes one 7-bit `address` with the chosen `probe`.
///
/// An address above `0x7F` is not a 7-bit address, so nothing can acknowledge it: it gives [`Presence::Absent`] without touching the bus.
/// A no-acknowledge error of any source gives [`Presence::Absent`].
/// Any other error gives [`Presence::Fault`] with the bus error.
#[must_use]
pub fn probe<I: I2c>(i2c: &mut I, address: u8, probe: Probe) -> Presence<I::Error> {
    if address > MAX_ADDRESS {
        return Presence::Absent;
    }
    let result = match probe {
        Probe::Write => i2c.write(address, &[]),
        Probe::Read => i2c.read(address, &mut [0u8; 1]),
    };
    match result {
        Ok(()) => Presence::Present,
        Err(e) => match e.kind() {
            ErrorKind::NoAcknowledge(_) => Presence::Absent,
            _ => Presence::Fault(e),
        },
    }
}

/// Probes every address of `range` and yields each outcome.
///
/// The iterator is lazy: an address is probed when its item is requested, in ascending order.
/// A fault does not stop the scan; the next address is probed on the next call.
/// An address above `0x7F` in `range` yields [`Presence::Absent`] without touching the bus, as in [`probe`].
pub fn scan<I: I2c>(i2c: &mut I, range: RangeInclusive<u8>, probe: Probe) -> Scan<'_, I> {
    Scan { i2c, range, probe }
}

/// Iterator returned by [`scan`].
#[must_use = "iterators are lazy"]
pub struct Scan<'bus, I> {
    i2c: &'bus mut I,
    range: RangeInclusive<u8>,
    probe: Probe,
}

impl<I: I2c> Iterator for Scan<'_, I> {
    type Item = (u8, Presence<I::Error>);

    fn next(&mut self) -> Option<Self::Item> {
        let address = self.range.next()?;
        Some((address, probe(self.i2c, address, self.probe)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.range.size_hint()
    }
}

impl<I: I2c> FusedIterator for Scan<'_, I> {}

/// Looks `address` up in a table of `(address, label)` pairs.
///
/// Returns the label of the first matching entry, or `None` if there is none.
#[must_use]
pub fn name_of<'t>(table: &'t [(u8, &'t str)], address: u8) -> Option<&'t str> {
    table
        .iter()
        .find(|(a, _)| *a == address)
        .map(|&(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockI2c, MockI2cError, Transaction};
    use embedded_hal::i2c::NoAcknowledgeSource;

    fn nack(source: NoAcknowledgeSource) -> Transaction<'static> {
        Transaction::Error(MockI2cError::new(ErrorKind::NoAcknowledge(source)))
    }

    #[test]
    fn write_probe_ack_is_present() {
        let script = [Transaction::Write {
            address: 0x32,
            bytes: &[],
        }];
        let mut bus = MockI2c::new(&script);
        let found = probe(&mut bus, 0x32, Probe::Write);
        assert_eq!(found, Presence::Present);
        assert!(found.is_present());
        bus.done();
    }

    #[test]
    fn read_probe_ack_is_present() {
        let script = [Transaction::Read {
            address: 0x3C,
            response: &[0],
        }];
        let mut bus = MockI2c::new(&script);
        assert_eq!(probe(&mut bus, 0x3C, Probe::Read), Presence::Present);
        bus.done();
    }

    #[test]
    fn nack_of_any_source_is_absent() {
        for source in [
            NoAcknowledgeSource::Unknown,
            NoAcknowledgeSource::Address,
            NoAcknowledgeSource::Data,
        ] {
            let script = [nack(source)];
            let mut bus = MockI2c::new(&script);
            let found = probe(&mut bus, 0x10, Probe::Write);
            assert_eq!(found, Presence::Absent);
            assert!(!found.is_present());
            bus.done();
        }
    }

    #[test]
    fn bus_fault_is_a_fault() {
        let script = [Transaction::Error(MockI2cError::bus())];
        let mut bus = MockI2c::new(&script);
        assert_eq!(
            probe(&mut bus, 0x10, Probe::Write),
            Presence::Fault(MockI2cError::bus())
        );
        bus.done();
    }

    #[test]
    fn arbitration_loss_is_a_fault() {
        let error = MockI2cError::new(ErrorKind::ArbitrationLoss);
        let script = [Transaction::Error(error)];
        let mut bus = MockI2c::new(&script);
        let found = probe(&mut bus, 0x10, Probe::Write);
        assert_eq!(found, Presence::Fault(error));
        assert!(!found.is_present());
        bus.done();
    }

    #[test]
    fn default_probe_is_write() {
        assert_eq!(Probe::default(), Probe::Write);
    }

    #[test]
    fn scan_visits_the_range_in_order() {
        let script = [
            Transaction::Write {
                address: 0x31,
                bytes: &[],
            },
            Transaction::Write {
                address: 0x32,
                bytes: &[],
            },
            nack(NoAcknowledgeSource::Address),
        ];
        let mut bus = MockI2c::new(&script);
        let mut found = scan(&mut bus, 0x31..=0x33, Probe::Write);
        assert_eq!(found.size_hint(), (3, Some(3)));
        assert_eq!(found.next(), Some((0x31, Presence::Present)));
        assert_eq!(found.next(), Some((0x32, Presence::Present)));
        assert_eq!(found.next(), Some((0x33, Presence::Absent)));
        assert_eq!(found.next(), None);
        assert_eq!(found.next(), None);
        bus.done();
    }

    #[test]
    fn scan_continues_after_a_fault() {
        let script = [
            Transaction::Error(MockI2cError::bus()),
            Transaction::Write {
                address: 0x21,
                bytes: &[],
            },
        ];
        let mut bus = MockI2c::new(&script);
        let mut found = scan(&mut bus, 0x20..=0x21, Probe::Write);
        assert_eq!(
            found.next(),
            Some((0x20, Presence::Fault(MockI2cError::bus())))
        );
        assert_eq!(found.next(), Some((0x21, Presence::Present)));
        assert_eq!(found.next(), None);
        bus.done();
    }

    #[test]
    fn empty_range_makes_no_traffic() {
        let mut bus = MockI2c::new(&[]);
        let (first, last) = (0x20, 0x1F);
        assert_eq!(scan(&mut bus, first..=last, Probe::Write).count(), 0);
        bus.done();
    }

    #[test]
    fn address_above_7_bits_is_absent_without_traffic() {
        let mut bus = MockI2c::new(&[]);
        for address in [0x80, 0xB2, 0xFF] {
            for kind in [Probe::Write, Probe::Read] {
                assert_eq!(probe(&mut bus, address, kind), Presence::Absent);
            }
        }
        bus.done();
    }

    #[test]
    fn scan_across_0x7f_leaves_the_bus_alone_after_it() {
        let script = [Transaction::Write {
            address: 0x7F,
            bytes: &[],
        }];
        let mut bus = MockI2c::new(&script);
        let mut found = scan(&mut bus, 0x7F..=0x81, Probe::Write);
        assert_eq!(found.size_hint(), (3, Some(3)));
        assert_eq!(found.next(), Some((0x7F, Presence::Present)));
        assert_eq!(found.next(), Some((0x80, Presence::Absent)));
        assert_eq!(found.next(), Some((0x81, Presence::Absent)));
        assert_eq!(found.next(), None);
        bus.done();
    }

    #[test]
    fn name_of_hit_miss_and_empty() {
        let table = [(0x32, "clock"), (0x3C, "display")];
        assert_eq!(name_of(&table, 0x3C), Some("display"));
        assert_eq!(name_of(&table, 0x50), None);
        assert_eq!(name_of(&[], 0x32), None);
    }
}
