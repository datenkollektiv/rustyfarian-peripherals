//! ROHM BH1750FVI ambient-light sensor opcodes and fixed-point lux conversion.
//!
//! Provides platform-independent types and functions for the BH1750 digital
//! light sensor over I2C. The pure part interprets the datasheet's opcode set
//! and count-to-lux rule: it imports no I2C, HAL, or chip crate and uses no
//! floating point. Results are fixed point:
//! [`Reading::decilux`](crate::bh1750::Reading::decilux) in tenths of a lux
//! and [`Reading::lux`](crate::bh1750::Reading::lux) in whole lux, both
//! rounded to nearest.
//!
//! With the `hal` feature, `Bh1750` adds a blocking driver generic over
//! `embedded_hal::i2c::I2c` and, for the one-time mode only,
//! `embedded_hal::delay::DelayNs` (see ADR-009), so the same code runs on
//! esp-hal and esp-idf-hal.
//!
//! This module is device-specific by design: the opcodes, timings and the
//! 1.2 counts-per-lux factor are fixed BH1750FVI datasheet facts (rev D), not
//! a generic light-sensor abstraction. The measurement-time register (MTreg,
//! the sensitivity adjustment for a sensor behind a window) is out of scope.
//!
//! # Protocol
//!
//! The sensor listens on [`I2C_ADDR`](crate::bh1750::I2C_ADDR) (`0x23`) with
//! the ADDR pin low or open, or [`I2C_ADDR_ALT`](crate::bh1750::I2C_ADDR_ALT)
//! (`0x5C`) with it high.
//! Every command is one opcode byte; there are no registers.
//! A result is a plain two-byte read, most significant byte first, with no
//! checksum.
//! In a continuous mode the sensor keeps converting and a read returns the
//! latest finished count; in a one-time mode it powers down after one
//! conversion.
//! A read before the first conversion finished returns `0`.
//!
//! # Example
//!
//! ```
//! use tamer::bh1750::{Reading, Resolution};
//!
//! // 0x8390 counts at 1 lx resolution: 33680 / 1.2 = 28066.7 lx.
//! let r = Reading::from_bytes([0x83, 0x90], Resolution::High);
//! assert_eq!(r.decilux(), 280_667);
//! assert_eq!(r.lux(), 28_067);
//! ```

#[cfg(feature = "hal")]
use embedded_hal::delay::DelayNs;
#[cfg(feature = "hal")]
use embedded_hal::i2c::{ErrorKind, I2c};

// ─── Protocol constants ─────────────────────────────────────────────────────

/// Default I2C address (ADDR pin low or open).
pub const I2C_ADDR: u8 = 0x23;

/// Alternate I2C address (ADDR pin high).
pub const I2C_ADDR_ALT: u8 = 0x5C;

/// Opcode: power down (no active state).
pub const OP_POWER_DOWN: u8 = 0x00;

/// Opcode: power on, waiting for a measurement command.
pub const OP_POWER_ON: u8 = 0x01;

/// Opcode: reset the data register; accepted only while powered on.
/// Shipped as data; the driver has no reset method in v1.
pub const OP_RESET: u8 = 0x07;

// ─── Resolution ─────────────────────────────────────────────────────────────

/// Measurement resolution mode (datasheet "Instruction Set Architecture").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Resolution {
    /// H-resolution mode: 1 lx resolution (1.2 counts per lux), so full
    /// scale works out to 54612 lx.
    #[default]
    High,
    /// H-resolution mode 2: 0.5 lx resolution (2.4 counts per lux), so full
    /// scale works out to 27306 lx.
    High2,
    /// L-resolution mode: 4 lx resolution (1.2 counts per lux), fast.
    Low,
}

impl Resolution {
    /// Opcode that starts continuous measurement in this mode.
    #[must_use]
    pub const fn continuous_opcode(self) -> u8 {
        match self {
            Self::High => 0x10,
            Self::High2 => 0x11,
            Self::Low => 0x13,
        }
    }

    /// Opcode that starts one measurement in this mode, after which the
    /// sensor powers down.
    #[must_use]
    pub const fn one_time_opcode(self) -> u8 {
        match self {
            Self::High => 0x20,
            Self::High2 => 0x21,
            Self::Low => 0x23,
        }
    }

    /// Longest time one conversion takes, in milliseconds.
    ///
    /// Datasheet maxima: 180 ms for both H modes (120 ms typical) and 24 ms
    /// for L mode (16 ms typical).
    #[must_use]
    pub const fn max_duration_ms(self) -> u32 {
        match self {
            Self::High | Self::High2 => 180,
            Self::Low => 24,
        }
    }

    /// Divisor that turns `count * 100` into decilux: 1.2 counts per lux,
    /// halved again in H-resolution mode 2.
    const fn decilux_divisor(self) -> u32 {
        match self {
            Self::High | Self::Low => 12,
            Self::High2 => 24,
        }
    }
}

// ─── Reading ────────────────────────────────────────────────────────────────

/// One raw count together with the mode it was taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reading {
    raw: u16,
    resolution: Resolution,
}

impl Reading {
    /// Builds a reading from the two result bytes, most significant first.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 2], resolution: Resolution) -> Self {
        Self {
            raw: u16::from_be_bytes(bytes),
            resolution,
        }
    }

    /// The raw 16-bit count.
    #[must_use]
    pub const fn raw(&self) -> u16 {
        self.raw
    }

    /// The mode the count was taken in.
    #[must_use]
    pub const fn resolution(&self) -> Resolution {
        self.resolution
    }

    /// Illuminance in tenths of a lux, rounded to nearest.
    ///
    /// `count / 1.2` in the H and L modes and `count / 2.4` in H mode 2, at
    /// the default measurement time.
    #[must_use]
    pub const fn decilux(&self) -> u32 {
        let divisor = self.resolution.decilux_divisor();
        (self.raw as u32 * 100 + divisor / 2) / divisor
    }

    /// Illuminance in whole lux, rounded to nearest.
    #[must_use]
    pub const fn lux(&self) -> u32 {
        (self.decilux() + 5) / 10
    }

    /// Returns `true` if the count is at full scale, so the light is at or
    /// above the mode's range.
    #[must_use]
    pub const fn is_saturated(&self) -> bool {
        self.raw == u16::MAX
    }
}

// ─── Error ──────────────────────────────────────────────────────────────────

/// Error returned by the [`Bh1750`] driver.
///
/// `E` is the HAL's own I2C error type, kept intact in [`Bus`](Self::Bus) so
/// callers can inspect it. There is deliberately no `From<E>` impl: map bus
/// errors explicitly with `Error::Bus` to keep `?` conversions unambiguous.
#[cfg(feature = "hal")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error<E> {
    /// The I2C bus reported an error.
    Bus(E),
    /// [`Bh1750::read`] was called with no continuous measurement running.
    ///
    /// Call [`Bh1750::start_continuous`] first; no bus traffic occurred.
    NotStarted,
}

#[cfg(feature = "hal")]
impl<E: embedded_hal::i2c::Error> Error<E> {
    /// Returns `true` if this is a bus error of kind
    /// [`ErrorKind::NoAcknowledge`].
    ///
    /// This is the portable way to tell "no device answered" (absent, miswired,
    /// or wrong address) from a genuine bus fault: esp-hal maps
    /// `AcknowledgeCheckFailed` and esp-idf-hal maps `ESP_FAIL` to
    /// `NoAcknowledge`.
    #[must_use]
    pub fn is_nack(&self) -> bool {
        match self {
            Self::Bus(e) => matches!(e.kind(), ErrorKind::NoAcknowledge(_)),
            Self::NotStarted => false,
        }
    }
}

#[cfg(feature = "hal")]
impl<E: core::fmt::Debug> core::fmt::Display for Error<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Bus(e) => write!(f, "I2C bus error: {e:?}"),
            Self::NotStarted => f.write_str("no continuous measurement running"),
        }
    }
}

// ─── Bh1750 driver ──────────────────────────────────────────────────────────

/// Blocking BH1750 driver over an `embedded_hal` I2C bus.
///
/// The driver owns the bus; hand it back with [`release`](Self::release).
/// On a bus shared with other devices, pass an `embedded-hal-bus` device
/// (ADR-009).
///
/// Two ways to measure:
///
/// - [`start_continuous`](Self::start_continuous) once, then
///   [`read`](Self::read) whenever a value is wanted. Neither call waits, so
///   this suits a tick loop; the first value is ready
///   [`Resolution::max_duration_ms`] after the start.
/// - [`measure`](Self::measure) for one reading: it waits out the conversion
///   in `DelayNs`, and the sensor powers down afterwards.
///
/// ```
/// use tamer::bh1750::{self, Bh1750, Resolution};
/// use tamer::mock::{MockI2c, Transaction};
///
/// let script = [
///     Transaction::Write { address: bh1750::I2C_ADDR, bytes: &[0x10] },
///     Transaction::Read { address: bh1750::I2C_ADDR, response: &[0x00, 0x78] },
/// ];
/// let mut light = Bh1750::new(MockI2c::new(&script), bh1750::I2C_ADDR);
/// light.start_continuous(Resolution::High).unwrap();
/// assert_eq!(light.read().unwrap().lux(), 100);
/// light.release().done();
/// ```
#[cfg(feature = "hal")]
#[derive(Debug)]
pub struct Bh1750<I2C> {
    i2c: I2C,
    address: u8,
    continuous: Option<Resolution>,
}

#[cfg(feature = "hal")]
impl<I2C> Bh1750<I2C> {
    /// Creates a driver on `i2c` for the device at `address`.
    ///
    /// Pass [`I2C_ADDR`] or [`I2C_ADDR_ALT`] (ADDR high). No bus traffic
    /// occurs until the first command.
    #[must_use]
    pub const fn new(i2c: I2C, address: u8) -> Self {
        Self {
            i2c,
            address,
            continuous: None,
        }
    }

    /// Consumes the driver and returns the I2C bus.
    #[must_use]
    pub fn release(self) -> I2C {
        self.i2c
    }
}

#[cfg(feature = "hal")]
impl<I2C: I2c> Bh1750<I2C> {
    fn command(&mut self, opcode: u8) -> Result<(), Error<I2C::Error>> {
        self.i2c.write(self.address, &[opcode]).map_err(Error::Bus)
    }

    fn read_count(&mut self, resolution: Resolution) -> Result<Reading, Error<I2C::Error>> {
        let mut bytes = [0u8; 2];
        self.i2c
            .read(self.address, &mut bytes)
            .map_err(Error::Bus)?;
        Ok(Reading::from_bytes(bytes, resolution))
    }

    /// Starts continuous measurement in `resolution`.
    ///
    /// A measurement opcode also powers the sensor on, so this is the only
    /// write. A missing or miswired sensor surfaces here as a NACK; see
    /// [`Error::is_nack`].
    /// On failure the driver counts as not started.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails.
    pub fn start_continuous(&mut self, resolution: Resolution) -> Result<(), Error<I2C::Error>> {
        self.continuous = None;
        self.command(resolution.continuous_opcode())?;
        self.continuous = Some(resolution);
        Ok(())
    }

    /// Reads the latest count of the running continuous measurement.
    ///
    /// Does not wait: a read within [`Resolution::max_duration_ms`] of the
    /// start may return the previous count, or `0` right after power-up.
    /// A sensor that lost power since the start (a re-plugged module) comes
    /// back powered down; what it answers then is unverified (probably `0`),
    /// and the driver cannot see it, so call [`start_continuous`](Self::start_continuous)
    /// again after a re-attach.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotStarted`], without touching the bus, if no
    /// continuous measurement is running, or [`Error::Bus`] if the transfer
    /// fails.
    pub fn read(&mut self) -> Result<Reading, Error<I2C::Error>> {
        let resolution = self.continuous.ok_or(Error::NotStarted)?;
        self.read_count(resolution)
    }

    /// Takes one measurement: start, wait [`Resolution::max_duration_ms`],
    /// read.
    ///
    /// The sensor powers down by itself afterwards, so a running continuous
    /// measurement ends here.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails.
    pub fn measure<D: DelayNs>(
        &mut self,
        delay: &mut D,
        resolution: Resolution,
    ) -> Result<Reading, Error<I2C::Error>> {
        self.continuous = None;
        self.command(resolution.one_time_opcode())?;
        delay.delay_ms(resolution.max_duration_ms());
        self.read_count(resolution)
    }

    /// Powers the sensor down (about 1 µA) and ends a continuous measurement.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails; the driver counts as not
    /// started either way.
    pub fn power_down(&mut self) -> Result<(), Error<I2C::Error>> {
        self.continuous = None;
        self.command(OP_POWER_DOWN)
    }
}

// ─── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opcodes_match_the_datasheet() {
        assert_eq!(Resolution::High.continuous_opcode(), 0x10);
        assert_eq!(Resolution::High2.continuous_opcode(), 0x11);
        assert_eq!(Resolution::Low.continuous_opcode(), 0x13);
        assert_eq!(Resolution::High.one_time_opcode(), 0x20);
        assert_eq!(Resolution::High2.one_time_opcode(), 0x21);
        assert_eq!(Resolution::Low.one_time_opcode(), 0x23);
    }

    #[test]
    fn durations_are_the_datasheet_maxima() {
        assert_eq!(Resolution::High.max_duration_ms(), 180);
        assert_eq!(Resolution::High2.max_duration_ms(), 180);
        assert_eq!(Resolution::Low.max_duration_ms(), 24);
    }

    #[test]
    fn default_resolution_is_high() {
        assert_eq!(Resolution::default(), Resolution::High);
    }

    #[test]
    fn datasheet_examples_convert() {
        // Datasheet: 0x8390 -> 28067 lx; 0x0190 -> 333 lx.
        assert_eq!(
            Reading::from_bytes([0x83, 0x90], Resolution::High).lux(),
            28_067
        );
        assert_eq!(
            Reading::from_bytes([0x01, 0x90], Resolution::High).lux(),
            333
        );
    }

    #[test]
    fn range_endpoints() {
        let dark = Reading::from_bytes([0x00, 0x00], Resolution::High);
        assert_eq!(dark.decilux(), 0);
        assert_eq!(dark.lux(), 0);
        assert!(!dark.is_saturated());

        let full = Reading::from_bytes([0xFF, 0xFF], Resolution::High);
        assert_eq!(full.raw(), 65_535);
        assert_eq!(full.decilux(), 546_125);
        assert_eq!(full.lux(), 54_613);
        assert!(full.is_saturated());
    }

    #[test]
    fn high2_halves_the_scale() {
        let r = Reading::from_bytes([0xFF, 0xFF], Resolution::High2);
        assert_eq!(r.decilux(), 273_063);
        assert_eq!(r.resolution(), Resolution::High2);
        // 12 counts are 5.0 lx in mode 2 and 10.0 lx in mode 1.
        assert_eq!(
            Reading::from_bytes([0, 12], Resolution::High2).decilux(),
            50
        );
        assert_eq!(
            Reading::from_bytes([0, 12], Resolution::High).decilux(),
            100
        );
    }

    #[test]
    fn low_uses_the_high_factor() {
        assert_eq!(Reading::from_bytes([0, 12], Resolution::Low).decilux(), 100);
    }

    #[test]
    fn decilux_rounds_to_nearest() {
        // 1 count = 0.8333 lx -> 8 dlx; 2 counts = 1.6667 lx -> 17 dlx.
        assert_eq!(Reading::from_bytes([0, 1], Resolution::High).decilux(), 8);
        assert_eq!(Reading::from_bytes([0, 2], Resolution::High).decilux(), 17);
        // 3 counts = 2.5 lx exactly.
        assert_eq!(Reading::from_bytes([0, 3], Resolution::High).decilux(), 25);
        assert_eq!(Reading::from_bytes([0, 3], Resolution::High).lux(), 3);
    }

    #[test]
    fn decilux_is_monotonic_over_the_whole_range() {
        for resolution in [Resolution::High, Resolution::High2, Resolution::Low] {
            let mut last = 0;
            for raw in 0..=u16::MAX {
                let d = Reading::from_bytes(raw.to_be_bytes(), resolution).decilux();
                assert!(d >= last);
                last = d;
            }
        }
    }

    #[cfg(feature = "hal")]
    mod driver {
        use super::*;
        use crate::mock::{MockI2c, MockI2cError, Transaction};
        use embedded_hal::delay::DelayNs;

        const A: u8 = I2C_ADDR;

        /// Sums every requested wait, so a test can assert the conversion time.
        #[derive(Default)]
        struct CountingDelay {
            total_ns: u64,
        }

        impl DelayNs for CountingDelay {
            fn delay_ns(&mut self, ns: u32) {
                self.total_ns += u64::from(ns);
            }
        }

        #[test]
        fn read_before_start_touches_no_bus() {
            let mut light = Bh1750::new(MockI2c::new(&[]), A);
            assert_eq!(light.read(), Err(Error::NotStarted));
            assert!(!light.read().unwrap_err().is_nack());
            light.release().done();
        }

        #[test]
        fn continuous_start_then_two_reads() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[0x10],
                },
                Transaction::Read {
                    address: A,
                    response: &[0x00, 0x78],
                },
                Transaction::Read {
                    address: A,
                    response: &[0x01, 0x90],
                },
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            light.start_continuous(Resolution::High).unwrap();
            assert_eq!(light.read().unwrap().lux(), 100);
            assert_eq!(light.read().unwrap().lux(), 333);
            light.release().done();
        }

        #[test]
        fn continuous_read_carries_the_started_resolution() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[0x11],
                },
                Transaction::Read {
                    address: A,
                    response: &[0x00, 0x0C],
                },
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            light.start_continuous(Resolution::High2).unwrap();
            let r = light.read().unwrap();
            assert_eq!(r.resolution(), Resolution::High2);
            assert_eq!(r.decilux(), 50);
            light.release().done();
        }

        #[test]
        fn start_nack_keeps_the_bus_error_and_stays_not_started() {
            let script = [Transaction::Error(MockI2cError::nack())];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            let err = light.start_continuous(Resolution::High).unwrap_err();
            assert!(err.is_nack());
            assert_eq!(light.read(), Err(Error::NotStarted));
            light.release().done();
        }

        #[test]
        fn a_failed_restart_ends_the_previous_run() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[0x10],
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            light.start_continuous(Resolution::High).unwrap();
            assert!(light.start_continuous(Resolution::Low).is_err());
            assert_eq!(light.read(), Err(Error::NotStarted));
            light.release().done();
        }

        #[test]
        fn read_bus_fault_is_reported_and_the_run_continues() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[0x10],
                },
                Transaction::Error(MockI2cError::bus()),
                Transaction::Read {
                    address: A,
                    response: &[0x00, 0x78],
                },
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            light.start_continuous(Resolution::High).unwrap();
            assert_eq!(light.read(), Err(Error::Bus(MockI2cError::bus())));
            assert_eq!(light.read().unwrap().lux(), 100);
            light.release().done();
        }

        #[test]
        fn measure_waits_the_maximum_per_resolution() {
            for (resolution, opcode, ms) in [
                (Resolution::High, 0x20u8, 180u64),
                (Resolution::High2, 0x21, 180),
                (Resolution::Low, 0x23, 24),
            ] {
                let opcode = [opcode];
                let script = [
                    Transaction::Write {
                        address: A,
                        bytes: &opcode,
                    },
                    Transaction::Read {
                        address: A,
                        response: &[0x00, 0x78],
                    },
                ];
                let mut light = Bh1750::new(MockI2c::new(&script), A);
                let mut delay = CountingDelay::default();
                let r = light.measure(&mut delay, resolution).unwrap();
                assert_eq!(r.raw(), 120);
                assert_eq!(delay.total_ns, ms * 1_000_000);
                light.release().done();
            }
        }

        #[test]
        fn measure_ends_a_continuous_run() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[0x10],
                },
                Transaction::Write {
                    address: A,
                    bytes: &[0x23],
                },
                Transaction::Read {
                    address: A,
                    response: &[0x00, 0x00],
                },
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            light.start_continuous(Resolution::High).unwrap();
            light
                .measure(&mut CountingDelay::default(), Resolution::Low)
                .unwrap();
            assert_eq!(light.read(), Err(Error::NotStarted));
            light.release().done();
        }

        #[test]
        fn measure_nack_on_the_command_does_not_wait() {
            let script = [Transaction::Error(MockI2cError::nack())];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            let mut delay = CountingDelay::default();
            assert!(light
                .measure(&mut delay, Resolution::High)
                .unwrap_err()
                .is_nack());
            assert_eq!(delay.total_ns, 0);
            light.release().done();
        }

        #[test]
        fn measure_reports_a_read_fault_after_the_wait() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[0x20],
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), A);
            let mut delay = CountingDelay::default();
            assert_eq!(
                light.measure(&mut delay, Resolution::High),
                Err(Error::Bus(MockI2cError::bus()))
            );
            assert_eq!(delay.total_ns, 180_000_000);
            light.release().done();
        }

        #[test]
        fn power_down_writes_the_opcode_and_stops() {
            let script = [
                Transaction::Write {
                    address: I2C_ADDR_ALT,
                    bytes: &[0x10],
                },
                Transaction::Write {
                    address: I2C_ADDR_ALT,
                    bytes: &[OP_POWER_DOWN],
                },
            ];
            let mut light = Bh1750::new(MockI2c::new(&script), I2C_ADDR_ALT);
            light.start_continuous(Resolution::High).unwrap();
            light.power_down().unwrap();
            assert_eq!(light.read(), Err(Error::NotStarted));
            light.release().done();
        }

        #[test]
        fn driver_error_displays() {
            let e: Error<MockI2cError> = Error::NotStarted;
            assert_eq!(
                std::string::ToString::to_string(&e),
                "no continuous measurement running"
            );
        }
    }
}
