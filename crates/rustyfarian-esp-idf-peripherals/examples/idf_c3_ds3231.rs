//! ESP32-C3 — DS3231 Real-Time Clock (ESP-IDF / std)
//!
//! EXPERIMENTAL: not yet run on hardware.
//!
//! Reads a DS3231 real-time clock over I2C and logs the date, time, weekday and
//! die temperature once per second.
//! When the oscillator was stopped (a fresh or dead cell) it sets the clock to
//! 2026-01-01 12:00:00 first.
//! Set `FORCE_SET` and rebuild to write that time even when the clock runs, for
//! example when other firmware left the module in 12-hour mode: a 12-hour clock
//! gets a 24-hour alarm, whose match is unverified (see
//! `docs/features/ds3231-v1.md`).
//! It also arms the daily Alarm 2 two minutes ahead and logs a line when the
//! match flag is set.
//!
//! `tamer` owns everything that can be host-tested: the plausibility checks and
//! the oscillator start ([`Ds3231::init`]), the BCD calendar codec, the alarm
//! registers and the temperature conversion.
//! This example owns only the hardware: the I2C bus, the delay and the
//! log output.
//! No I2C bus error panics; init failures log a hint and park the board,
//! read failures are logged once per run via `OnceLatch`.
//!
//! Temperature is in fixed point (hundredths of a degree), so no floating-point
//! formatting is linked in.
//! The weekday comes from `tamer` and is named by a local `match`.
//!
//! ## Components
//!
//! - ESP32-C3 development board (e.g. ESP32-C3 SuperMini)
//! - 1 × DS3231 module (e.g. ZS-042, 3.3 V I2C, with a rechargeable LIR2032 cell)
//! - jumper wires
//!
//! ## Wiring
//!
//! ```text
//! ZS-042     ESP32-C3
//! ------     --------
//! VCC        3V3
//! GND        GND
//! SDA        GPIO 6
//! SCL        GPIO 7
//! SQW        (unconnected)
//! 32K        (unconnected)
//! ```
//!
//! This is the shared I2C0 bus of ADR-004 (SDA GPIO 6, SCL GPIO 7, 100 kHz;
//! pins per ADR-012).
//! The alarm flag is polled over I2C, so SQW stays unconnected.
//! The module has pull-ups; add 4.7 kΩ to 3V3 on SDA/SCL only if yours lacks them.
//! The DS3231 answers at the fixed address 0x68, as does an MPU6050; the I2C
//! pogo header carries one module at a time.
//! Run `idf_c3_i2c_scan` first if the clock does not answer.
//!
//! The ZS-042 charges its cell through a diode and a resistor.
//! That suits a rechargeable LIR2032 and is unsafe for a non-rechargeable CR2032.
//! Fit a LIR2032, or remove the charging diode before fitting a CR2032.
//! See `docs/hardware-setup.md`.
//!
//! ## Expected output
//!
//! ```text
//! DS3231 OK at address 0x68, T: 23.25 degC
//! alarm set for 12:02
//! 2026-01-01 12:00:05 Thu  T: 23.25 degC
//! ALARM 12:02 at 12:02:00
//! ```
//!
//! ## Build
//!
//! ```sh
//! just build-example idf_c3_ds3231
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash idf_c3_ds3231
//! ```

use esp_idf_hal::{
    delay::FreeRtos,
    i2c::{config::Config, I2cDriver},
    peripherals::Peripherals,
    units::FromValueType,
};
use tamer::ds3231::{DailyAlarm, DateTime, Ds3231, Error, Weekday, I2C_ADDR};
use tamer::latch::OnceLatch;

/// Clock address: fixed at 0x68 by the DS3231.
const ADDRESS: u8 = I2C_ADDR;
/// Pause between clock polls in milliseconds.
const POLL_MS: u32 = 250;
/// Minutes ahead of the current time at which the daily alarm is set.
const ALARM_AHEAD_MIN: u16 = 2;
/// Write the start time even when the clock runs (rebuild to use).
///
/// For a module left in 12-hour mode by other firmware, or to recover from an
/// unreadable calendar (`Error::Time`) on a real DS3231.
const FORCE_SET: bool = false;

/// Parks the task forever so the watchdog-friendly idle loop keeps the log readable.
fn park() -> ! {
    loop {
        FreeRtos::delay_ms(1000);
    }
}

/// Three-letter weekday name; `Weekday` has no `Display`.
fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    }
}

fn main() -> anyhow::Result<()> {
    esp_idf_hal::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let Some(peripherals) = Peripherals::take().ok() else {
        log::warn!("peripherals already taken");
        park();
    };
    let config = Config::new().baudrate(100.kHz().into());
    let i2c = match I2cDriver::new(
        peripherals.i2c0,
        peripherals.pins.gpio6,
        peripherals.pins.gpio7,
        &config,
    ) {
        Ok(i2c) => i2c,
        Err(e) => {
            log::warn!("I2C bus setup failed: {:?}", e);
            park();
        }
    };

    // Time written to a fresh or dead clock: 2026-01-01 12:00:00, a Thursday.
    let start = match DateTime::new(2026, 1, 1, 12, 0, 0) {
        Ok(start) => start,
        Err(e) => {
            log::warn!("invalid start time: {}", e);
            park();
        }
    };

    let mut rtc = Ds3231::new(i2c, ADDRESS);
    let mut result = rtc.init();
    // A fresh or dead cell reads the valid power-on calendar and takes the
    // oscillator-stopped path below, so an unreadable calendar is in practice a
    // foreign device at 0x68: never write to it unless `FORCE_SET` says so.
    if let Err(Error::Time(_)) = result {
        if FORCE_SET {
            result = match rtc.set_datetime(&start) {
                Ok(()) => {
                    log::info!("calendar invalid: clock set to 2026-01-01 12:00:00");
                    rtc.init()
                }
                Err(e) => Err(e),
            };
        } else {
            log::warn!(
                "calendar unreadable at 0x{:02X}: not a DS3231 (an MPU6050 answers there too), \
                 or a corrupt calendar: set FORCE_SET and rebuild",
                ADDRESS
            );
            park();
        }
    }
    let status = match result {
        Ok(status) => status,
        Err(e) => {
            if e.is_nack() {
                log::warn!(
                    "no DS3231 answered at 0x{:02X}: check VCC/GND, SDA=GPIO6 and SCL=GPIO7",
                    ADDRESS
                );
            } else if matches!(e, Error::NotDs3231) {
                log::warn!(
                    "another device at 0x{:02X} (MPU6050?), not a DS3231",
                    ADDRESS
                );
            } else if matches!(e, Error::Bus(_)) {
                log::warn!("bus fault: {} — check pull-ups / shorted lines", e);
            } else {
                log::warn!("DS3231 init failed: {}", e);
            }
            park();
        }
    };
    if status.oscillator_stopped() || FORCE_SET {
        match rtc.set_datetime(&start) {
            Ok(()) if status.oscillator_stopped() => {
                log::info!("time lost: clock set to 2026-01-01 12:00:00")
            }
            Ok(()) => log::info!("forced: clock set to 2026-01-01 12:00:00"),
            Err(e) => {
                log::warn!("DS3231 init failed: {}", e);
                park();
            }
        }
    }

    let now = match rtc.datetime() {
        Ok(now) => now,
        Err(e) => {
            log::warn!("DS3231 init failed: {}", e);
            park();
        }
    };
    match rtc.temperature_centi_c() {
        Ok(t) => {
            let sign = if t < 0 { "-" } else { "" };
            let t_abs = t.unsigned_abs();
            log::info!(
                "DS3231 OK at address 0x{:02X}, T: {}{}.{:02} degC",
                ADDRESS,
                sign,
                t_abs / 100,
                t_abs % 100
            );
        }
        Err(e) => {
            log::warn!("DS3231 init failed: {}", e);
            park();
        }
    }

    // Alarm 2 matches at second 00 of the set minute; two minutes ahead avoids
    // racing the :59 rollover.
    let minute_of_day =
        (u16::from(now.hour()) * 60 + u16::from(now.minute()) + ALARM_AHEAD_MIN) % 1440;
    let alarm = match DailyAlarm::new((minute_of_day / 60) as u8, (minute_of_day % 60) as u8) {
        Ok(alarm) => alarm,
        Err(e) => {
            log::warn!("DS3231 init failed: {}", e);
            park();
        }
    };
    // Clear after arming: a stale match flag would fire at once.
    if let Err(e) = rtc
        .set_daily_alarm(alarm, true)
        .and_then(|()| rtc.clear_alarm())
    {
        log::warn!("DS3231 init failed: {}", e);
        park();
    }
    log::info!("alarm set for {:02}:{:02}", alarm.hour(), alarm.minute());

    let mut read_failed = OnceLatch::new();
    let mut last_second = u8::MAX;
    // Clock time of the latest successful read, for the ALARM line.
    let mut clock = (0u8, 0u8, 0u8);
    loop {
        let mut ok = true;
        match rtc.datetime() {
            Ok(now) => {
                clock = (now.hour(), now.minute(), now.second());
                if now.second() != last_second {
                    last_second = now.second();
                    match rtc.temperature_centi_c() {
                        Ok(t) => {
                            // Fixed-point print: split the magnitude so -0.05 keeps its sign.
                            let sign = if t < 0 { "-" } else { "" };
                            let t_abs = t.unsigned_abs();
                            log::info!(
                                "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}  T: {}{}.{:02} degC",
                                now.year(),
                                now.month(),
                                now.day(),
                                now.hour(),
                                now.minute(),
                                now.second(),
                                weekday_name(now.weekday()),
                                sign,
                                t_abs / 100,
                                t_abs % 100
                            );
                        }
                        Err(e) => {
                            ok = false;
                            if read_failed.trip() {
                                log::warn!("read failed: {}", e);
                            }
                        }
                    }
                }
            }
            Err(e) => {
                ok = false;
                if read_failed.trip() {
                    log::warn!("read failed: {}", e);
                }
            }
        }
        // `daily_alarm()` reports the enable bit; the match flag is in the status.
        match rtc.status() {
            Ok(status) => {
                if status.alarm2_fired() {
                    log::info!(
                        "ALARM {:02}:{:02} at {:02}:{:02}:{:02}",
                        alarm.hour(),
                        alarm.minute(),
                        clock.0,
                        clock.1,
                        clock.2
                    );
                    if let Err(e) = rtc.clear_alarm() {
                        ok = false;
                        if read_failed.trip() {
                            log::warn!("read failed: {}", e);
                        }
                    }
                }
            }
            Err(e) => {
                ok = false;
                if read_failed.trip() {
                    log::warn!("read failed: {}", e);
                }
            }
        }
        if ok && read_failed.rearm() {
            log::info!("read recovered");
        }
        FreeRtos::delay_ms(POLL_MS);
    }
}
