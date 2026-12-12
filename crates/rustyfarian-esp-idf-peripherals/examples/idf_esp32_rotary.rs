//! ESP32 — Interrupt-Driven Rotary Encoder (ESP-IDF / std)
//!
//! Demonstrates the full interrupt-driven rotary-encoder driver [`Encoder`].
//! Quadrature decoding (A/B pins) runs entirely inside GPIO interrupts via persistent
//! AnyEdge handlers; button debounce/click/long-press/double-click timing remains polled.
//!
//! Rotate the knob and watch the position increment (CW) / decrement (CCW) on the serial
//! monitor; press the button to see Click / DoubleClick / LongPress events.
//!
//! ## Components
//!
//! - ESP32 development board (e.g. WROOM-32 / Adafruit Feather V2)
//! - 1 × EC11 rotary encoder with integral push button
//!
//! ## Wiring
//!
//! ```text
//! EC11 pin      ESP32
//! ────────      ────────
//! A / CLK       GPIO 32
//! B / DT        GPIO 33
//! Button / SW   GPIO 27
//! +             3V3
//! -             GND
//! ```
//!
//! All pins use internal pull-ups.
//! GPIO 32/33 sit in bank 1 and GPIO 27 in bank 0; GPIO 34-39 have no internal
//! pull-ups, so they are avoided. The ESP32 is dual-core, like the S3.
//! The A/B quadrature channels are monitored via persistent AnyEdge GPIO interrupts;
//! the button is polled for debounce/timing.
//!
//! ## Build
//!
//! Requires espup + device target configuration.
//!
//! ```sh
//! just build-example idf_esp32_rotary
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash idf_esp32_rotary
//! ```

#![deny(clippy::unwrap_used)]

use anyhow::Context;
use esp_idf_hal::peripherals::Peripherals;
use esp_idf_svc::log::EspLogger;
use log::info;
use rustyfarian_esp_idf_peripherals::rotary::Encoder;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    EspLogger::initialize_default();

    info!("rotary encoder example — rotate the knob and press the button");

    let peripherals = Peripherals::take()?;

    // Taken before the encoder is built so `now` approximates uptime, as the
    // previous `esp_timer_get_time` clock did.
    let start = Instant::now();
    let mut encoder = Encoder::new(
        peripherals.pins.gpio32, // A / CLK
        peripherals.pins.gpio33, // B / DT
        peripherals.pins.gpio27, // Button / SW
    )
    .context("Failed to initialize encoder")?;
    info!("encoder ready (A=GPIO32 B=GPIO33 BTN=GPIO27)");

    let mut last_pos = encoder.position();

    loop {
        // as_millis() returns u128; safe to truncate — u64 overflows after ~585M years.
        let now = start.elapsed().as_millis() as u64;
        if let Some(event) = encoder.update(now) {
            info!("button: {:?}", event);
        }

        let pos = encoder.position();
        if pos != last_pos {
            let dir = if pos > last_pos { "CW" } else { "CCW" };
            info!(
                "rotated {dir} position {pos} (edges {}, skipped {})",
                encoder.edge_count(),
                encoder.skipped_count()
            );
            last_pos = pos;
        }

        // Poll at 1 ms — use FreeRtos::delay_ms so we yield to the scheduler.
        // Busy-wait style sleeps can starve IDLE and trigger the watchdog.
        esp_idf_hal::delay::FreeRtos::delay_ms(1);
    }
}
