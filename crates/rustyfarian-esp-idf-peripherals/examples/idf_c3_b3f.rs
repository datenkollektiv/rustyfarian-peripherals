//! ESP32-C3 — B3F Tactile Push Button (ESP-IDF / std)
//!
//! ESP-IDF (`std`) counterpart to `hal_c3_b3f`.
//! Reads a B3F-style momentary tactile push button through an internal pull-up
//! with the tier helper `button::input_button`, which debounces it and decodes
//! gestures, and logs press / release / click / double click / long press events
//! plus a running press count via `log::info!`.
//! This exercises the tier `button::input_button` helper, with the
//! `ButtonConfig::default()` timing (15 / 1000 / 300 ms), over the pure
//! `tamer::button` logic.
//! The five logged events are `pressed`, `released`, `click`, `double click` and
//! `long press`.
//!
//! Output goes through [`EspLogger`](esp_idf_svc::log::EspLogger), not
//! `println!`: bare `println!` writes to a buffered newlib stdout that never
//! flushes inside this infinite loop, so nothing would reach the serial
//! monitor. `log::info!` uses ESP-IDF's unbuffered `esp_log` path — the same
//! one the boot messages use.
//!
//! ## Components
//!
//! - ESP32-C3 development board (e.g. ESP32-C3 SuperMini)
//! - 1 × B3F tactile push button (4-leg)
//!
//! ## Wiring
//!
//! ```text
//! B3F leg     ESP32-C3
//! ───────     ────────
//! one leg     GPIO 3
//! other leg   GND
//! ```
//!
//! The internal pull-up keeps GPIO 3 HIGH at rest.
//! Pressing the button shorts the line to GND, pulling it LOW.
//!
//! GPIO 3 is the C3 pin-map button pin (ADR-012): non-strapping, wake-capable
//! on ESP32-C3 boards (DevKitM-1, SuperMini); adjust it for your board. Avoid GPIO 8 / GPIO 9
//! (strapping / BOOT). The internal pull-up (~45 kΩ) is enough for a button on
//! a short lead; a long or noisy lead may want an external pull-up. If a board
//! variant lacks an internal pull-up on the chosen pin, add an external one and
//! drop `Pull::Up` to `Pull::Floating`.
//!
//! ## Build
//!
//! ```sh
//! just build-example idf_c3_b3f
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash idf_c3_b3f
//! ```

use esp_idf_hal::{delay::FreeRtos, peripherals::Peripherals};
use rustyfarian_esp_idf_peripherals::button::{input_button, ButtonEvent, Polarity, Pull};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    esp_idf_hal::sys::link_patches();
    // Route output through ESP-IDF's unbuffered logger; see the module docs for
    // why `println!` would be silent here.
    esp_idf_svc::log::EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    let mut button = input_button(peripherals.pins.gpio3, Pull::Up, Polarity::ActiveLow)?;

    let mut press_count: u32 = 0;
    let start = Instant::now();

    log::info!("B3F button ready on GPIO 3 — press to test.");

    loop {
        // as_millis() returns u128; safe to truncate — u64 overflows after ~585M years.
        let now_ms = start.elapsed().as_millis() as u64;

        let event = button.update(now_ms)?;
        match event {
            Some(ButtonEvent::Press) => {
                press_count = press_count.wrapping_add(1);
                log::info!("t={} ms  pressed  (count={})", now_ms, press_count);
            }
            Some(ButtonEvent::Release) => log::info!("t={} ms  released", now_ms),
            Some(ButtonEvent::Click) => log::info!("t={} ms  click", now_ms),
            Some(ButtonEvent::DoubleClick) => log::info!("t={} ms  double click", now_ms),
            Some(ButtonEvent::LongPress) => log::info!("t={} ms  long press", now_ms),
            None => {}
        }

        // Poll at 1 ms — use FreeRtos::delay_ms so we yield to the scheduler.
        // Busy-wait style sleeps can starve IDLE and trigger the watchdog.
        FreeRtos::delay_ms(1);
    }
}
