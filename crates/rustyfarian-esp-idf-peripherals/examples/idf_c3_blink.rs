//! ESP32-C3 — Blink the onboard LED (ESP-IDF / `std`)
//!
//! Blinks the onboard LED of the ESP32-C3 SuperMini: 500 ms on, 500 ms off.
//! `tamer::led::Blinker` owns the timing and `tamer::led::Led` owns the
//! polarity; this example owns only the pin and the time source.
//! The loop is line-for-line the same in `hal_c3_blink`; only the pin
//! construction, the `?`, the logging macro and the time source differ.
//!
//! The LED sits on GPIO 8, active low (LOW = on).
//! GPIO 8 is a strapping pin sampled at reset; it is only driven after boot
//! (ADR-012).
//! `output_led` writes the off level before it enables the output, so the LED
//! stays dark from the moment the pin becomes an output.
//!
//! Output goes through [`EspLogger`](esp_idf_svc::log::EspLogger), not
//! `println!`, because bare `println!` writes to a buffered newlib stdout that
//! does not flush here.
//!
//! ## Components
//!
//! - ESP32-C3 SuperMini (onboard LED, no wiring)
//!
//! ## Expected output
//!
//! ```text
//! Blink ready: LED=GPIO8 active-low, 500 ms on / 500 ms off
//! LED on
//! LED off
//! LED on
//! ```
//!
//! ## Build and flash
//!
//! ```sh
//! just build-example idf_c3_blink
//! just flash idf_c3_blink
//! ```

use esp_idf_hal::{delay::FreeRtos, peripherals::Peripherals};
use esp_idf_svc::systime::EspSystemTime;
use rustyfarian_esp_idf_peripherals::led::{output_led, Blinker, Polarity};

const ON_MS: u64 = 500;
const OFF_MS: u64 = 500;

/// Milliseconds since boot.
fn now_ms() -> u64 {
    u64::try_from(EspSystemTime.now().as_millis()).unwrap_or(u64::MAX)
}

/// Waits `ms` milliseconds.
fn sleep_ms(ms: u32) {
    FreeRtos::delay_ms(ms);
}

fn main() -> anyhow::Result<()> {
    esp_idf_hal::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    let mut led = output_led(peripherals.pins.gpio8, Polarity::ActiveLow)?;
    log::info!("Blink ready: LED=GPIO8 active-low, {ON_MS} ms on / {OFF_MS} ms off");

    let mut blinker = Blinker::new(ON_MS, OFF_MS);
    blinker.start(now_ms());
    led.set_state(blinker.output())?;
    loop {
        if let Some(state) = blinker.update(now_ms()) {
            led.set_state(state)?;
            log::info!("LED {}", if state.is_on() { "on" } else { "off" });
        }
        sleep_ms(10);
    }
}
