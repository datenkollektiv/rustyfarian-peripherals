//! Chip-independent calendar types shared by the real-time-clock modules.
//!
//! Holds the validated [`DateTime`] (`2000-01-01` to `2099-12-31`, ISO
//! weekday), the minute-resolution [`DailyAlarm`], the BCD helpers and the
//! Gregorian leap-year and month-length arithmetic.
//! [`next_minute_alarm`](crate::calendar::next_minute_alarm) returns the daily
//! alarm for the minute after a [`DateTime`].
//! It is compiled when either the `ds3231` or the `rx8130` feature is
//! enabled, so each clock module shares one definition and a build with a
//! single clock still carries the same types.
//!
//! Everything here is pure integer arithmetic: no I2C, no HAL, no floating
//! point, no allocation.
//!
//! ```
//! use tamer::calendar::{DateTime, Weekday};
//!
//! let t = DateTime::new(2026, 12, 10, 20, 47, 30).unwrap();
//! assert_eq!(t.weekday(), Weekday::Thursday);
//! ```

/// First year the two-digit years register maps to.
pub const YEAR_MIN: u16 = 2000;

/// Last year the two-digit years register maps to.
pub const YEAR_MAX: u16 = 2099;

/// Decodes one binary-coded-decimal byte, or `None` if a nibble exceeds 9.
///
/// ```
/// use tamer::calendar::bcd_to_bin;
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
/// use tamer::calendar::bin_to_bcd;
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
    /// Weekday register does not name exactly one valid day.
    ///
    /// Only chips that keep the weekday as its own register can report this.
    Weekday,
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
            Self::Weekday => "weekday",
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
/// use tamer::calendar::{DateTime, FieldError};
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

/// A wake time that repeats every day, at minute resolution.
///
/// Each clock module stores it in its own alarm registers.
///
/// ```
/// use tamer::calendar::DailyAlarm;
///
/// let alarm = DailyAlarm::new(6, 30).unwrap();
/// assert_eq!((alarm.hour(), alarm.minute()), (6, 30));
/// assert_eq!(alarm.minute_of_day(), 390);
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

    /// Builds a daily alarm from minutes since midnight.
    ///
    /// The inverse of [`minute_of_day`](Self::minute_of_day): `0..=1439` gives
    /// hour `m / 60` and minute `m % 60`.
    ///
    /// # Errors
    ///
    /// Returns [`FieldError::Hour`] for `1440` or more, which names hour 24 or
    /// later.
    ///
    /// ```
    /// use tamer::calendar::{DailyAlarm, FieldError};
    ///
    /// let alarm = DailyAlarm::from_minute_of_day(390).unwrap();
    /// assert_eq!((alarm.hour(), alarm.minute()), (6, 30));
    /// assert_eq!(DailyAlarm::from_minute_of_day(1440), Err(FieldError::Hour));
    /// ```
    pub const fn from_minute_of_day(minute_of_day: u16) -> Result<Self, FieldError> {
        if minute_of_day >= MINUTES_PER_DAY {
            return Err(FieldError::Hour);
        }
        // Both quotients are below 60 and 24, so the casts cannot truncate.
        Ok(Self {
            hour: (minute_of_day / 60) as u8,
            minute: (minute_of_day % 60) as u8,
        })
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

/// Last second of a minute in which an alarm for the next minute can still be
/// written safely.
const LAST_ARM_SECOND: u8 = 57;
const MINUTES_PER_DAY: u16 = 24 * 60;

/// The daily alarm for the minute after `time`, or `None` in the last seconds of a minute.
///
/// A daily alarm holds hour and minute only and fires every day when the clock reaches that minute, at second 00.
/// The result is never the current minute, which would not fire for 24 hours.
/// 23:59 rolls to 00:00; the date plays no part.
/// From second 58 on it returns `None`: the write might not land before the match at second 00, and the alarm would be missed.
///
/// ```
/// use tamer::calendar::{next_minute_alarm, DateTime};
///
/// let now = DateTime::new(2026, 12, 9, 12, 30, 0).unwrap();
/// let alarm = next_minute_alarm(&now).unwrap();
/// assert_eq!((alarm.hour(), alarm.minute()), (12, 31));
/// ```
#[must_use]
pub fn next_minute_alarm(time: &DateTime) -> Option<DailyAlarm> {
    if time.second() > LAST_ARM_SECOND {
        return None;
    }
    let next = u16::from(time.hour()) * 60 + u16::from(time.minute()) + 1;
    DailyAlarm::from_minute_of_day(next % MINUTES_PER_DAY).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u8, m: u8, s: u8) -> DateTime {
        DateTime::new(2026, 12, 9, h, m, s).unwrap()
    }

    fn hm(a: Option<DailyAlarm>) -> Option<(u8, u8)> {
        a.map(|a| (a.hour(), a.minute()))
    }

    #[test]
    fn plain_minute() {
        assert_eq!(hm(next_minute_alarm(&at(12, 30, 0))), Some((12, 31)));
    }

    #[test]
    fn hour_rolls_over() {
        assert_eq!(hm(next_minute_alarm(&at(12, 59, 0))), Some((13, 0)));
    }

    #[test]
    fn midnight_rolls_over() {
        assert_eq!(hm(next_minute_alarm(&at(23, 59, 0))), Some((0, 0)));
    }

    #[test]
    fn after_midnight() {
        assert_eq!(hm(next_minute_alarm(&at(0, 0, 0))), Some((0, 1)));
    }

    #[test]
    fn date_plays_no_part() {
        let t = DateTime::new(2026, 12, 31, 23, 59, 0).unwrap();
        assert_eq!(hm(next_minute_alarm(&t)), Some((0, 0)));
    }

    #[test]
    fn seconds_up_to_57_do_not_change_the_result() {
        for s in 0..=57 {
            assert_eq!(hm(next_minute_alarm(&at(12, 30, s))), Some((12, 31)));
        }
    }

    #[test]
    fn second_57_arms_second_58_does_not() {
        assert!(next_minute_alarm(&at(12, 30, 57)).is_some());
        assert!(next_minute_alarm(&at(12, 30, 58)).is_none());
    }

    #[test]
    fn last_seconds_refuse() {
        assert!(next_minute_alarm(&at(12, 30, 59)).is_none());
        assert!(next_minute_alarm(&at(23, 59, 58)).is_none());
    }

    #[test]
    fn every_minute_of_the_day() {
        for m in 0..1440u16 {
            let t = at((m / 60) as u8, (m % 60) as u8, 0);
            let a = next_minute_alarm(&t).unwrap();
            assert_eq!(a.minute_of_day(), (m + 1) % 1440);
            assert_ne!(a.minute_of_day(), m);
        }
    }

    #[test]
    fn from_minute_of_day_bounds() {
        let first = DailyAlarm::from_minute_of_day(0).unwrap();
        assert_eq!((first.hour(), first.minute()), (0, 0));
        let last = DailyAlarm::from_minute_of_day(1439).unwrap();
        assert_eq!((last.hour(), last.minute()), (23, 59));
        assert_eq!(DailyAlarm::from_minute_of_day(1440), Err(FieldError::Hour));
        assert_eq!(
            DailyAlarm::from_minute_of_day(u16::MAX),
            Err(FieldError::Hour)
        );
    }

    #[test]
    fn from_minute_of_day_round_trips() {
        for m in 0..1440u16 {
            let alarm = DailyAlarm::from_minute_of_day(m).unwrap();
            assert_eq!(alarm.minute_of_day(), m);
        }
    }

    #[test]
    fn bcd_round_trips_every_value() {
        for value in 0..=99u8 {
            assert_eq!(bcd_to_bin(bin_to_bcd(value)), Some(value));
        }
        assert_eq!(bin_to_bcd(100), 0x00);
        assert_eq!(bin_to_bcd(159), 0x59);
    }

    #[test]
    fn bcd_rejects_invalid_nibbles() {
        assert_eq!(bcd_to_bin(0x0A), None);
        assert_eq!(bcd_to_bin(0xA0), None);
        assert_eq!(bcd_to_bin(0xFF), None);
        assert_eq!(bcd_to_bin(0x99), Some(99));
    }

    #[test]
    fn leap_years_follow_the_gregorian_rule() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2100));
        assert!(!is_leap_year(2023));
    }

    #[test]
    fn month_lengths() {
        let common = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        for (i, days) in common.iter().enumerate() {
            let month = i as u8 + 1;
            assert_eq!(days_in_month(2023, month), *days);
        }
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2024, 0), 0);
        assert_eq!(days_in_month(2024, 13), 0);
    }

    #[test]
    fn weekday_of_known_dates() {
        assert_eq!(Weekday::of(2000, 1, 1), Weekday::Saturday);
        assert_eq!(Weekday::of(2026, 12, 10), Weekday::Thursday);
        assert_eq!(Weekday::of(2024, 2, 29), Weekday::Thursday);
        assert_eq!(Weekday::of(2099, 12, 31), Weekday::Thursday);
        assert_eq!(Weekday::Monday.number(), 1);
        assert_eq!(Weekday::Sunday.number(), 7);
    }

    #[test]
    fn datetime_accepts_the_bounds() {
        let first = DateTime::new(YEAR_MIN, 1, 1, 0, 0, 0).unwrap();
        let last = DateTime::new(YEAR_MAX, 12, 31, 23, 59, 59).unwrap();
        assert!(first < last);
        assert_eq!(last.seconds_of_day(), 86_399);
        assert_eq!(last.weekday(), Weekday::of(2099, 12, 31));
    }

    #[test]
    fn datetime_names_the_failing_field() {
        assert_eq!(DateTime::new(1999, 1, 1, 0, 0, 0), Err(FieldError::Year));
        assert_eq!(DateTime::new(2100, 1, 1, 0, 0, 0), Err(FieldError::Year));
        assert_eq!(DateTime::new(2026, 0, 1, 0, 0, 0), Err(FieldError::Month));
        assert_eq!(DateTime::new(2026, 13, 1, 0, 0, 0), Err(FieldError::Month));
        assert_eq!(DateTime::new(2026, 4, 31, 0, 0, 0), Err(FieldError::Day));
        assert_eq!(DateTime::new(2026, 4, 0, 0, 0, 0), Err(FieldError::Day));
        assert_eq!(DateTime::new(2027, 2, 29, 0, 0, 0), Err(FieldError::Day));
        assert!(DateTime::new(2028, 2, 29, 0, 0, 0).is_ok());
        assert_eq!(DateTime::new(2026, 1, 1, 24, 0, 0), Err(FieldError::Hour));
        assert_eq!(DateTime::new(2026, 1, 1, 0, 60, 0), Err(FieldError::Minute));
        assert_eq!(DateTime::new(2026, 1, 1, 0, 0, 60), Err(FieldError::Second));
    }

    #[test]
    fn datetime_reports_the_first_bad_field() {
        assert_eq!(
            DateTime::new(1999, 13, 32, 24, 60, 60),
            Err(FieldError::Year)
        );
        assert_eq!(
            DateTime::new(2026, 13, 32, 24, 60, 60),
            Err(FieldError::Month)
        );
    }

    #[test]
    fn daily_alarm_validates_and_reports() {
        assert_eq!(DailyAlarm::new(24, 0), Err(FieldError::Hour));
        assert_eq!(DailyAlarm::new(0, 60), Err(FieldError::Minute));
        let alarm = DailyAlarm::new(23, 59).unwrap();
        assert_eq!((alarm.hour(), alarm.minute()), (23, 59));
        assert_eq!(alarm.minute_of_day(), 1439);
    }

    #[test]
    fn field_error_displays() {
        extern crate std;
        use std::string::ToString;
        assert_eq!(FieldError::Year.to_string(), "year out of range");
        assert_eq!(FieldError::Second.to_string(), "second out of range");
        assert_eq!(FieldError::Weekday.to_string(), "weekday out of range");
    }
}
