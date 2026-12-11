//! Maxim DS3231 real-time clock register map, BCD calendar codec, and daily alarm.
//!
//! Provides platform-independent types and functions for the DS3231
//! temperature-compensated RTC over I2C. The pure part interprets the
//! datasheet's register layout: it imports no I2C, HAL, or chip crate and uses
//! no floating point. A register block goes in, a validated
//! [`DateTime`](crate::ds3231::DateTime) comes out, and the reverse.
//!
//! With the `hal` feature, `Ds3231` adds a blocking driver generic over
//! `embedded_hal::i2c::I2c` (see ADR-009), so the same code runs on esp-hal and
//! esp-idf-hal. No call waits, so the driver needs no `DelayNs` and no state
//! machine (ADR-010 rung 1).
//!
//! This module is device-specific by design: the register addresses and bit
//! positions are fixed DS3231 datasheet facts (19-5170 rev 10), not a generic
//! RTC abstraction. The square-wave output, the 32 kHz pin, the aging offset,
//! alarm 1 and every alarm-2 rate other than "once per day" are out of scope.
//!
//! # Protocol
//!
//! The clock listens on [`I2C_ADDR`](crate::ds3231::I2C_ADDR) (`0x68`); the
//! address is fixed.
//! The seven calendar registers start at
//! [`REG_SECONDS`](crate::ds3231::REG_SECONDS) and hold binary-coded decimal.
//! A read latches all seven on the START condition, so one burst read is
//! consistent across a second rollover.
//! A write to the seconds register resets the divider chain; the remaining
//! six registers must follow within one second, which a single burst write
//! guarantees.
//!
//! The years register holds `00..=99`; this module maps it to `2000..=2099`
//! ignores the century bit on read and writes it as `0`.
//! The chip's day-of-week register is a free-running counter the user
//! assigns; [`encode_datetime`](crate::ds3231::encode_datetime) writes the ISO
//! weekday computed from the date, and
//! [`parse_datetime`](crate::ds3231::parse_datetime) ignores the register.
//!
//! The status bit OSF reads `1` after first power-up and whenever the
//! oscillator stopped (a dead backup cell), so a set
//! [`Status::oscillator_stopped`](crate::ds3231::Status::oscillator_stopped)
//! means "the time is not trustworthy until it is set again".
//!
//! The alarm-2 registers are battery backed, so
//! [`DailyAlarm`](crate::ds3231::DailyAlarm) doubles as a persistent store
//! for one `hh:mm` wake time without touching flash.
//!
//! # Example
//!
//! ```
//! use tamer::ds3231::{encode_datetime, parse_datetime, DateTime, Weekday};
//!
//! let t = DateTime::new(2026, 12, 10, 20, 47, 30).unwrap();
//! assert_eq!(t.weekday(), Weekday::Thursday);
//!
//! let regs = encode_datetime(&t);
//! assert_eq!(regs, [0x30, 0x47, 0x20, 0x04, 0x10, 0x12, 0x26]);
//! assert_eq!(parse_datetime(&regs), Ok(t));
//! ```

#[cfg(feature = "hal")]
use embedded_hal::i2c::{ErrorKind, I2c};

// ─── Protocol constants ─────────────────────────────────────────────────────

/// I2C address (fixed; the DS3231 has no address pin).
pub const I2C_ADDR: u8 = 0x68;

/// First calendar register (seconds); seven registers follow in order
/// seconds, minutes, hours, day of week, date, month / century, year.
pub const REG_SECONDS: u8 = 0x00;

/// First alarm-2 register (minutes); hours and day / date follow.
pub const REG_ALARM2_MINUTES: u8 = 0x0B;

/// Control register.
pub const REG_CONTROL: u8 = 0x0E;

/// Control / status register.
pub const REG_STATUS: u8 = 0x0F;

/// Temperature register, MSB; the LSB follows.
pub const REG_TEMP_MSB: u8 = 0x11;

/// Control bit 7: `EOSC`, active low. `1` stops the oscillator on battery.
pub const CONTROL_EOSC: u8 = 0x80;

/// Control bit 2: `INTCN`. `1` routes alarm matches to the INT/SQW pin.
pub const CONTROL_INTCN: u8 = 0x04;

/// Control bit 1: `A2IE`, alarm-2 interrupt enable.
pub const CONTROL_A2IE: u8 = 0x02;

/// Status bit 7: `OSF`, oscillator-stop flag.
pub const STATUS_OSF: u8 = 0x80;

/// Status bits 6 to 4: reserved; the datasheet shows them as `0`.
/// Not yet confirmed on hardware, nor for the DS3231M or clone parts.
pub const STATUS_RESERVED: u8 = 0x70;

/// Status bit 3: `EN32kHz`, 32 kHz output enable (power-on default `1`).
pub const STATUS_EN32KHZ: u8 = 0x08;

/// Status bit 2: `BSY`, a temperature conversion is running.
pub const STATUS_BSY: u8 = 0x04;

/// Status bit 1: `A2F`, alarm-2 match flag.
pub const STATUS_A2F: u8 = 0x02;

/// Status bit 0: `A1F`, alarm-1 match flag.
pub const STATUS_A1F: u8 = 0x01;

/// Alarm mask bit (`AxMy`), bit 7 of every alarm register.
const ALARM_MASK: u8 = 0x80;

/// First year the two-digit years register maps to.
pub const YEAR_MIN: u16 = 2000;

/// Last year the two-digit years register maps to.
pub const YEAR_MAX: u16 = 2099;

// ─── BCD ────────────────────────────────────────────────────────────────────

/// Decodes one binary-coded-decimal byte, or `None` if a nibble exceeds 9.
///
/// ```
/// use tamer::ds3231::bcd_to_bin;
///
/// assert_eq!(bcd_to_bin(0x59), Some(59));
/// assert_eq!(bcd_to_bin(0x5A), None);
/// ```
#[must_use]
pub const fn bcd_to_bin(bcd: u8) -> Option<u8> {
    let tens = bcd >> 4;
    let ones = bcd & 0x0F;
    if tens > 9 || ones > 9 {
        None
    } else {
        Some(tens * 10 + ones)
    }
}

/// Encodes a value `0..=99` as one binary-coded-decimal byte.
///
/// Values above 99 are reduced modulo 100, so the result is always valid BCD.
///
/// ```
/// use tamer::ds3231::bin_to_bcd;
///
/// assert_eq!(bin_to_bcd(59), 0x59);
/// ```
#[must_use]
pub const fn bin_to_bcd(value: u8) -> u8 {
    let value = value % 100;
    ((value / 10) << 4) | (value % 10)
}

// ─── Calendar ───────────────────────────────────────────────────────────────

/// Returns `true` if `year` is a Gregorian leap year.
#[must_use]
pub const fn is_leap_year(year: u16) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

/// Returns the number of days in `month` (`1..=12`) of `year`, or `0` for a
/// month outside that range.
#[must_use]
pub const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Day of the week, numbered as in ISO 8601 (Monday is 1, Sunday is 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Weekday {
    /// ISO weekday 1.
    Monday = 1,
    /// ISO weekday 2.
    Tuesday = 2,
    /// ISO weekday 3.
    Wednesday = 3,
    /// ISO weekday 4.
    Thursday = 4,
    /// ISO weekday 5.
    Friday = 5,
    /// ISO weekday 6.
    Saturday = 6,
    /// ISO weekday 7.
    Sunday = 7,
}

impl Weekday {
    /// Returns the ISO 8601 number, `1` (Monday) to `7` (Sunday).
    #[must_use]
    pub const fn number(self) -> u8 {
        self as u8
    }

    /// Returns the weekday of a Gregorian date.
    ///
    /// The date is not validated; an impossible date yields the weekday its
    /// day count would fall on.
    #[must_use]
    pub const fn of(year: u16, month: u8, day: u8) -> Self {
        // Sakamoto's method; 0 is Sunday.
        // Computed in `u32`: the sum passes `u16::MAX` for years above 52_000.
        const OFFSETS: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let m = if month >= 1 && month <= 12 { month } else { 1 };
        let y = if m < 3 { year.saturating_sub(1) } else { year } as u32;
        let index = (y + y / 4 - y / 100 + y / 400 + OFFSETS[(m - 1) as usize] + day as u32) % 7;
        match index {
            0 => Self::Sunday,
            1 => Self::Monday,
            2 => Self::Tuesday,
            3 => Self::Wednesday,
            4 => Self::Thursday,
            5 => Self::Friday,
            _ => Self::Saturday,
        }
    }
}

/// The calendar field a value was out of range for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldError {
    /// Year outside [`YEAR_MIN`]`..=`[`YEAR_MAX`], or invalid BCD.
    Year,
    /// Month outside `1..=12`, or invalid BCD.
    Month,
    /// Day outside the month's length, or invalid BCD.
    Day,
    /// Hour outside `0..=23` (`1..=12` in 12-hour mode), or invalid BCD.
    Hour,
    /// Minute outside `0..=59`, or invalid BCD.
    Minute,
    /// Second outside `0..=59`, or invalid BCD.
    Second,
}

impl core::fmt::Display for FieldError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let field = match self {
            Self::Year => "year",
            Self::Month => "month",
            Self::Day => "day",
            Self::Hour => "hour",
            Self::Minute => "minute",
            Self::Second => "second",
        };
        write!(f, "{field} out of range")
    }
}

impl core::error::Error for FieldError {}

/// A validated calendar date and time of day, `2000-01-01` to `2099-12-31`.
///
/// The clock keeps whatever wall time it is given; it knows no time zone and
/// no daylight-saving rule.
/// The derived ordering is chronological.
///
/// ```
/// use tamer::ds3231::{DateTime, FieldError};
///
/// let t = DateTime::new(2028, 2, 29, 6, 30, 0).unwrap();
/// assert_eq!((t.hour(), t.minute()), (6, 30));
/// assert_eq!(DateTime::new(2027, 2, 29, 6, 30, 0), Err(FieldError::Day));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateTime {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
}

impl DateTime {
    /// Builds a date and time, checking every field.
    ///
    /// # Errors
    ///
    /// Returns the first out-of-range field, checked in the order year,
    /// month, day, hour, minute, second.
    pub const fn new(
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<Self, FieldError> {
        if year < YEAR_MIN || year > YEAR_MAX {
            return Err(FieldError::Year);
        }
        if month < 1 || month > 12 {
            return Err(FieldError::Month);
        }
        if day < 1 || day > days_in_month(year, month) {
            return Err(FieldError::Day);
        }
        if hour > 23 {
            return Err(FieldError::Hour);
        }
        if minute > 59 {
            return Err(FieldError::Minute);
        }
        if second > 59 {
            return Err(FieldError::Second);
        }
        Ok(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }

    /// Year, `2000..=2099`.
    #[must_use]
    pub const fn year(&self) -> u16 {
        self.year
    }

    /// Month, `1..=12`.
    #[must_use]
    pub const fn month(&self) -> u8 {
        self.month
    }

    /// Day of the month, `1..=31`.
    #[must_use]
    pub const fn day(&self) -> u8 {
        self.day
    }

    /// Hour, `0..=23`.
    #[must_use]
    pub const fn hour(&self) -> u8 {
        self.hour
    }

    /// Minute, `0..=59`.
    #[must_use]
    pub const fn minute(&self) -> u8 {
        self.minute
    }

    /// Second, `0..=59`.
    #[must_use]
    pub const fn second(&self) -> u8 {
        self.second
    }

    /// Weekday computed from the date.
    #[must_use]
    pub const fn weekday(&self) -> Weekday {
        Weekday::of(self.year, self.month, self.day)
    }

    /// Seconds since midnight, `0..=86_399`.
    #[must_use]
    pub const fn seconds_of_day(&self) -> u32 {
        self.hour as u32 * 3600 + self.minute as u32 * 60 + self.second as u32
    }
}

/// Encodes a date and time as the seven calendar registers, 24-hour mode.
///
/// The result is the payload that follows [`REG_SECONDS`] in a burst write.
/// The day-of-week register receives the ISO weekday of the date, and the
/// century bit is written as `0`.
#[must_use]
pub const fn encode_datetime(time: &DateTime) -> [u8; 7] {
    [
        bin_to_bcd(time.second),
        bin_to_bcd(time.minute),
        bin_to_bcd(time.hour),
        time.weekday().number(),
        bin_to_bcd(time.day),
        bin_to_bcd(time.month),
        bin_to_bcd((time.year - YEAR_MIN) as u8),
    ]
}

/// Decodes an hours register in either 24-hour or 12-hour mode.
const fn parse_hours(reg: u8) -> Option<u8> {
    if reg & 0x40 == 0 {
        return bcd_to_bin(reg & 0x3F);
    }
    let pm = reg & 0x20 != 0;
    match bcd_to_bin(reg & 0x1F) {
        Some(h @ 1..=12) => Some(h % 12 + if pm { 12 } else { 0 }),
        _ => None,
    }
}

/// Decodes the seven calendar registers read from [`REG_SECONDS`].
///
/// Accepts both hour modes (a clock left in 12-hour mode by other firmware
/// still reads correctly) and ignores the day-of-week register and the
/// century bit.
///
/// # Errors
///
/// Returns the first field that is not valid BCD or is out of range, checked
/// in the order year, month, day, hour, minute, second.
/// A clock that never ran reads `2000-01-01 00:00:00`, which is valid; an
/// all-`0xFF` block from a floating bus is not.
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
    let Some(hour) = parse_hours(regs[2]) else {
        return Err(FieldError::Hour);
    };
    let Some(minute) = bcd_to_bin(regs[1] & 0x7F) else {
        return Err(FieldError::Minute);
    };
    let Some(second) = bcd_to_bin(regs[0] & 0x7F) else {
        return Err(FieldError::Second);
    };
    DateTime::new(YEAR_MIN + year as u16, month, day, hour, minute, second)
}

// ─── Daily alarm (alarm 2) ──────────────────────────────────────────────────

/// A wake time that repeats every day, at minute resolution.
///
/// Stored in the alarm-2 registers with the "hours and minutes match" rate
/// (datasheet Table 2: `A2M4 = 1`, `A2M3 = A2M2 = 0`).
///
/// ```
/// use tamer::ds3231::{encode_daily_alarm, parse_daily_alarm, DailyAlarm};
///
/// let alarm = DailyAlarm::new(6, 30).unwrap();
/// let regs = encode_daily_alarm(alarm);
/// assert_eq!(regs, [0x30, 0x06, 0x80]);
/// assert_eq!(parse_daily_alarm(&regs), Ok(alarm));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DailyAlarm {
    hour: u8,
    minute: u8,
}

impl DailyAlarm {
    /// Builds a daily alarm.
    ///
    /// # Errors
    ///
    /// Returns [`FieldError::Hour`] or [`FieldError::Minute`] for a value out
    /// of range.
    pub const fn new(hour: u8, minute: u8) -> Result<Self, FieldError> {
        if hour > 23 {
            return Err(FieldError::Hour);
        }
        if minute > 59 {
            return Err(FieldError::Minute);
        }
        Ok(Self { hour, minute })
    }

    /// Hour, `0..=23`.
    #[must_use]
    pub const fn hour(&self) -> u8 {
        self.hour
    }

    /// Minute, `0..=59`.
    #[must_use]
    pub const fn minute(&self) -> u8 {
        self.minute
    }

    /// Minutes since midnight, `0..=1439`.
    #[must_use]
    pub const fn minute_of_day(&self) -> u16 {
        self.hour as u16 * 60 + self.minute as u16
    }
}

/// Why the alarm-2 registers do not hold a [`DailyAlarm`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlarmError {
    /// The mask bits select another rate (once per minute, or a day / date
    /// match), as after first power-up or when other firmware set the alarm.
    NotDaily,
    /// The rate is daily, but a field is invalid.
    Field(FieldError),
}

impl core::fmt::Display for AlarmError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotDaily => f.write_str("alarm 2 is not set to a daily hours-and-minutes match"),
            Self::Field(e) => write!(f, "alarm 2 {e}"),
        }
    }
}

impl core::error::Error for AlarmError {}

/// Encodes a daily alarm as the three alarm-2 registers, 24-hour mode.
///
/// The result is the payload that follows [`REG_ALARM2_MINUTES`].
#[must_use]
pub const fn encode_daily_alarm(alarm: DailyAlarm) -> [u8; 3] {
    [bin_to_bcd(alarm.minute), bin_to_bcd(alarm.hour), ALARM_MASK]
}

/// Decodes the three alarm-2 registers read from [`REG_ALARM2_MINUTES`].
///
/// # Errors
///
/// Returns [`AlarmError::NotDaily`] unless the mask bits select the daily
/// rate, and [`AlarmError::Field`] for invalid BCD or an out-of-range value.
pub const fn parse_daily_alarm(regs: &[u8; 3]) -> Result<DailyAlarm, AlarmError> {
    let daily = regs[0] & ALARM_MASK == 0 && regs[1] & ALARM_MASK == 0 && regs[2] & ALARM_MASK != 0;
    if !daily {
        return Err(AlarmError::NotDaily);
    }
    let Some(hour) = parse_hours(regs[1] & 0x7F) else {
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

// ─── Status and temperature ─────────────────────────────────────────────────

/// A decoded control / status register ([`REG_STATUS`]).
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

    /// `OSF`: the oscillator is or was stopped, so the time is not
    /// trustworthy until it is set again.
    #[must_use]
    pub const fn oscillator_stopped(&self) -> bool {
        self.bits & STATUS_OSF != 0
    }

    /// `BSY`: a temperature conversion is running.
    #[must_use]
    pub const fn busy(&self) -> bool {
        self.bits & STATUS_BSY != 0
    }

    /// `A2F`: the time matched alarm 2 since the flag was last cleared.
    ///
    /// The flag is set on a match whether or not the alarm interrupt is
    /// enabled.
    #[must_use]
    pub const fn alarm2_fired(&self) -> bool {
        self.bits & STATUS_A2F != 0
    }
}

/// Converts the two temperature registers to hundredths of a degree Celsius.
///
/// The chip reports a 10-bit two's-complement value in 0.25 °C steps,
/// refreshed every 64 seconds.
///
/// ```
/// use tamer::ds3231::parse_temperature;
///
/// assert_eq!(parse_temperature(&[0x19, 0x40]), 2_525);
/// assert_eq!(parse_temperature(&[0xFF, 0xC0]), -25);
/// ```
#[must_use]
pub const fn parse_temperature(regs: &[u8; 2]) -> i16 {
    let quarters = ((regs[0] as i8 as i16) << 2) | (regs[1] >> 6) as i16;
    quarters * 25
}

// ─── Error ──────────────────────────────────────────────────────────────────

/// Error returned by the [`Ds3231`] driver.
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
    ///
    /// A floating bus, or a different device at `0x68` (an MPU6050 answers
    /// there too).
    Time(FieldError),
    /// The alarm-2 registers do not hold a [`DailyAlarm`].
    Alarm(AlarmError),
    /// [`Ds3231::init`] read a set reserved status bit
    /// ([`STATUS_RESERVED`]), which the datasheet shows as `0`, so the device
    /// at this address is taken for something else.
    ///
    /// Nothing was written to it. The check is a heuristic and not yet
    /// confirmed on hardware.
    NotDs3231,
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
            Self::Time(_) | Self::Alarm(_) | Self::NotDs3231 => false,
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
            Self::NotDs3231 => f.write_str("the device at this address is not a DS3231"),
        }
    }
}

// ─── Ds3231 driver ──────────────────────────────────────────────────────────

/// Blocking DS3231 driver over an `embedded_hal` I2C bus.
///
/// The driver owns the bus; hand it back with [`release`](Self::release).
/// On a bus shared with other devices, pass an `embedded-hal-bus` device
/// (ADR-009).
/// All protocol knowledge comes from this module's constants and codecs, so
/// the esp-hal and esp-idf tiers share it unchanged.
///
/// ```
/// use tamer::ds3231::{self, Ds3231};
/// use tamer::mock::{MockI2c, Transaction};
///
/// let script = [Transaction::WriteRead {
///     address: ds3231::I2C_ADDR,
///     write: &[ds3231::REG_SECONDS],
///     response: &[0x30, 0x47, 0x20, 0x04, 0x10, 0x12, 0x26],
/// }];
/// let mut rtc = Ds3231::new(MockI2c::new(&script), ds3231::I2C_ADDR);
/// let now = rtc.datetime().unwrap();
/// assert_eq!((now.hour(), now.minute(), now.second()), (20, 47, 30));
/// rtc.release().done();
/// ```
#[cfg(feature = "hal")]
#[derive(Debug)]
pub struct Ds3231<I2C> {
    i2c: I2C,
    address: u8,
}

#[cfg(feature = "hal")]
impl<I2C> Ds3231<I2C> {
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
impl<I2C: I2c> Ds3231<I2C> {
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

    /// Writes the status register clearing only the flags in `clear`.
    ///
    /// `A1F` and `A2F` ignore a written `1`, so writing `1` to a flag that is
    /// not in `clear` leaves it as it is; `OSF` and `EN32kHz` are written
    /// back as read.
    fn clear_flags(&mut self, clear: u8) -> Result<(), Error<I2C::Error>> {
        let status = self.read_reg(REG_STATUS)?;
        let keep = (status & (STATUS_OSF | STATUS_EN32KHZ)) | STATUS_A2F | STATUS_A1F;
        self.write_reg(REG_STATUS, keep & !clear)
    }

    /// Checks that a DS3231 answers and makes sure the oscillator runs on
    /// battery, then returns the status register.
    ///
    /// Reads registers `0x00` to `0x0F` (calendar to status) in one burst.
    /// The DS3231 has no identity register, and an MPU6050 answers at `0x68`
    /// too, so two plausibility checks run before anything is written: the
    /// reserved status bits ([`STATUS_RESERVED`]) must read `0`, and the
    /// calendar registers must hold a valid date and time.
    /// A device that fails either check is left untouched.
    /// If `EOSC` is set (the oscillator would stop when VCC drops), one write
    /// clears it; otherwise nothing is written.
    /// A missing or miswired device surfaces here as a NACK; see
    /// [`Error::is_nack`].
    ///
    /// The checks are a heuristic: a foreign device can pass them by chance,
    /// and they do not guard the other methods.
    /// A real DS3231 whose calendar registers were filled with nonsense also
    /// fails with [`Error::Time`]; call [`set_datetime`](Self::set_datetime),
    /// then `init` again.
    ///
    /// Check [`Status::oscillator_stopped`] on the result: `true` means the
    /// time must be set before it is used.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails, [`Error::NotDs3231`] if a
    /// reserved status bit is set, or [`Error::Time`] if the calendar
    /// registers are not a valid date and time.
    pub fn init(&mut self) -> Result<Status, Error<I2C::Error>> {
        let mut regs = [0u8; (REG_STATUS + 1) as usize];
        self.i2c
            .write_read(self.address, &[REG_SECONDS], &mut regs)
            .map_err(Error::Bus)?;
        let control = regs[REG_CONTROL as usize];
        let status = regs[REG_STATUS as usize];
        if status & STATUS_RESERVED != 0 {
            return Err(Error::NotDs3231);
        }
        let calendar = [
            regs[0], regs[1], regs[2], regs[3], regs[4], regs[5], regs[6],
        ];
        if let Err(e) = parse_datetime(&calendar) {
            return Err(Error::Time(e));
        }
        if control & CONTROL_EOSC != 0 {
            self.write_reg(REG_CONTROL, control & !CONTROL_EOSC)?;
        }
        Ok(Status::from_bits(status))
    }

    /// Reads the status register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails.
    pub fn status(&mut self) -> Result<Status, Error<I2C::Error>> {
        Ok(Status::from_bits(self.read_reg(REG_STATUS)?))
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

    /// Sets the date and time in one burst write, then clears `OSF`.
    ///
    /// The seconds write restarts the divider chain, so the clock counts from
    /// the start of `time`'s second.
    /// `OSF` is cleared only after the burst succeeded, so a failed burst
    /// leaves the flag as it was: still set on a clock that had lost its
    /// time, still clear on one that was running.
    /// A failed burst may have written some of the registers, so set the time
    /// again after any error.
    /// If the burst succeeds and clearing `OSF` fails, the time is set and
    /// the call still returns the error.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails.
    pub fn set_datetime(&mut self, time: &DateTime) -> Result<(), Error<I2C::Error>> {
        let regs = encode_datetime(time);
        let mut frame = [REG_SECONDS; 8];
        frame[1..].copy_from_slice(&regs);
        self.i2c.write(self.address, &frame).map_err(Error::Bus)?;
        self.clear_flags(STATUS_OSF)
    }

    /// Reads the daily alarm and whether it is enabled.
    ///
    /// One burst read covers the three alarm-2 registers and the control
    /// register; "enabled" is the `A2IE` bit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails, or [`Error::Alarm`] if
    /// the registers do not hold a daily alarm (as after first power-up).
    pub fn daily_alarm(&mut self) -> Result<(DailyAlarm, bool), Error<I2C::Error>> {
        let mut regs = [0u8; 4];
        self.i2c
            .write_read(self.address, &[REG_ALARM2_MINUTES], &mut regs)
            .map_err(Error::Bus)?;
        let alarm = parse_daily_alarm(&[regs[0], regs[1], regs[2]]).map_err(Error::Alarm)?;
        Ok((alarm, regs[3] & CONTROL_A2IE != 0))
    }

    /// Stores the daily alarm and its enabled state in the battery-backed
    /// registers.
    ///
    /// Writes the three alarm-2 registers, then updates the control register:
    /// `INTCN` is set, and `A2IE` follows `enabled`.
    /// With `enabled`, the open-drain INT/SQW pin goes low on a match until
    /// [`clear_alarm`](Self::clear_alarm); leaving the pin unconnected is
    /// fine, the match still shows in [`Status::alarm2_fired`].
    ///
    /// The match flag is not touched: if `A2F` is still set from an earlier
    /// match, enabling pulls INT/SQW low at once, so call
    /// [`clear_alarm`](Self::clear_alarm) first when that match is stale.
    /// Setting `INTCN` turns a configured square-wave output off.
    /// The alarm is written in 24-hour format, like
    /// [`set_datetime`](Self::set_datetime) writes the clock.
    /// Whether it matches while the clock runs in 12-hour mode (left so by
    /// other firmware) is unverified; setting the time first avoids the
    /// question.
    /// The two writes are separate transfers: if the second fails, the new
    /// time is stored and the enable bit is the old one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails.
    pub fn set_daily_alarm(
        &mut self,
        alarm: DailyAlarm,
        enabled: bool,
    ) -> Result<(), Error<I2C::Error>> {
        let regs = encode_daily_alarm(alarm);
        self.i2c
            .write(
                self.address,
                &[REG_ALARM2_MINUTES, regs[0], regs[1], regs[2]],
            )
            .map_err(Error::Bus)?;
        let control = self.read_reg(REG_CONTROL)?;
        let mut next = control | CONTROL_INTCN;
        if enabled {
            next |= CONTROL_A2IE;
        } else {
            next &= !CONTROL_A2IE;
        }
        if next != control {
            self.write_reg(REG_CONTROL, next)?;
        }
        Ok(())
    }

    /// Clears the alarm-2 match flag, which also releases the INT/SQW pin.
    ///
    /// `OSF` and the alarm-1 flag are left as they are.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if a transfer fails.
    pub fn clear_alarm(&mut self) -> Result<(), Error<I2C::Error>> {
        self.clear_flags(STATUS_A2F)
    }

    /// Reads the die temperature in hundredths of a degree Celsius.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Bus`] if the transfer fails.
    pub fn temperature_centi_c(&mut self) -> Result<i16, Error<I2C::Error>> {
        let mut regs = [0u8; 2];
        self.i2c
            .write_read(self.address, &[REG_TEMP_MSB], &mut regs)
            .map_err(Error::Bus)?;
        Ok(parse_temperature(&regs))
    }
}

// ─── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── BCD ─────────────────────────────────────────────────────────────

    #[test]
    fn bcd_round_trips_every_two_digit_value() {
        for v in 0..=99u8 {
            assert_eq!(bcd_to_bin(bin_to_bcd(v)), Some(v));
        }
    }

    #[test]
    fn bcd_rejects_a_nibble_above_nine() {
        assert_eq!(bcd_to_bin(0x0A), None);
        assert_eq!(bcd_to_bin(0xA0), None);
        assert_eq!(bcd_to_bin(0xFF), None);
    }

    #[test]
    fn bin_to_bcd_reduces_values_above_99() {
        assert_eq!(bin_to_bcd(100), 0x00);
        assert_eq!(bin_to_bcd(255), 0x55);
    }

    // ── Calendar ────────────────────────────────────────────────────────

    #[test]
    fn leap_years_follow_the_gregorian_rule() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2026));
        assert!(!is_leap_year(2100));
    }

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(2026, 1), 31);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 4), 30);
        assert_eq!(days_in_month(2026, 0), 0);
        assert_eq!(days_in_month(2026, 13), 0);
    }

    #[test]
    fn weekday_of_known_dates() {
        assert_eq!(Weekday::of(2000, 1, 1), Weekday::Saturday);
        assert_eq!(Weekday::of(2024, 2, 29), Weekday::Thursday);
        assert_eq!(Weekday::of(2026, 12, 10), Weekday::Thursday);
        assert_eq!(Weekday::of(2027, 1, 1), Weekday::Friday);
        assert_eq!(Weekday::of(2099, 12, 31), Weekday::Thursday);
    }

    #[test]
    fn weekday_advances_by_one_across_every_day_of_the_range() {
        let mut expected = Weekday::of(2000, 1, 1).number();
        for year in YEAR_MIN..=YEAR_MAX {
            for month in 1..=12u8 {
                for day in 1..=days_in_month(year, month) {
                    assert_eq!(Weekday::of(year, month, day).number(), expected);
                    expected = expected % 7 + 1;
                }
            }
        }
    }

    #[test]
    fn weekday_does_not_overflow_at_the_year_limit() {
        // The Gregorian calendar repeats every 400 years, so 65535 has the
        // weekdays of 2335: a common year that starts and ends on a Tuesday.
        assert_eq!(Weekday::of(u16::MAX, 1, 1), Weekday::Tuesday);
        assert_eq!(Weekday::of(u16::MAX, 12, 31), Weekday::Tuesday);
        assert_eq!(Weekday::of(2335, 12, 31), Weekday::Tuesday);
        let _ = Weekday::of(u16::MAX, 12, u8::MAX);
        let _ = Weekday::of(0, 1, 1);
    }

    #[test]
    fn weekday_tolerates_an_out_of_range_month() {
        let _ = Weekday::of(2026, 0, 1);
        let _ = Weekday::of(2026, 13, 1);
    }

    #[test]
    fn datetime_rejects_each_field_out_of_range() {
        assert_eq!(DateTime::new(1999, 1, 1, 0, 0, 0), Err(FieldError::Year));
        assert_eq!(DateTime::new(2100, 1, 1, 0, 0, 0), Err(FieldError::Year));
        assert_eq!(DateTime::new(2026, 0, 1, 0, 0, 0), Err(FieldError::Month));
        assert_eq!(DateTime::new(2026, 13, 1, 0, 0, 0), Err(FieldError::Month));
        assert_eq!(DateTime::new(2026, 1, 0, 0, 0, 0), Err(FieldError::Day));
        assert_eq!(DateTime::new(2026, 4, 31, 0, 0, 0), Err(FieldError::Day));
        assert_eq!(DateTime::new(2026, 1, 1, 24, 0, 0), Err(FieldError::Hour));
        assert_eq!(DateTime::new(2026, 1, 1, 0, 60, 0), Err(FieldError::Minute));
        assert_eq!(DateTime::new(2026, 1, 1, 0, 0, 60), Err(FieldError::Second));
    }

    #[test]
    fn datetime_orders_chronologically() {
        let a = DateTime::new(2026, 12, 10, 23, 59, 59).unwrap();
        let b = DateTime::new(2026, 12, 11, 0, 0, 0).unwrap();
        assert!(a < b);
    }

    #[test]
    fn seconds_of_day_endpoints() {
        assert_eq!(
            DateTime::new(2026, 1, 1, 0, 0, 0).unwrap().seconds_of_day(),
            0
        );
        assert_eq!(
            DateTime::new(2026, 1, 1, 23, 59, 59)
                .unwrap()
                .seconds_of_day(),
            86_399
        );
    }

    // ── Calendar codec ──────────────────────────────────────────────────

    #[test]
    fn encode_matches_the_register_layout() {
        let t = DateTime::new(2026, 12, 10, 20, 47, 30).unwrap();
        assert_eq!(
            encode_datetime(&t),
            [0x30, 0x47, 0x20, 0x04, 0x10, 0x12, 0x26]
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
    fn parse_reads_twelve_hour_mode() {
        // 12-hour bit set: 12 AM is midnight, 12 PM is noon, 11 PM is 23.
        let mut regs = encode_datetime(&DateTime::new(2026, 6, 1, 0, 0, 0).unwrap());
        regs[2] = 0x40 | 0x12;
        assert_eq!(parse_datetime(&regs).unwrap().hour(), 0);
        regs[2] = 0x40 | 0x20 | 0x12;
        assert_eq!(parse_datetime(&regs).unwrap().hour(), 12);
        regs[2] = 0x40 | 0x20 | 0x11;
        assert_eq!(parse_datetime(&regs).unwrap().hour(), 23);
        regs[2] = 0x40 | 0x01;
        assert_eq!(parse_datetime(&regs).unwrap().hour(), 1);
        regs[2] = 0x40;
        assert_eq!(parse_datetime(&regs), Err(FieldError::Hour));
        regs[2] = 0x40 | 0x13;
        assert_eq!(parse_datetime(&regs), Err(FieldError::Hour));
    }

    #[test]
    fn parse_ignores_the_weekday_register_and_the_century_bit() {
        let t = DateTime::new(2026, 12, 10, 20, 47, 30).unwrap();
        let mut regs = encode_datetime(&t);
        regs[3] = 0x07;
        regs[5] |= 0x80;
        assert_eq!(parse_datetime(&regs), Ok(t));
    }

    #[test]
    fn parse_accepts_the_power_on_default() {
        // Datasheet power-on state: 00:00:00, day 1, 01/01/00.
        let regs = [0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x00];
        assert_eq!(
            parse_datetime(&regs),
            Ok(DateTime::new(2000, 1, 1, 0, 0, 0).unwrap())
        );
    }

    #[test]
    fn parse_rejects_a_floating_bus() {
        assert!(parse_datetime(&[0xFF; 7]).is_err());
    }

    #[test]
    fn parse_names_the_failing_field() {
        let good = encode_datetime(&DateTime::new(2026, 12, 10, 20, 47, 30).unwrap());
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
    fn parse_rejects_february_30() {
        let regs = [0x00, 0x00, 0x00, 0x01, 0x30, 0x02, 0x26];
        assert_eq!(parse_datetime(&regs), Err(FieldError::Day));
    }

    // ── Daily alarm ─────────────────────────────────────────────────────

    #[test]
    fn daily_alarm_rejects_out_of_range() {
        assert_eq!(DailyAlarm::new(24, 0), Err(FieldError::Hour));
        assert_eq!(DailyAlarm::new(0, 60), Err(FieldError::Minute));
    }

    #[test]
    fn daily_alarm_round_trips_every_minute_of_the_day() {
        for hour in 0..24u8 {
            for minute in 0..60u8 {
                let alarm = DailyAlarm::new(hour, minute).unwrap();
                assert_eq!(parse_daily_alarm(&encode_daily_alarm(alarm)), Ok(alarm));
                assert_eq!(
                    alarm.minute_of_day(),
                    u16::from(hour) * 60 + u16::from(minute)
                );
            }
        }
    }

    #[test]
    fn alarm_power_on_default_is_not_daily() {
        // Datasheet power-on state of the alarm registers is all zero: a
        // date match on day 0, which never fires.
        assert_eq!(
            parse_daily_alarm(&[0x00, 0x00, 0x00]),
            Err(AlarmError::NotDaily)
        );
    }

    #[test]
    fn alarm_other_rates_are_not_daily() {
        // Once per minute: all three mask bits set.
        assert_eq!(
            parse_daily_alarm(&[0x80, 0x80, 0x80]),
            Err(AlarmError::NotDaily)
        );
        // Minutes match only.
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x80, 0x80]),
            Err(AlarmError::NotDaily)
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
    fn alarm_reads_twelve_hour_mode() {
        // 6:30 PM in 12-hour mode.
        assert_eq!(
            parse_daily_alarm(&[0x30, 0x40 | 0x20 | 0x06, 0x80]),
            Ok(DailyAlarm::new(18, 30).unwrap())
        );
    }

    // ── Status and temperature ──────────────────────────────────────────

    #[test]
    fn status_decodes_each_flag() {
        let power_on = Status::from_bits(0x88);
        assert!(power_on.oscillator_stopped());
        assert!(!power_on.busy());
        assert!(!power_on.alarm2_fired());
        assert_eq!(power_on.bits(), 0x88);

        assert!(Status::from_bits(STATUS_BSY).busy());
        assert!(Status::from_bits(STATUS_A2F).alarm2_fired());
        assert!(!Status::from_bits(STATUS_A1F).alarm2_fired());
    }

    #[test]
    fn temperature_quarter_steps_and_sign() {
        assert_eq!(parse_temperature(&[0x00, 0x00]), 0);
        assert_eq!(parse_temperature(&[0x19, 0x00]), 2_500);
        assert_eq!(parse_temperature(&[0x19, 0x40]), 2_525);
        assert_eq!(parse_temperature(&[0x19, 0xC0]), 2_575);
        assert_eq!(parse_temperature(&[0xFF, 0xC0]), -25);
        assert_eq!(parse_temperature(&[0xE7, 0x00]), -2_500);
        // The low six bits of the LSB are not part of the value.
        assert_eq!(parse_temperature(&[0x19, 0x7F]), 2_525);
    }

    #[test]
    fn errors_display_without_panicking() {
        use std::string::ToString;
        assert_eq!(FieldError::Day.to_string(), "day out of range");
        assert!(AlarmError::NotDaily.to_string().contains("not set"));
        assert_eq!(
            AlarmError::Field(FieldError::Hour).to_string(),
            "alarm 2 hour out of range"
        );
    }

    // ── Driver ──────────────────────────────────────────────────────────

    #[cfg(feature = "hal")]
    mod driver {
        use super::*;
        use crate::mock::{MockI2c, MockI2cError, Transaction};

        const A: u8 = I2C_ADDR;

        fn rtc<'a>(script: &'a [Transaction<'a>]) -> Ds3231<MockI2c<'a>> {
            Ds3231::new(MockI2c::new(script), A)
        }

        /// Registers `0x00..=0x0F` of a DS3231 at 2026-12-10 20:47:30 with
        /// the given control and status bytes.
        const fn block(control: u8, status: u8) -> [u8; 16] {
            [
                0x30, 0x47, 0x20, 0x04, 0x10, 0x12, 0x26, // calendar
                0x00, 0x00, 0x00, 0x00, // alarm 1
                0x00, 0x00, 0x00, // alarm 2
                control, status,
            ]
        }

        #[test]
        fn init_reads_one_burst_and_writes_nothing_when_running() {
            let regs = block(0x1C, 0x88);
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_SECONDS],
                response: &regs,
            }];
            let mut rtc = rtc(&script);
            let status = rtc.init().unwrap();
            assert!(status.oscillator_stopped());
            rtc.release().done();
        }

        #[test]
        fn init_clears_eosc_and_keeps_the_other_control_bits() {
            let regs = block(0x9E, 0x08);
            let script = [
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_SECONDS],
                    response: &regs,
                },
                Transaction::Write {
                    address: A,
                    bytes: &[REG_CONTROL, 0x1E],
                },
            ];
            let mut rtc = rtc(&script);
            let status = rtc.init().unwrap();
            assert!(!status.oscillator_stopped());
            rtc.release().done();
        }

        #[test]
        fn init_reports_a_failed_eosc_write() {
            let regs = block(0x9C, 0x08);
            let script = [
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_SECONDS],
                    response: &regs,
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.init(), Err(Error::Bus(MockI2cError::bus())));
            rtc.release().done();
        }

        #[test]
        fn init_writes_nothing_when_a_reserved_status_bit_is_set() {
            // EOSC reads set, so a DS3231 would get a control write; the
            // script holds none, so a write would panic the mock.
            for reserved in [0x10, 0x20, 0x40] {
                let regs = block(0x9C, 0x08 | reserved);
                let script = [Transaction::WriteRead {
                    address: A,
                    write: &[REG_SECONDS],
                    response: &regs,
                }];
                let mut rtc = rtc(&script);
                let err = rtc.init().unwrap_err();
                assert_eq!(err, Error::NotDs3231);
                assert!(!err.is_nack());
                rtc.release().done();
            }
        }

        #[test]
        fn init_writes_nothing_when_the_calendar_is_not_a_time() {
            let mut regs = block(0x9C, 0x08);
            regs[5] = 0x13;
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_SECONDS],
                response: &regs,
            }];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.init(), Err(Error::Time(FieldError::Month)));
            rtc.release().done();
        }

        #[test]
        fn init_takes_a_floating_bus_for_a_foreign_device() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_SECONDS],
                response: &[0xFF; 16],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.init(), Err(Error::NotDs3231));
            rtc.release().done();
        }

        #[test]
        fn init_nack_keeps_the_bus_error() {
            let script = [Transaction::Error(MockI2cError::nack())];
            let mut rtc = rtc(&script);
            let err = rtc.init().unwrap_err();
            assert!(err.is_nack());
            assert_eq!(err, Error::Bus(MockI2cError::nack()));
            rtc.release().done();
        }

        #[test]
        fn a_bus_fault_is_not_a_nack() {
            let script = [Transaction::Error(MockI2cError::bus())];
            let mut rtc = rtc(&script);
            assert!(!rtc.status().unwrap_err().is_nack());
            rtc.release().done();
        }

        #[test]
        fn datetime_reads_one_burst() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_SECONDS],
                response: &[0x30, 0x47, 0x20, 0x04, 0x10, 0x12, 0x26],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.datetime(),
                Ok(DateTime::new(2026, 12, 10, 20, 47, 30).unwrap())
            );
            rtc.release().done();
        }

        #[test]
        fn datetime_reports_garbage_as_a_time_error() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_SECONDS],
                response: &[0xFF; 7],
            }];
            let mut rtc = rtc(&script);
            let err = rtc.datetime().unwrap_err();
            assert!(matches!(err, Error::Time(_)));
            assert!(!err.is_nack());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_bursts_then_clears_only_osf() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_SECONDS, 0x30, 0x47, 0x20, 0x04, 0x10, 0x12, 0x26],
                },
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_STATUS],
                    response: &[0x8A],
                },
                // OSF cleared; EN32kHz kept; A1F / A2F written as 1 (no change).
                Transaction::Write {
                    address: A,
                    bytes: &[REG_STATUS, 0x0B],
                },
            ];
            let mut rtc = rtc(&script);
            rtc.set_datetime(&DateTime::new(2026, 12, 10, 20, 47, 30).unwrap())
                .unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_datetime_leaves_osf_standing_when_the_burst_fails() {
            // Only the failing burst is scripted: a status write after it
            // would exhaust the script and panic the mock.
            let script = [Transaction::Error(MockI2cError::bus())];
            let mut rtc = rtc(&script);
            assert!(rtc
                .set_datetime(&DateTime::new(2026, 1, 1, 0, 0, 0).unwrap())
                .is_err());
            rtc.release().done();
        }

        #[test]
        fn set_datetime_reports_a_failed_flag_clear_after_the_burst() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_SECONDS, 0x00, 0x00, 0x00, 0x04, 0x01, 0x01, 0x26],
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.set_datetime(&DateTime::new(2026, 1, 1, 0, 0, 0).unwrap()),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn set_datetime_reports_a_failed_status_write_after_the_burst() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_SECONDS, 0x00, 0x00, 0x00, 0x04, 0x01, 0x01, 0x26],
                },
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_STATUS],
                    response: &[0x88],
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.set_datetime(&DateTime::new(2026, 1, 1, 0, 0, 0).unwrap()),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn daily_alarm_reads_registers_and_enable_bit() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_ALARM2_MINUTES],
                response: &[0x30, 0x06, 0x80, 0x1E],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.daily_alarm(),
                Ok((DailyAlarm::new(6, 30).unwrap(), true))
            );
            rtc.release().done();
        }

        #[test]
        fn daily_alarm_disabled_when_a2ie_is_clear() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_ALARM2_MINUTES],
                response: &[0x30, 0x06, 0x80, 0x1C],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.daily_alarm(),
                Ok((DailyAlarm::new(6, 30).unwrap(), false))
            );
            rtc.release().done();
        }

        #[test]
        fn daily_alarm_on_a_fresh_chip_is_an_alarm_error() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_ALARM2_MINUTES],
                response: &[0x00, 0x00, 0x00, 0x1C],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.daily_alarm(), Err(Error::Alarm(AlarmError::NotDaily)));
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_enabled_sets_a2ie() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_ALARM2_MINUTES, 0x30, 0x06, 0x80],
                },
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_CONTROL],
                    response: &[0x1C],
                },
                Transaction::Write {
                    address: A,
                    bytes: &[REG_CONTROL, 0x1E],
                },
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(DailyAlarm::new(6, 30).unwrap(), true)
                .unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_disabled_clears_a2ie_and_sets_intcn() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_ALARM2_MINUTES, 0x00, 0x07, 0x80],
                },
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_CONTROL],
                    response: &[0x1A],
                },
                Transaction::Write {
                    address: A,
                    bytes: &[REG_CONTROL, 0x1C],
                },
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(DailyAlarm::new(7, 0).unwrap(), false)
                .unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_skips_the_control_write_when_unchanged() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_ALARM2_MINUTES, 0x30, 0x06, 0x80],
                },
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_CONTROL],
                    response: &[0x1E],
                },
            ];
            let mut rtc = rtc(&script);
            rtc.set_daily_alarm(DailyAlarm::new(6, 30).unwrap(), true)
                .unwrap();
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_reports_a_failed_control_read_after_the_alarm_write() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_ALARM2_MINUTES, 0x30, 0x06, 0x80],
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.set_daily_alarm(DailyAlarm::new(6, 30).unwrap(), true),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn set_daily_alarm_reports_a_failed_control_write() {
            let script = [
                Transaction::Write {
                    address: A,
                    bytes: &[REG_ALARM2_MINUTES, 0x30, 0x06, 0x80],
                },
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_CONTROL],
                    response: &[0x1C],
                },
                Transaction::Error(MockI2cError::bus()),
            ];
            let mut rtc = rtc(&script);
            assert_eq!(
                rtc.set_daily_alarm(DailyAlarm::new(6, 30).unwrap(), true),
                Err(Error::Bus(MockI2cError::bus()))
            );
            rtc.release().done();
        }

        #[test]
        fn clear_alarm_keeps_osf_and_alarm_one() {
            let script = [
                Transaction::WriteRead {
                    address: A,
                    write: &[REG_STATUS],
                    response: &[0x8B],
                },
                // A2F cleared; OSF and EN32kHz as read; A1F written as 1.
                Transaction::Write {
                    address: A,
                    bytes: &[REG_STATUS, 0x89],
                },
            ];
            let mut rtc = rtc(&script);
            rtc.clear_alarm().unwrap();
            rtc.release().done();
        }

        #[test]
        fn temperature_reads_two_registers() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_TEMP_MSB],
                response: &[0x19, 0x40],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.temperature_centi_c(), Ok(2_525));
            rtc.release().done();
        }

        #[test]
        fn temperature_below_zero_through_the_driver() {
            let script = [Transaction::WriteRead {
                address: A,
                write: &[REG_TEMP_MSB],
                response: &[0xFF, 0xC0],
            }];
            let mut rtc = rtc(&script);
            assert_eq!(rtc.temperature_centi_c(), Ok(-25));
            rtc.release().done();
        }

        #[test]
        fn driver_error_displays() {
            use std::string::ToString;
            let e: Error<MockI2cError> = Error::NotDs3231;
            assert_eq!(e.to_string(), "the device at this address is not a DS3231");
            let e: Error<MockI2cError> = Error::Time(FieldError::Month);
            assert_eq!(
                e.to_string(),
                "calendar registers invalid: month out of range"
            );
        }
    }
}
