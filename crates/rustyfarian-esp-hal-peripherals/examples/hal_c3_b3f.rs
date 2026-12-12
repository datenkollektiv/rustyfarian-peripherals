//! ESP32-C3 — B3F Tactile Push Button
//!
//! Minimal example for a single B3F-style momentary tactile push button
//! (e.g. Omron B3F-1000, 6×6 mm 4-leg through-hole).
//! Reads the button through an internal pull-up with the tier helper
//! `button::input_button`, which debounces it and decodes gestures, and prints
//! press / release / click / double click / long press events plus a running
//! press count via `esp-println` using its auto console transport.
//! On C3/C6/S3 boards this follows the active USB Serial/JTAG monitor when
//! present, and otherwise falls back to UART.
//!
//! This exercises the tier `button::input_button` helper, with the
//! `ButtonConfig::default()` timing (15 / 1000 / 300 ms), over the pure
//! `tamer::button` logic on a real esp-hal pin.
//! The five printed events are `pressed`, `released`, `click`, `double click`
//! and `long press`.
//!
//! ## Components
//!
//! - ESP32-C3 development board (e.g. ESP32-C3-DevKitM-1, ESP32-C3 SuperMini)
//! - 1 × B3F tactile push button (4-leg)
//!
//! ## Wiring
//!
//! A B3F has four legs: the two legs on the same side are internally shorted,
//! the two pairs are bridged when the button is pressed. Use one leg from each
//! pair — they form a simple SPST momentary switch.
//!
//! ```text
//! B3F leg     ESP32-C3
//! ───────     ────────
//! one leg     GPIO 3
//! other leg   GND
//! ```
//!
//! The internal pull-up keeps GPIO 3 HIGH at rest. Pressing the button shorts
//! the line to GND, pulling it LOW.
//!
//! GPIO 3 is the C3 pin-map button pin (ADR-012): non-strapping and wake-capable on ESP32-C3
//! boards (DevKitM-1, SuperMini); adjust the pin for your board if needed.
//! Avoid GPIO 8 / GPIO 9 (strapping / BOOT) and any pins used by your board
//! console or USB-UART bridge.
//!
//! ## Build
//!
//! ```sh
//! just build-example hal_c3_b3f
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash hal_c3_b3f
//! ```

#![no_std]
#![no_main]

esp_bootloader_esp_idf::esp_app_desc!();

use esp_hal::{delay::Delay, main, time::Instant};
use esp_println::println;
use rustyfarian_esp_hal_peripherals::button::{input_button, ButtonEvent, Polarity, Pull};

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC: {}", info);
    loop {}
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());

    let mut button = input_button(peripherals.GPIO3, Pull::Up, Polarity::ActiveLow);

    let delay = Delay::new();
    let mut press_count: u32 = 0;

    println!("B3F button ready on GPIO 3 — press to test.");

    loop {
        let now_ms: u64 = Instant::now().duration_since_epoch().as_millis();

        let Ok(event) = button.update(now_ms);
        match event {
            Some(ButtonEvent::Press) => {
                press_count = press_count.wrapping_add(1);
                println!("  t={} ms  pressed  (count={})", now_ms, press_count);
            }
            Some(ButtonEvent::Release) => println!("  t={} ms  released", now_ms),
            Some(ButtonEvent::Click) => println!("  t={} ms  click", now_ms),
            Some(ButtonEvent::DoubleClick) => println!("  t={} ms  double click", now_ms),
            Some(ButtonEvent::LongPress) => println!("  t={} ms  long press", now_ms),
            None => {}
        }

        // Poll at 1 ms so the debouncer can observe the input remaining stable
        // across the 15 ms default debounce window (caller controls the clock).
        delay.delay_millis(1u32);
    }
}
