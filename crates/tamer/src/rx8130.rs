//! Epson RX8130CE real-time clock register map, BCD calendar codec, and daily alarm.
//!
//! Provides platform-independent types and functions for the RX8130CE
//! real-time clock over I2C. The pure part interprets the application
//! manual's register layout (ETM50E-10): it imports no I2C, HAL, or chip crate
//! and uses no floating point. A register block goes in, a validated
//! [`DateTime`](crate::calendar::DateTime) comes out, and the reverse.
//!
//! With the `hal` feature, `Rx8130` adds a blocking driver generic over
//! `embedded_hal::i2c::I2c` (see ADR-009), so the same code runs on esp-hal and
//! esp-idf-hal. No call waits, so the driver needs no `DelayNs` and no state
//! machine (ADR-010 rung 1).
//!
//! The register addresses and bit positions are fixed RX8130CE facts, not a
//! generic RTC abstraction. Table numbers in the constant docs refer to
//! ETM50E-10.
//!
//! # Scope
//!
//! In scope: the clock and calendar, one battery-backed daily `hh:mm` alarm
//! and its flag, the oscillator-stop / reset flags, and the backup-supply
//! switchover setup.
//! Out of scope: the wakeup timer, the update interrupt, `FOUT`, the digital
//! offset, the voltage-low detection, the user RAM and the `/IRQ` pin with
//! its interrupt.
//! The calendar value types are shared with the DS3231 driver and live in
//! [`calendar`](crate::calendar).
//!
//! # Usage
//!
//! Call `Rx8130::init` first: the other methods
//! skip the presence check and do not set up the backup supply.
//! On a cold start the oscillator needs up to one second before writes
//! (including clearing the oscillator-stop flag) take effect.
//! Waiting that time is the caller's job; `tamer` has no delay at this rung.
//! On a bus shared with other devices, pass an `embedded-hal-bus` device
//! (ADR-009).
//!
//! The chip latches the clock from START to STOP of a transaction, so the
//! calendar is read and written in one transaction each, and every burst stays
//! within the 16-byte register page, because the address wraps inside it.
//! Every transaction must finish within 0.95 s, or the chip's bus times out.
//!
//! The status flag `VLF` means the oscillation stopped, not that the battery is
//! low: a set
//! [`Status::time_invalid`](crate::rx8130::Status::time_invalid) means "the
//! time is not trustworthy until it is set again".
//! Plausible power-on garbage decodes as a valid date, so check
//! `time_invalid` first.
//!
//! # Differences from the DS3231 driver
//!
//! - `Rx8130::init` takes a [`Backup`](crate::rx8130::Backup), because the backup
//!   supply is unused until `INIEN` is set.
//! - [`parse_datetime`](crate::rx8130::parse_datetime) rejects a day-of-week
//!   byte that is not exactly one bit, where the DS3231 codec ignores it.
//! - The chip has no 12-hour mode and no century bit.
//! - The alarm "enabled" state is the `AIE` bit, and the flag is `AF`.
//!
//! # Example
//!
//! ```
//! use tamer::calendar::{DateTime, Weekday};
//! use tamer::rx8130::{encode_datetime, parse_datetime};
//!
//! let t = DateTime::new(2026, 12, 10, 20, 47, 30).unwrap();
//! assert_eq!(t.weekday(), Weekday::Thursday);
//!
//! // The WEEK register holds one bit per day: Sunday 0x01 ... Saturday 0x40.
//! let regs = encode_datetime(&t);
//! assert_eq!(regs, [0x30, 0x47, 0x20, 0x10, 0x10, 0x12, 0x26]);
//! assert_eq!(parse_datetime(&regs), Ok(t));
//! ```

#[cfg(feature = "hal")]
use embedded_hal::i2c::{ErrorKind, I2c};

use crate::calendar::{bcd_to_bin, bin_to_bcd, DailyAlarm, DateTime, FieldError, YEAR_MIN};

// ─── Protocol constants ─────────────────────────────────────────────────────

/// I2C address (fixed; the RX8130CE has no address pin).
pub const I2C_ADDR: u8 = 0x32;

/// First calendar register (seconds); seven registers follow in order
/// seconds, minutes, hours, week, day, month, year (Table 12).
pub const REG_SECONDS: u8 = 0x10;

/// First alarm register (minutes); hours and week / day follow (Table 12).
pub const REG_ALARM_MINUTES: u8 = 0x17;

/// Extension register (Table 12).
pub const REG_EXT: u8 = 0x1C;

/// Flag register (Table 12).
pub const REG_FLAG: u8 = 0x1D;

/// Control register 0 (Table 12).
pub const REG_CTRL0: u8 = 0x1E;

/// Control register 1, battery backed (Table 12).
pub const REG_CTRL1: u8 = 0x1F;

/// First user RAM register. `init` reads it once and ignores the result,
/// because the first access after power-up may be NACKed (flow 18.1).
pub const REG_RAM: u8 = 0x20;

/// Extension bit 7: `FSEL1`, `FOUT` frequency select (Table 12).
pub const EXT_FSEL1: u8 = 0x80;

/// Extension bit 6: `FSEL0`, `FOUT` frequency select (Table 12).
pub const EXT_FSEL0: u8 = 0x40;

/// Extension bit 5: `USEL`, update interrupt second / minute select
/// (Table 12).
pub const EXT_USEL: u8 = 0x20;

/// Extension bit 4: `TE`, wakeup timer enable (Table 17).
pub const EXT_TE: u8 = 0x10;

/// Extension bit 3: `WADA`, week / day alarm select (Table 23).
pub const EXT_WADA: u8 = 0x08;

/// Extension bits 2 to 0: `TSEL2..TSEL0`, wakeup timer clock select
/// (Table 12).
pub const EXT_TSEL: u8 = 0x07;

/// Flag bit 7: `VBLF`, backup voltage low (Table 41).
pub const FLAG_VBLF: u8 = 0x80;

/// Flag bit 6: always `0` (Table 12).
pub const FLAG_RESERVED: u8 = 0x40;

/// Flag bit 5: `UF`, update interrupt flag (Table 29).
pub const FLAG_UF: u8 = 0x20;

/// Flag bit 4: `TF`, wakeup timer flag (Table 18).
pub const FLAG_TF: u8 = 0x10;

/// Flag bit 3: `AF`, alarm flag (Table 24).
pub const FLAG_AF: u8 = 0x08;

/// Flag bit 2: `RSF`, reset (voltage drop below `VDET1`) detected; reads `1`
/// after power-on. A written `1` is ignored (Table 44).
pub const FLAG_RSF: u8 = 0x04;

/// Flag bit 1: `VLF`, oscillation stopped; reads `1` after power-on. A written
/// `1` is ignored (Table 31).
pub const FLAG_VLF: u8 = 0x02;

/// Flag bit 0: `VBFF`, backup battery full (Table 40).
pub const FLAG_VBFF: u8 = 0x01;

/// Control 0 bit 7: `TEST`, a manufacturer test bit; always write `0`
/// (Section 13.3.5).
pub const CTRL0_TEST: u8 = 0x80;

/// Control 0 bit 6: `STOP`, halts timekeeping, alarms and battery switchover
/// (Section 13.3.5).
pub const CTRL0_STOP: u8 = 0x40;

/// Control 0 bit 5: `UIE`, update interrupt enable (Table 30).
pub const CTRL0_UIE: u8 = 0x20;

/// Control 0 bit 4: `TIE`, wakeup timer interrupt enable (Table 19).
pub const CTRL0_TIE: u8 = 0x10;

/// Control 0 bit 3: `AIE`, alarm interrupt enable (Table 25).
pub const CTRL0_AIE: u8 = 0x08;

/// Control 1 bit 5: `CHGEN`, charge a rechargeable backup cell from `VDD`
/// (Table 34). Needs `INIEN`.
pub const CTRL1_CHGEN: u8 = 0x20;

/// Control 1 bit 4: `INIEN`, enable the power switchover to `VBAT`
/// (Table 35). Reads `0` after power-on, so without it the backup supply is
/// never used.
/// With `INIEN` set the chip ignores I2C while `VDD` is below `VDET1`
/// (2.75 V typ., Table 35 note 2, Table 38), so set it only with `VDD` above
/// 2.8 V.
pub const CTRL1_INIEN: u8 = 0x10;

/// Control 1 bit 3: always `0` (Table 12).
pub const CTRL1_RESERVED: u8 = 0x08;

/// Alarm enable bit (`AE`, active low), bit 7 of every alarm register.
const ALARM_AE: u8 = 0x80;

/// Bits that Table 12 shows as a fixed `0`, per register `0x10..=0x1F`.
///
/// Calendar: seconds / minutes bit 7, hours bits 7 and 6, week bit 7, day
/// bits 7 and 6, month bits 7 to 5. Then `FLAG_RESERVED` and
/// `CTRL1_RESERVED`.
#[cfg(feature = "hal")]
const ALWAYS_ZERO: [u8; 16] = [
    0x80,
    0x80,
    0xC0,
    0x80,
    0xC0,
    0xE0,
    0x00, // calendar
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,           // alarm, timer
    0x00,           // extension
    FLAG_RESERVED,  // flag
    0x00,           // control 0
    CTRL1_RESERVED, // control 1
];

/// Bits of the `FLAG` register written as `0` to clear `RSF` and `VLF` after
/// the clock is set (a written `1` is ignored).
#[cfg(feature = "hal")]
const FLAG_WRITE_CLEAR_TIME: u8 = !(FLAG_RSF | FLAG_VLF);

/// Value written to `FLAG` to clear `AF` alone.
#[cfg(feature = "hal")]
const FLAG_WRITE_CLEAR_ALARM: u8 = !FLAG_AF;

// ─── Calendar codec ─────────────────────────────────────────────────────────

/// Encodes a date and time as the seven calendar registers, 24-hour mode.
///
/// The result is the payload that follows [`REG_SECONDS`] in a burst write.
/// The week register receives one bit for the weekday computed from the
/// date: Sunday `0x01` to Saturday `0x40` (Table 15).
#[must_use]
pub const fn encode_datetime(time: &DateTime) -> [u8; 7] {
    [
        bin_to_bcd(time.second()),
        bin_to_bcd(time.minute()),
        bin_to_bcd(time.hour()),
        1 << (time.weekday().number() % 7),
        bin_to_bcd(time.day()),
        bin_to_bcd(time.month()),
        bin_to_bcd((time.year() - YEAR_MIN) as u8),
    ]
}

/// Decodes the seven calendar registers read from [`REG_SECONDS`].
///
/// Unused bits are masked off. The week register is checked for exactly one
/// set bit in bits 0 to 6 (the datasheet forbids several), but is not
/// compared with the date.
///
/// # Errors
///
/// Returns the first field that is not valid BCD or is out of range, checked
/// in the order year, month, day, hour, minute, second.
/// A week register that is not exactly one of the bits 0 to 6 is reported
/// last, as [`FieldError::Weekday`]; a cold chip with `WEEK = 0` reads this way.
/// A floating bus (all `0xFF`) is an error; plausible power-on garbage
/// is not, so check [`Status::time_invalid`] first.
pub const fn parse_datetime(regs: &[u8; 7]) -> Result<DateTime, FieldError> {
    let Some(year) = bcd_to_bin(regs[6]) else {
        return Err(FieldError::Year);
    };
    let Some(month) = bcd_to_bin(regs[5] & 0x1F) else {
        return Err(FieldError::Month);
    };
    let Some(day) = bcd_to_bin(regs[4] & 0x3F) else {
        return Err(FieldError::Day);
    };
    let Some(hour) = bcd_to_bin(regs[2] & 0x3F) else {
        return Err(FieldError::Hour);
    };
    let Some(minute) = bcd_to_bin(regs[1] & 0x7F) else {
        return Err(FieldError::Minute);
    };
    let Some(second) = bcd_to_bin(regs[0] & 0x7F) else {
        return Err(FieldError::Second);
    };
    let time = match DateTime::new(YEAR_MIN + year as u16, month, day, hour, minute, second) {
        Ok(time) => time,
        Err(e) => return Err(e),
    };
    if regs[3] & 0x80 != 0 || regs[3].count_ones() != 1 {
        return Err(FieldError::Weekday);
    }
    Ok(time)
}

// ─── Daily alarm ────────────────────────────────────────────────────────────

/// Why the alarm registers do not hold a [`DailyAlarm`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlarmError {
    /// The enable bits select another rate (for example every minute of one
    /// hour, once per minute, or a week / day match), as after first power-up or when other firmware set the
    /// alarm.
    NotDaily,
    /// The rate is daily, but a field is invalid.
    Field(FieldError),
}

impl core::fmt::Display for AlarmError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotDaily => f.write_str("alarm is not set to a daily hours-and-minutes match"),
            Self::Field(e) => write!(f, "alarm {e}"),
        }
    }
}

impl core::error::Error for AlarmError {}

/// Encodes a daily alarm as the three alarm registers, 24-hour mode.
///
/// The result is the payload that follows [`REG_ALARM_MINUTES`]: minutes and
/// hours with `AE = 0` (compared), and `0x80` in the week / day register so
/// that `AE = 1` ignores the day in both `WADA` modes (Section 14.3.1, Tables 26 and 27).
#[must_use]
pub const fn encode_daily_alarm(alarm: DailyAlarm) -> [u8; 3] {
    [
        bin_to_bcd(alarm.minute()),
        bin_to_bcd(alarm.hour()),
        ALARM_AE,
    ]
}

/// Decodes the three alarm registers read from [`REG_ALARM_MINUTES`].
///
/// Bit 6 of the hour register is a RAM bit and is ignored.
///
/// # Errors
///
/// Returns [`AlarmError::NotDaily`] unless the minute and hour `AE` bits are
/// `0` and the week / day `AE` bit is `1`, and [`AlarmError::Field`] for
/// invalid BCD or an out-of-range value.
pub const fn parse_daily_alarm(regs: &[u8; 3]) -> Result<DailyAlarm, AlarmError> {
    let daily = regs[0] & ALARM_AE == 0 && regs[1] & ALARM_AE == 0 && regs[2] & ALARM_AE != 0;
    if !daily {
        return Err(AlarmError::NotDaily);
    }
    let Some(hour) = bcd_to_bin(regs[1] & 0x3F) else {
        return Err(AlarmError::Field(FieldError::Hour));
    };
    let Some(minute) = bcd_to_bin(regs[0] & 0x7F) else {
        return Err(AlarmError::Field(FieldError::Minute));
    };
    match DailyAlarm::new(hour, minute) {
        Ok(alarm) => Ok(alarm),
        Err(e) => Err(AlarmError::Field(e)),
    }
}

// ─── Backup and status ──────────────────────────────────────────────────────

/// The backup supply fitted to `VBAT`, chosen once in
/// `Rx8130::init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Backup {
    /// A primary (non-rechargeable) cell: switchover on, charging off.
    Primary,
    /// A rechargeable cell or supercap: switchover and charging on.
    ///
    /// The charge current must stay at 40 mA or less.
    Rechargeable,
}

/// A decoded flag register ([`REG_FLAG`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Status {
    bits: u8,
}

impl Status {
    /// Wraps a raw register value.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self { bits }
    }

    /// The raw register value.
    #[must_use]
    pub const fn bits(&self) -> u8 {
        self.bits
    }

    /// `VLF`: the oscillation stopped, so the time is not trustworthy until
    /// it is set again.
    ///
    /// This is not a battery-low indication.
    #[must_use]
    pub const fn time_invalid(&self) -> bool {
        self.bits & FLAG_VLF != 0
    }

    /// `AF`: the time matched the alarm since the flag was last cleared.
    ///
    /// The flag is set on a match whether or not `AIE` is on.
    #[must_use]
    pub const fn alarm_fired(&self) -> bool {
        self.bits & FLAG_AF != 0
    }

    /// `RSF`: the supply voltage dropped below the reset level (reads `1`
    /// after power-on) since the flag was last cleared.
    #[must_use]
    pub const fn reset_detected(&self) -> bool {
        self.bits & FLAG_RSF != 0
    }
}

// ─── Error ──────────────────────────────────────────────────────────────────

/// Error returned by the [`Rx8130`] driver.
///
/// `E` is the HAL's own I2C error type, kept intact in [`Bus`](Self::Bus) so
/// callers can inspect it. There is deliberately no `From<E>` impl: map bus
/// errors explicitly with `Error::Bus` to keep `?` conversions unambiguous.
#[cfg(feature = "hal")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error<E> {
    /// The I2C bus reported an error.
    Bus(E),
    /// The calendar registers do not hold a valid date and time.
    Time(FieldError),
    /// The alarm registers do not hold a [`DailyAlarm`].
    Alarm(AlarmError),
    /// [`Rx8130::init`] read a set bit that the datasheet shows as always `0`,
    /// so the device at this address is taken for something else (the RX-8010
    /// also answers at `0x32`).
    ///
    /// Nothing was written to it. The check is a heuristic and not yet
    /// confirmed on hardware.
    NotRx8130,
}

#[cfg(feature = "hal")]
impl<E: embedded_hal::i2c::Error> Error<E> {
    /// Returns `true` if this is a bus error of kind
    /// [`ErrorKind::NoAcknowledge`].
    ///
    /// This is the portable way to tell "no device answered" (absent, miswired,
    /// or wrong address) from a genuine bus fault.
    #[must_use]
    pub fn is_nack(&self) -> bool {
        match self {
            Self::Bus(e) => matches!(e.kind(), ErrorKind::NoAcknowledge(_)),
            Self::Time(_) | Self::Alarm(_) | Self::NotRx8130 => false,
        }
    }
}

#[cfg(feature = "hal")]
impl<E: core::fmt::Debug> core::fmt::Display for Error<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Bus(e) => write!(f, "I2C bus error: {e:?}"),
            Self::Time(e) => write!(f, "calendar registers invalid: {e}"),
            Self::Alarm(e) => write!(f, "{e}"),
            Self::NotRx8130 => f.write_str("the device at this address is not an RX8130CE"),
        }
    }
}

#[cfg(feature = "hal")]
impl<E: core::fmt::Debug> core::error::Error for Error<E> {}

// ─── Rx8130 driver ──────────────────────────────────────────────────────────

/// Blocking RX8130CE driver over an `embedded_hal` I2C bus.
///
/// The driver owns the bus; hand it back with [`release`](Self::release).
/// On a bus shared with other devices, pass an `embedded-hal-bus` device
/// (ADR-009).
/// Call [`init`](Self::init) first.
/// All protocol knowledge comes from this module's constants and codecs, so
/// the esp-hal and esp-idf tiers share it unchanged.
///
/// ```
/// use tamer::rx8130::{self, Rx8130};
/// use tamer::mock::{MockI2c, Transaction};
///
/// let script = [Transaction::WriteRead {
///     address: rx8130::I2C_ADDR,
///     write: &[rx8130::REG_SECONDS],
///     response: &[0x30, 0x47, 0x20, 0x10, 0x10, 0x12, 0x26],
/// }];
/// let mut rtc = Rx8130::new(MockI2c::new(&script), rx8130::I2C_ADDR);
/// let now = rtc.datetime().unwrap();
/// assert_eq!((now.hour(), now.minute(), now.second()), (20, 47, 30));
/// rtc.release().done();
/// ```
#[cfg(feature = "hal")]
#[derive(Debug)]
pub struct Rx8130<I2C> {
    i2c: I2C,
    address: u8,
}

#[cfg(feature = "hal")]
impl<I2C> Rx8130<I2C> {
    /// Creates a driver on `i2c` for the device at `address`.
    ///
    /// Pass [`I2C_ADDR`]. No bus traffic occurs until the first call.
    #[must_use]
    pub const fn new(i2c: I2C, address: u8) -> Self {
        Self { i2c, address }
    }

    /// Consumes the driver and returns the I2C bus.
    #[must_use]
    pub fn release(self) -> I2C {
        self.i2c
    }
}

#[cfg(feature = "hal")]
impl<I2C: I2c> Rx8130<I2C> {
    fn read_reg(&mut self, reg: u8) -> Result<u8, Error<I2C::Error>> {
        let mut buf = [0u8; 1];
        self.i2c
            .write_read(self.address, &[reg], &mut buf)
            .map_err(Error::Bus)?;
        Ok(buf[0])
    }

    fn write_reg(&mut self, reg: u8, value: u8) -> Result<(), Error<I2C::Error>> {
        self.i2c
            .write(self.address, &[reg, value])
            .map_err(Error::Bus)
    }

    /// Checks that an RX8130CE answers, sets up the backup supply, and
    /// returns the flag register.
    ///
    /// Starts with a read of RAM register [`REG_RAM`] whose result is
    /// ignored, because the first access after power-up may be NACKed
    /// (flow 18.1).
    /// Then it reads registers `0x10` to `0x1F` in one burst.
    /// The chip has no identity register, and the RX-8010 answers at `0x32`
    /// too, so a plausibility check runs before anything is written: every
    /// bit the datasheet shows as always `0` must read `0`.
    /// A device that fails is left untouched.
    ///
    /// Then up to three registers are written, in this order, each only if
    /// its value changes, with the first failure ending the call:
    ///
    /// 1. `CTRL1`: `INIEN` on, and `CHGEN` on for [`Backup::Rechargeable`]
    ///    or off for [`Backup::Primary`] (`CTRL1` is battery backed, and
    ///    resets to `0`, which leaves the backup supply unused).
    /// 2. `CTRL0`: `TEST` and `STOP` off (releasing a stuck `STOP`), and
    ///    when `VLF` is set also `AIE`, `TIE` and `UIE` off.
    /// 3. `EXT`: when `VLF` is set, `TE` off; the other bits are kept.
    ///
    /// `INIEN` makes the chip ignore I2C while `VDD` is below 2.75 V typ.
    /// (Table 35 note 2, Table 38): call `init` only with `VDD` above 2.8 V.
    ///
    /// `VLF` is reported but never cleared, and is not an error: check
    /// [`Status::time_invalid`] on the result, and set the time if it is
    /// `true`.
    /// On a cold start wait up to one second before calling `init`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer after the dummy read fails, or
    /// [`Error::NotRx8130`] if an always-`0` bit is set.
    pub fn init(&mut self, backup: Backup) -> Result<Status, Error<I2C::Error>> {
        let mut dummy = [0u8; 1];
        // The result is ignored on purpose: the first access may be NACKed.
        let _ = self.i2c.write_read(self.address, &[REG_RAM], &mut dummy);

        let mut regs = [0u8; 16];
        self.i2c
            .write_read(self.address, &[REG_SECONDS], &mut regs)
            .map_err(Error::Bus)?;
        if regs
            .iter()
            .zip(ALWAYS_ZERO.iter())
            .any(|(value, zero)| value & zero != 0)
        {
            return Err(Error::NotRx8130);
        }
        let ext = regs[(REG_EXT - REG_SECONDS) as usize];
        let flag = regs[(REG_FLAG - REG_SECONDS) as usize];
        let ctrl0 = regs[(REG_CTRL0 - REG_SECONDS) as usize];
        let ctrl1 = regs[(REG_CTRL1 - REG_SECONDS) as usize];
        let lost = flag & FLAG_VLF != 0;

        let want_ctrl1 = match backup {
            Backup::Primary => (ctrl1 | CTRL1_INIEN) & !CTRL1_CHGEN,
            Backup::Rechargeable => ctrl1 | CTRL1_INIEN | CTRL1_CHGEN,
        };
        if want_ctrl1 != ctrl1 {
            self.write_reg(REG_CTRL1, want_ctrl1)?;
        }

        let mut want_ctrl0 = ctrl0 & !(CTRL0_TEST | CTRL0_STOP);
        if lost {
            want_ctrl0 &= !(CTRL0_AIE | CTRL0_TIE | CTRL0_UIE);
        }
        if want_ctrl0 != ctrl0 {
            self.write_reg(REG_CTRL0, want_ctrl0)?;
        }

        if lost && ext & EXT_TE != 0 {
            self.write_reg(REG_EXT, ext & !EXT_TE)?;
        }
        Ok(Status::from_bits(flag))
    }

    /// Reads the flag register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails.
    pub fn status(&mut self) -> Result<Status, Error<I2C::Error>> {
        Ok(Status::from_bits(self.read_reg(REG_FLAG)?))
    }

    /// Burst-reads the seven calendar registers and decodes them.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails, or [`Error::Time`] if the
    /// registers do not hold a valid date and time.
    pub fn datetime(&mut self) -> Result<DateTime, Error<I2C::Error>> {
        let mut regs = [0u8; 7];
        self.i2c
            .write_read(self.address, &[REG_SECONDS], &mut regs)
            .map_err(Error::Bus)?;
        parse_datetime(&regs).map_err(Error::Time)
    }

    /// Sets the date and time, then clears `VLF` and `RSF`.
    ///
    /// Follows flow 18.5 (read `CTRL0` once, set `STOP`, write the seven
    /// calendar registers in one burst, clear `STOP`), then writes the flag
    /// register to clear `VLF` and `RSF` (Tables 31, 44).
    /// The release writes the `CTRL0` value read at the start, with `STOP`
    /// and `TEST` off.
    ///
    /// `STOP` also halts battery switchover and alarms, so once it is on,
    /// every failure still tries one write to release it, and the first error
    /// wins.
    /// A failed burst or a failed release never clears the flags, so a clock
    /// that had lost its time stays marked as such.
    /// A failed burst may have written some registers: set the time again
    /// after any error.
    /// If the `STOP` write itself fails, it may still have landed, so one
    /// release write is tried and the `STOP` error is returned.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails.
    pub fn set_datetime(&mut self, time: &DateTime) -> Result<(), Error<I2C::Error>> {
        let ctrl0 = self.read_reg(REG_CTRL0)?;
        let released = ctrl0 & !(CTRL0_STOP | CTRL0_TEST);
        if let Err(stop) = self.write_reg(REG_CTRL0, (ctrl0 | CTRL0_STOP) & !CTRL0_TEST) {
            // The write may have landed; its error wins over the release's.
            let _ = self.write_reg(REG_CTRL0, released);
            return Err(stop);
        }

        let regs = encode_datetime(time);
        let mut frame = [REG_SECONDS; 8];
        frame[1..].copy_from_slice(&regs);
        let burst = self.i2c.write(self.address, &frame).map_err(Error::Bus);
        let release = self.write_reg(REG_CTRL0, released);
        burst?;
        release?;
        self.write_reg(REG_FLAG, FLAG_WRITE_CLEAR_TIME)
    }

    /// Reads the daily alarm and whether it is enabled.
    ///
    /// One burst read covers registers `0x17` to `0x1E`, so the alarm and
    /// `CTRL0` do not tear; "enabled" is the `AIE` bit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails, or [`Error::Alarm`] if
    /// the registers do not hold a daily alarm (as after first power-up).
    pub fn daily_alarm(&mut self) -> Result<(DailyAlarm, bool), Error<I2C::Error>> {
        let mut regs = [0u8; (REG_CTRL0 - REG_ALARM_MINUTES + 1) as usize];
        self.i2c
            .write_read(self.address, &[REG_ALARM_MINUTES], &mut regs)
            .map_err(Error::Bus)?;
        let alarm = parse_daily_alarm(&[regs[0], regs[1], regs[2]]).map_err(Error::Alarm)?;
        let ctrl0 = regs[(REG_CTRL0 - REG_ALARM_MINUTES) as usize];
        Ok((alarm, ctrl0 & CTRL0_AIE != 0))
    }

    /// Stores the daily alarm and its enabled state in the battery-backed
    /// registers.
    ///
    /// Follows flow 18.8: read `CTRL0`, switch `AIE` off (skipped if already
    /// off), write the three alarm registers in one burst, clear `AF`, and
    /// switch `AIE` on only when `enabled`.
    /// A failure after the `AIE`-off write leaves `AIE` off, the safe state;
    /// if that write itself fails, `AIE` keeps its old state.
    /// The extension register (`WADA`, `TE`) is left alone: the day is
    /// ignored through its `AE` bit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails.
    pub fn set_daily_alarm(
        &mut self,
        alarm: DailyAlarm,
        enabled: bool,
    ) -> Result<(), Error<I2C::Error>> {
        let ctrl0 = self.read_reg(REG_CTRL0)?;
        let off = ctrl0 & !(CTRL0_TEST | CTRL0_AIE);
        if ctrl0 & CTRL0_AIE != 0 {
            self.write_reg(REG_CTRL0, off)?;
        }
        let regs = encode_daily_alarm(alarm);
        self.i2c
            .write(
                self.address,
                &[REG_ALARM_MINUTES, regs[0], regs[1], regs[2]],
            )
            .map_err(Error::Bus)?;
        self.write_reg(REG_FLAG, FLAG_WRITE_CLEAR_ALARM)?;
        if enabled {
            self.write_reg(REG_CTRL0, off | CTRL0_AIE)?;
        }
        Ok(())
    }

    /// Clears the alarm flag `AF`, which also releases the `/IRQ` pin.
    ///
    /// One write of the inverted mask, so a flag raised meanwhile survives.
    /// `AIE` is left as it is: it only masks `/IRQ`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails.
    pub fn clear_alarm(&mut self) -> Result<(), Error<I2C::Error>> {
        self.write_reg(REG_FLAG, FLAG_WRITE_CLEAR_ALARM)
    }
}

// ─── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::Weekday;

    fn thursday() -> DateTime {
        DateTime::new(2026, 12, 10, 20, 47, 30).unwrap()
    }

    // ── Calendar codec ──────────────────────────────────────────────────

    #[test]
    fn encode_matches_the_register_layout() {
        assert_eq!(
            encode_datetime(&thursday()),
            [0x30, 0x47, 0x20, 0x10, 0x10, 0x12, 0x26]
        );
    }

    #[test]
    fn encode_then_parse_round_trips_range_endpoints() {
        for t in [
            DateTime::new(2000, 1, 1, 0, 0, 0).unwrap(),
            DateTime::new(2028, 2, 29, 12, 34, 56).unwrap(),
            DateTime::new(2099, 12, 31, 23, 59, 59).unwrap(),
        ] {
            assert_eq!(parse_datetime(&encode_datetime(&t)), Ok(t));
        }
    }

    #[test]
    fn parse_masks_the_unused_bits() {
        let mut regs = encode_datetime(&thursday());
        regs[0] |= 0x80;
        regs[1] |= 0x80;
        regs[2] |= 0xC0;
        regs[4] |= 0xC0;
        regs[5] |= 0xE0;
        assert_eq!(parse_datetime(&regs), Ok(thursday()));
    }

    #[test]
    fn parse_names_the_failing_field() {
        let good = encode_datetime(&thursday());
        let cases = [
            (0, 0x60, FieldError::Second),
            (1, 0x6A, FieldError::Minute),
            (2, 0x24, FieldError::Hour),
            (4, 0x32, FieldError::Day),
            (5, 0x13, FieldError::Month),
            (6, 0xA0, FieldError::Year),
        ];
        for (index, value, expected) in cases {
            let mut regs = good;
            regs[index] = value;
            assert_eq!(parse_datetime(&regs), Err(expected), "register {index}");
        }
    }

    #[test]
    fn parse_rejects_a_floating_bus_and_february_30() {
        assert!(parse_datetime(&[0xFF; 7]).is_err());
        assert_eq!(
            parse_datetime(&[0x00, 0x00, 0x00, 0x01, 0x30, 0x02, 0x26]),
            Err(FieldError::Day)
        );
    }

    #[test]
    fn parse_accepts_the_power_on_default_with_a_week_bit() {
        let regs = [0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x00];
        assert_eq!(
            parse_datetime(&regs),
            Ok(DateTime::new(2000, 1, 1, 0, 0, 0).unwrap())
        );
    }

    #[test]
    fn week_register_holds_one_bit_per_day() {
        // 2026-12-06 is a Sunday.
        let expected = [
            (6, Weekday::Sunday, 0x01),
            (7, Weekday::Monday, 0x02),
            (8, Weekday::Tuesday, 0x04),
            (9, Weekday::Wednesday, 0x08),
            (10, Weekday::Thursday, 0x10),
            (11, Weekday::Friday, 0x20),
            (12, Weekday::Saturday, 0x40),
        ];
        for (day, weekday, bits) in expected {
            let t = DateTime::new(2026, 12, day, 1, 2, 3).unwrap();
            assert_eq!(t.weekday(), weekday);
            let regs = encode_datetime(&t);
            assert_eq!(regs[3], bits, "{weekday:?}");
            assert_eq!(parse_datetime(&regs), Ok(t));
        }
    }

    #[test]
    fn parse_rejects_a_week_register_that_is_not_one_day() {
        let mut regs = encode_datetime(&thursday());
        for bad in [0x00, 0x03, 0x11, 0x7F, 0x80, 0x81, 0xFF] {
            regs[3] = bad;
            assert_eq!(
                parse_datetime(&regs),
                Err(FieldError::Weekday),
                "{bad:#04x}"
            );
        }
    }

    #[test]
    fn parse_does_not_compare_the_week_with_the_date() {
        let mut regs = encode_datetime(&thursday());
        regs[3] = 0x02;
        assert_eq!(parse_datetime(&regs), Ok(thursday()));
    }

    // ── Daily alarm codec ───────────────────────────────────────────────

    #[test]
    fn daily_alarm_round_trips_every_minute_of_the_day() {
        for hour in 0..24u8 {
            for minute in 0..60u8 {
                let alarm = DailyAlarm::new(hour, minute).unwrap();
                let regs = encode_daily_alarm(alarm);
                assert_eq!(regs[2], 0x80);
                assert_eq!(parse_daily_alarm(&regs), Ok(alarm));
            }
        }
    }

    #[test]
    fn alarm_encodes_the_documented_layout() {
        assert_eq!(
            encode_daily_alarm(DailyAlarm::new(6, 30).unwrap()),
            [0x30, 0x06, 0x80]
        );
    }

    #[test]
    fn alarm_other_rates_are_not_daily() {
        // Day AE clear: a week / day match.
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x06, 0x00]),
            Err(AlarmError::NotDaily)
        );
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x06, 0x01]),
            Err(AlarmError::NotDaily)
        );
        // Hour AE set: hourly.
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x86, 0x80]),
            Err(AlarmError::NotDaily)
        );
        // Minute AE set: every minute during the alarm hour.
        assert_eq!(
            parse_daily_alarm(&[0xB0, 0x06, 0x80]),
            Err(AlarmError::NotDaily)
        );
        assert_eq!(
            parse_daily_alarm(&[0x80, 0x80, 0x80]),
            Err(AlarmError::NotDaily)
        );
    }

    #[test]
    fn alarm_ignores_the_hour_ram_bit_and_the_day_bits() {
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x46, 0xFF]),
            Ok(DailyAlarm::new(6, 30).unwrap())
        );
    }

    #[test]
    fn alarm_invalid_fields_are_named() {
        assert_eq!(
            parse_daily_alarm(&[0x60, 0x06, 0x80]),
            Err(AlarmError::Field(FieldError::Minute))
        );
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x24, 0x80]),
            Err(AlarmError::Field(FieldError::Hour))
        );
    }

    #[test]
    fn status_decodes_each_flag() {
        let power_on = Status::from_bits(0x06);
        assert!(power_on.time_invalid());
        assert!(power_on.reset_detected());
        assert!(!power_on.alarm_fired());
        assert_eq!(power_on.bits(), 0x06);
        assert!(Status::from_bits(FLAG_AF).alarm_fired());
        assert!(!Status::from_bits(FLAG_AF).time_invalid());
        assert!(!Status::from_bits(FLAG_VBLF | FLAG_UF | FLAG_TF | FLAG_VBFF).time_invalid());
    }

    #[test]
    fn errors_display_without_panicking() {
        use std::string::ToString;
        assert!(AlarmError::NotDaily.to_string().contains("not set"));
        assert_eq!(
            AlarmError::Field(FieldError::Hour).to_string(),
            "alarm hour out of range"
        );
    }

    // ── Driver ──────────────────────────────────────────────────────────

    #[cfg(feature = "hal")]
    mod driver {
        use super::*;
        use crate::mock::{MockI2c, MockI2cError, Transaction};

        const A: u8 = I2C_ADDR;
        const BUS: Transaction<'static> = Transaction::Error(MockI2cError::bus());
        const NACK: Transaction<'static> = Transaction::Error(MockI2cError::nack());

        fn rtc<'a>(script: &'a [Transaction<'a>]) -> Rx8130<MockI2c<'a>> {
            Rx8130::new(MockI2c::new(script), A)
        }

        /// Registers `0x10..=0x1F` at 2026-12-10 20:47:30, alarm and timer
        /// registers zero.
        const fn block(ext: u8, flag: u8, ctrl0: u8, ctrl1: u8) -> [u8; 16] {
            [
                0x30, 0x47, 0x20, 0x10, 0x10, 0x12, 0x26, // calendar
                0x00, 0x00, 0x00, // alarm
                0x00, 0x00, // timer
                ext, flag, ctrl0, ctrl1,
            ]
        }

        const DUMMY: Transaction<'static> = Transaction::WriteRead {
            address: A,
            write: &[REG_RAM],
            response: &[0x00],
        };

        const fn burst(regs: &[u8; 16]) -> Transaction<'_> {
            Transaction::WriteRead {
                address: A,
                write: &[REG_SECONDS],
                response: regs,
            }
        }

        const fn write<'a>(bytes: &'a [u8]) -> Transaction<'a> {
            Transaction::Write { address: A, bytes }
        }

        const fn read<'a>(reg: &'a [u8], value: &'a [u8]) -> Transaction<'a> {
            Transaction::WriteRead {
                address: A,
                write: reg,
                response: value,
            }
        }

        // ── init ────────────────────────────────────────────────────────

        #[test]
        fn init_on_a_fresh_chip_enables_switchover_and_reports_vlf() {
            // Power-on: EXT 0x04, FLAG 0x06, CTRL0 0, CTRL1 0.
            let regs = block(0x04, 0x06, 0x00, 0x00);
            let script = [DUMMY, burst(&regs), write(&[REG_CTRL1, 0x10])];
            let mut rtc = rtc(&script);
            let status = rtc.init(Backup::Primary).unwrap();
            assert!(status.time_invalid());
            assert!(status.reset_detected());
            rtc.release().done();
        }

        #[test]
        fn init_sets_charging_for_a_rechargeable_backup() {
            let regs = block(0x04, 0x06, 0x00, 0x00);
            let script = [DUMMY, burst(&regs), write(&[REG_CTRL1, 0x30])];
            let mut rtc = rtc(&script);
            rtc.init(Backup::Rechargeable).unwrap();
            rtc.release().done();
        }

        #[test]
        fn init_switches_charging_off_for_a_primary_backup_and_keeps_other_bits() {
            let regs = block(0x04, 0x04, 0x00, 0xB4);
            let script = [DUMMY, burst(&regs), write(&[REG_CTRL1, 0x94])];
            let mut rtc = rtc(&script);
            rtc.init(Backup::Primary).unwrap();
            rtc.release().done();
        }

        #[test]
        fn init_rechargeable_with_chgen_and_inien_set_writes_no_ctrl1() {
            let regs = block(0x14, 0x04, 0x00, 0x30);
            let script = [DUMMY, burst(&regs)];
            let mut rtc = rtc(&script);
            rtc.init(Backup::Rechargeable).unwrap();
            rtc.release().done();
        }

        #[test]
        fn init_on_a_configured_chip_writes_nothing() {
            // INIEN set, AIE on, RSF only: nothing to change.
            let regs = block(0x14, 0x04, 0x08, 0x10);
            let script = [DUMMY, burst(&regs)];
            let mut rtc = rtc(&script);
            let status = rtc.init(Backup::Primary).unwrap();
            assert!(!status.time_invalid());
            assert!(status.reset_detected());
            rtc.release().done();
        }

        #[test]
        fn init_clears_test_and_stop_and_keeps_the_irq_enables_when_time_is_valid() {
            let regs = block(0x14, 0x00, 0xF8, 0x10);
            let script = [DUMMY, burst(&regs), write(&[REG_CTRL0, 0x38])];
            let mut rtc = rtc(&script);
            rtc.init(Backup::Primary).unwrap();
            rtc.release().done();
        }

        #[test]
        fn init_on_vlf_clears_the_irq_enables_and_te_but_not_vlf() {
            // CTRL0: TEST, STOP, UIE, TIE, AIE and TSTP set; EXT: FSEL1, TE,
            // TSEL set.
            let regs = block(0x97, 0x02, 0xFC, 0x00);
            let script = [
                DUMMY,
                burst(&regs),
                write(&[REG_CTRL1, 0x10]),
                write(&[REG_CTRL0, 0x04]),
                write(&[REG_EXT, 0x87]),
            ];
            let mut rtc = rtc(&script);
            let status = rtc.init(Backup::Primary).unwrap();
            assert!(status.time_invalid());
            rtc.release().done();
        }

        #[test]
        fn init_after_a_first_nack_is_ok() {
            let regs = block(0x14, 0x00, 0x08, 0x10);
            let script = [NACK, burst(&regs)];
            let mut rtc = rtc(&script);
            assert!(rtc.init(Backup::Primary).is_ok());
            rtc.release().done();
        }

        #[test]
        fn init_takes_a_set_fixed_bit_for_a_foreign_device_and_writes_nothing() {
            // (register offset, bit); every one would otherwise need a write.
            let bits = [
                (0, 0x80),
                (1, 0x80),
                (2, 0x40),
                (2, 0x80),
                (3, 0x80),
                (4, 0x40),
                (4, 0x80),
                (5, 0x20),
                (5, 0x40),
                (5, 0x80),
                (13, FLAG_RESERVED),
                (15, CTRL1_RESERVED),
            ];
            for (index, bit) in bits {
                let mut regs = block(0x04, 0x06, 0x00, 0x00);
                regs[index] |= bit;
                let script = [DUMMY, burst(&regs)];
                let mut rtc = rtc(&script);
                let err = rtc.init(Backup::Primary).unwrap_err();
                assert_eq!(err, Error::NotRx8130, "offset {index} bit {bit:#04x}");
                assert!(!err.is_nack());
                rtc.release().done();
            }
        }

        #[test]
        fn init_takes_a_floating_bus_for_a_foreign_device() {
            let regs = [0xFF; 16];
            let script = [DUMMY, burst(&regs)];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.init(Backup::Primary), Err(Error::NotRx8130));
            rtc.release().done();
        }

        #[test]
        fn init_stops_at_a_failing_ctrl1_write() {
            let regs = block(0x97, 0x02, 0xFC, 0x00);
            let script = [DUMMY, burst(&regs), BUS];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.init(Backup::Primary),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn init_stops_at_a_failing_ctrl0_write() {
            let regs = block(0x97, 0x02, 0xFC, 0x00);
            let script = [DUMMY, burst(&regs), write(&[REG_CTRL1, 0x10]), BUS];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.init(Backup::Primary),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn init_reports_a_failing_ext_write() {
            let regs = block(0x97, 0x02, 0xFC, 0x00);
            let script = [
                DUMMY,
                burst(&regs),
                write(&[REG_CTRL1, 0x10]),
                write(&[REG_CTRL0, 0x04]),
                BUS,
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.init(Backup::Primary),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn init_nack_on_the_burst_keeps_the_bus_error() {
            let script = [DUMMY, NACK];
            let mut rtc = rtc(&script);
            let err = rtc.init(Backup::Primary).unwrap_err();
            assert!(err.is_nack());
            assert_eq!(err, Error::Bus(MockI2cError::nack()));
            rtc.release().done();
        }

        // ── status / datetime ───────────────────────────────────────────

        #[test]
        fn status_reads_the_flag_register() {
            let script = [read(&[REG_FLAG], &[0x0A])];
            let mut rtc = rtc(&script);
            let status = rtc.status().unwrap();
            assert!(status.time_invalid() && status.alarm_fired());
            rtc.release().done();
        }

        #[test]
        fn a_bus_fault_is_not_a_nack_but_a_nack_is() {
            let script = [BUS, NACK];
            let mut rtc = rtc(&script);
            assert!(!rtc.status().unwrap_err().is_nack());
            assert!(rtc.status().unwrap_err().is_nack());
            rtc.release().done();
        }

        #[test]
        fn datetime_reads_one_burst() {
            let script = [read(
                &[REG_SECONDS],
                &[0x30, 0x47, 0x20, 0x10, 0x10, 0x12, 0x26],
            )];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.datetime(), Ok(thursday()));
            rtc.release().done();
        }

        #[test]
        fn datetime_reports_garbage_as_a_time_error() {
            let script = [read(&[REG_SECONDS], &[0xFF; 7])];
            let mut rtc = rtc(&script);
            let err = rtc.datetime().unwrap_err();
            assert!(matches!(err, Error::Time(_)));
            assert!(!err.is_nack());
            rtc.release().done();
        }

        // ── set_datetime ────────────────────────────────────────────────

        const FRAME: [u8; 8] = [REG_SECONDS, 0x30, 0x47, 0x20, 0x10, 0x10, 0x12, 0x26];

        #[test]
        fn set_datetime_writes_in_the_documented_order() {
            let script = [
                read(&[REG_CTRL0], &[0x08]),
                write(&[REG_CTRL0, 0x48]),
                write(&FRAME),
                write(&[REG_CTRL0, 0x08]),
                write(&[REG_FLAG, 0xF9]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_datetime(&thursday()).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_datetime_forces_test_to_zero() {
            let script = [
                read(&[REG_CTRL0], &[0x88]),
                write(&[REG_CTRL0, 0x48]),
                write(&FRAME),
                write(&[REG_CTRL0, 0x08]),
                write(&[REG_FLAG, 0xF9]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_datetime(&thursday()).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_datetime_fails_at_the_ctrl0_read_without_writing() {
            let script = [BUS];
            let mut rtc = rtc(&script);
            assert!(rtc.set_datetime(&thursday()).is_err());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_failed_stop_on_still_tries_a_release() {
            // No burst and no FLAG write follow: the script would be exhausted.
            let script = [read(&[REG_CTRL0], &[0x88]), NACK, write(&[REG_CTRL0, 0x08])];
            let mut rtc = rtc(&script);
            let err = rtc.set_datetime(&thursday()).unwrap_err();
            assert!(err.is_nack());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_stop_on_error_wins_over_a_failed_release() {
            let script = [read(&[REG_CTRL0], &[0x00]), NACK, BUS];
            let mut rtc = rtc(&script);
            let err = rtc.set_datetime(&thursday()).unwrap_err();
            assert!(err.is_nack());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_failed_burst_releases_stop_and_leaves_vlf() {
            // No FLAG write follows: the script would be exhausted.
            let script = [
                read(&[REG_CTRL0], &[0x08]),
                write(&[REG_CTRL0, 0x48]),
                NACK,
                write(&[REG_CTRL0, 0x08]),
            ];
            let mut rtc = rtc(&script);
            let err = rtc.set_datetime(&thursday()).unwrap_err();
            assert!(err.is_nack());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_failed_release_skips_the_flag_clear() {
            let script = [
                read(&[REG_CTRL0], &[0x08]),
                write(&[REG_CTRL0, 0x48]),
                write(&FRAME),
                BUS,
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.set_datetime(&thursday()),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn set_datetime_first_error_wins_when_burst_and_release_fail() {
            let script = [
                read(&[REG_CTRL0], &[0x00]),
                write(&[REG_CTRL0, 0x40]),
                NACK,
                BUS,
            ];
            let mut rtc = rtc(&script);
            let err = rtc.set_datetime(&thursday()).unwrap_err();
            assert!(err.is_nack());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_reports_a_failed_flag_clear() {
            let script = [
                read(&[REG_CTRL0], &[0x00]),
                write(&[REG_CTRL0, 0x40]),
                write(&FRAME),
                write(&[REG_CTRL0, 0x00]),
                BUS,
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.set_datetime(&thursday()),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        // ── daily alarm ─────────────────────────────────────────────────

        fn six_thirty() -> DailyAlarm {
            DailyAlarm::new(6, 30).unwrap()
        }

        const ALARM_FRAME: [u8; 4] = [REG_ALARM_MINUTES, 0x30, 0x06, 0x80];

        #[test]
        fn daily_alarm_is_one_eight_byte_read() {
            let script = [read(
                &[REG_ALARM_MINUTES],
                &[0x30, 0x06, 0x80, 0x00, 0x00, 0x04, 0x02, 0x08],
            )];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.daily_alarm(), Ok((six_thirty(), true)));
            rtc.release().done();
        }

        #[test]
        fn daily_alarm_is_disabled_when_aie_is_clear() {
            let script = [read(
                &[REG_ALARM_MINUTES],
                &[0x30, 0x06, 0x80, 0x00, 0x00, 0x04, 0x02, 0xF0],
            )];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.daily_alarm(), Ok((six_thirty(), false)));
            rtc.release().done();
        }

        #[test]
        fn daily_alarm_on_a_fresh_chip_is_an_alarm_error() {
            let script = [read(&[REG_ALARM_MINUTES], &[0x00; 8])];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.daily_alarm(), Err(Error::Alarm(AlarmError::NotDaily)));
            rtc.release().done();
        }

        #[test]
        fn daily_alarm_nack_keeps_the_bus_error() {
            let script = [NACK];
            let mut rtc = rtc(&script);
            let err = rtc.daily_alarm().unwrap_err();
            assert!(err.is_nack());
            assert_eq!(err, Error::Bus(MockI2cError::nack()));
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_enabled_order() {
            let script = [
                read(&[REG_CTRL0], &[0x88]),
                write(&[REG_CTRL0, 0x00]),
                write(&ALARM_FRAME),
                write(&[REG_FLAG, 0xF7]),
                write(&[REG_CTRL0, 0x08]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(six_thirty(), true).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_disabled_writes_test_as_zero() {
            // TEST and AIE set: the AIE-off write also drops TEST.
            let script = [
                read(&[REG_CTRL0], &[0x88]),
                write(&[REG_CTRL0, 0x00]),
                write(&ALARM_FRAME),
                write(&[REG_FLAG, 0xF7]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(six_thirty(), false).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_keeps_a_stuck_stop() {
            // STOP and AIE set: STOP is neither cleared nor lost on re-enable.
            let script = [
                read(&[REG_CTRL0], &[0x48]),
                write(&[REG_CTRL0, 0x40]),
                write(&ALARM_FRAME),
                write(&[REG_FLAG, 0xF7]),
                write(&[REG_CTRL0, 0x48]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(six_thirty(), true).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_skips_the_aie_off_write_when_already_off() {
            let script = [
                read(&[REG_CTRL0], &[0x00]),
                write(&ALARM_FRAME),
                write(&[REG_FLAG, 0xF7]),
                write(&[REG_CTRL0, 0x08]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(six_thirty(), true).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_disabled_never_switches_aie_back_on() {
            let script = [
                read(&[REG_CTRL0], &[0x08]),
                write(&[REG_CTRL0, 0x00]),
                write(&ALARM_FRAME),
                write(&[REG_FLAG, 0xF7]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(six_thirty(), false).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_disabled_and_already_off_skips_both_ctrl0_writes() {
            let script = [
                read(&[REG_CTRL0], &[0x00]),
                write(&ALARM_FRAME),
                write(&[REG_FLAG, 0xF7]),
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(six_thirty(), false).unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_failing_steps_end_the_call_with_aie_off() {
            // The first case fails the AIE-off write itself: AIE keeps its old
            // state there; every later failure leaves it off.
            // Each script stops at the failing step; a later write (above
            // all the AIE-on write) would exhaust it and panic the mock.
            let scripts: [&[Transaction<'_>]; 5] = [
                &[BUS],
                &[read(&[REG_CTRL0], &[0x08]), BUS],
                &[read(&[REG_CTRL0], &[0x08]), write(&[REG_CTRL0, 0x00]), BUS],
                &[
                    read(&[REG_CTRL0], &[0x08]),
                    write(&[REG_CTRL0, 0x00]),
                    write(&ALARM_FRAME),
                    BUS,
                ],
                &[
                    read(&[REG_CTRL0], &[0x08]),
                    write(&[REG_CTRL0, 0x00]),
                    write(&ALARM_FRAME),
                    write(&[REG_FLAG, 0xF7]),
                    BUS,
                ],
            ];
            for script in scripts {
                let mut rtc = rtc(script);
                assert_eq!(
                    rtc.set_daily_alarm(six_thirty(), true),
                    Err(Error::Bus(MockI2cError::bus()))
                );
                rtc.release().done();
            }
        }

        #[test]
        fn clear_alarm_writes_the_inverted_mask_only() {
            let script = [write(&[REG_FLAG, 0xF7]), NACK];
            let mut rtc = rtc(&script);
            rtc.clear_alarm().unwrap();
            let err = rtc.clear_alarm().unwrap_err();
            assert!(err.is_nack());
            rtc.release().done();
        }

        #[test]
        fn driver_error_displays() {
            use std::string::ToString;
            let e: Error<MockI2cError> = Error::NotRx8130;
            assert_eq!(
                e.to_string(),
                "the device at this address is not an RX8130CE"
            );
            let e: Error<MockI2cError> = Error::Time(FieldError::Month);
            assert_eq!(
                e.to_string(),
                "calendar registers invalid: month out of range"
            );
            let e: Error<MockI2cError> = Error::Alarm(AlarmError::NotDaily);
            assert!(e.to_string().contains("daily"));
        }

        #[test]
        fn driver_error_is_a_core_error() {
            let e: Error<MockI2cError> = Error::NotRx8130;
            let dynamic: &dyn core::error::Error = &e;
            assert!(dynamic.source().is_none());
        }
    }
}
