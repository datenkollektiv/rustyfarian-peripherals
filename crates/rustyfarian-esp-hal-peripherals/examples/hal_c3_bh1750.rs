//! ESP32-C3 — BH1750 Ambient Light
//!
//! EXPERIMENTAL: not yet run on hardware.
//!
//! Reads a BH1750 (GY-302 module) over I2C in continuous high-resolution mode
//! and prints the illuminance once per second.
//!
//! `tamer` owns everything that can be host-tested: the opcodes, the
//! continuous-mode start and read ([`Bh1750::start_continuous`],
//! [`Bh1750::read`]) and the count-to-lux conversion.
//! This example owns only the hardware: the I2C bus, the delay and the
//! console output.
//! No I2C bus error panics; start failures print a hint and park the board,
//! read failures are printed once per run via `OnceLatch`.
//!
//! Continuous mode is used on purpose: the first measurement opcode is the only
//! write, with no `POWER_ON` before it.
//! Whether the sensor starts that way is an open hardware question.
//! Values are in fixed point (tenths of a lux), so no floating-point formatting
//! is linked in.
//!
//! ## Components
//!
//! - ESP32-C3 development board (e.g. ESP32-C3 SuperMini)
//! - 1 × BH1750 breakout module (GY-302, 3.3 V I2C)
//! - jumper wires
//!
//! ## Wiring
//!
//! ```text
//! GY-302     ESP32-C3
//! ------     --------
//! VCC        3V3
//! GND        GND
//! SDA        GPIO 6
//! SCL        GPIO 7
//! ADDR       GND or unconnected (address 0x23; tie to 3V3 for 0x5C)
//! ```
//!
//! This is the shared I2C0 bus of ADR-004 (SDA GPIO 6, SCL GPIO 7, 100 kHz;
//! pins per ADR-012).
//! Add 4.7 kΩ pull-ups to 3V3 on SDA/SCL if the module lacks them.
//! With ADDR high, set `ADDRESS` to `bh1750::I2C_ADDR_ALT` and rebuild.
//! Run `hal_c3_i2c_scan` first if the sensor does not answer.
//!
//! ## Expected output
//!
//! ```text
//! BH1750 OK at address 0x23
//! L: 123.4 lx
//! ```
//!
//! A reading at the top of the range ends in ` (saturated)`.
//!
//! ## Build
//!
//! ```sh
//! just build-example hal_c3_bh1750
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash hal_c3_bh1750
//! ```

#![no_std]
#![no_main]

esp_bootloader_esp_idf::esp_app_desc!();

use esp_hal::{
    delay::Delay,
    i2c::master::{Config, I2c},
    main,
    time::Rate,
};
use esp_println::println;
use tamer::bh1750::{Bh1750, Error, Resolution, I2C_ADDR, I2C_ADDR_ALT};
use tamer::latch::OnceLatch;

/// Sensor address: ADDR low gives 0x23 (`I2C_ADDR`), ADDR high gives 0x5C (`I2C_ADDR_ALT`).
const ADDRESS: u8 = I2C_ADDR;
/// Pause between readings in milliseconds.
const PERIOD_MS: u32 = 1000;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC: {}", info);
    loop {}
}

/// Idle forever so a failed bring-up stays visible instead of reboot-looping.
fn park(delay: &Delay) -> ! {
    loop {
        delay.delay_millis(1000u32);
    }
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let delay = Delay::new();

    let i2c = match I2c::new(
        peripherals.I2C0,
        Config::default().with_frequency(Rate::from_khz(100)),
    ) {
        Ok(i2c) => i2c.with_sda(peripherals.GPIO6).with_scl(peripherals.GPIO7),
        Err(e) => {
            println!("invalid I2C configuration: {:?}", e);
            park(&delay);
        }
    };

    let mut sensor = Bh1750::new(i2c, ADDRESS);
    if let Err(e) = sensor.start_continuous(Resolution::High) {
        if e.is_nack() {
            println!(
                "no BH1750 answered at 0x{:02X}: check VCC/GND, SDA=GPIO6, SCL=GPIO7 \
                 and ADDR (ADDR high means address 0x{:02X}: try I2C_ADDR_ALT)",
                ADDRESS, I2C_ADDR_ALT
            );
        } else if matches!(e, Error::Bus(_)) {
            println!("bus fault: {} — check pull-ups / shorted lines", e);
        } else {
            println!("BH1750 start failed: {}", e);
        }
        park(&delay);
    }
    println!("BH1750 OK at address 0x{:02X}", ADDRESS);
    // The first read after the start can be 0 or stale: wait one full conversion.
    delay.delay_millis(Resolution::High.max_duration_ms());

    let mut read_failed = OnceLatch::new();
    loop {
        match sensor.read() {
            Ok(reading) => {
                if read_failed.rearm() {
                    // A re-plugged module comes back powered down: start again
                    // and wait one full conversion before the next read.
                    match sensor.start_continuous(Resolution::High) {
                        Ok(()) => {
                            delay.delay_millis(Resolution::High.max_duration_ms());
                            println!("read recovered, measurement restarted");
                        }
                        Err(e) => println!("read recovered, restart failed: {}", e),
                    }
                    delay.delay_millis(PERIOD_MS);
                    continue;
                }
                let decilux = reading.decilux();
                let note = if reading.is_saturated() {
                    " (saturated)"
                } else {
                    ""
                };
                println!("L: {}.{} lx{}", decilux / 10, decilux % 10, note);
            }
            Err(e) => {
                if read_failed.trip() {
                    println!("read failed: {}", e);
                }
            }
        }
        delay.delay_millis(PERIOD_MS);
    }
}
