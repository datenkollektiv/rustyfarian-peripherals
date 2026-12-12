//! ESP32-C3 — Blink the onboard LED (esp-hal / `no_std`)
//!
//! Blinks the onboard LED of the ESP32-C3 SuperMini: 500 ms on, 500 ms off.
//! `tamer::led::Blinker` owns the timing and `tamer::led::Led` owns the
//! polarity; this example owns only the pin and the time source.
//! The loop is line-for-line the same in `idf_c3_blink`; only the pin
//! construction, the logging macro and the time source differ.
//!
//! The LED sits on GPIO 8, active low (LOW = on).
//! GPIO 8 is a strapping pin sampled at reset; it is only driven after boot
//! (ADR-012).
//! `output_led` builds the pin already at the off level, so the LED stays dark
//! from the moment the pin becomes an output.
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
//! just build-example hal_c3_blink
//! just flash hal_c3_blink
//! ```

#![no_std]
#![no_main]

esp_bootloader_esp_idf::esp_app_desc!();

use esp_hal::{delay::Delay, main, time::Instant};
use esp_println::println;
use rustyfarian_esp_hal_peripherals::led::{output_led, Blinker, Polarity};

const ON_MS: u64 = 500;
const OFF_MS: u64 = 500;

/// Milliseconds since boot.
fn now_ms() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

/// Waits `ms` milliseconds.
fn sleep_ms(ms: u32) {
    Delay::new().delay_millis(ms);
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC: {}", info);
    loop {}
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let mut led = output_led(peripherals.GPIO8, Polarity::ActiveLow);
    println!("Blink ready: LED=GPIO8 active-low, {ON_MS} ms on / {OFF_MS} ms off");

    let mut blinker = Blinker::new(ON_MS, OFF_MS);
    blinker.start(now_ms());
    let Ok(()) = led.set_state(blinker.output());
    loop {
        if let Some(state) = blinker.update(now_ms()) {
            let Ok(()) = led.set_state(state);
            println!("LED {}", if state.is_on() { "on" } else { "off" });
        }
        sleep_ms(10);
    }
}
