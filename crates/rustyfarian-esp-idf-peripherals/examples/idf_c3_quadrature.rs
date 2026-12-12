//! ESP32-C3 — Interrupt-Driven Quadrature Encoder, A/B only (ESP-IDF / std)
//!
//! Demonstrates [`QuadratureEncoder`], the interrupt-driven A/B decoder without a push button.
//! Quadrature decoding runs entirely inside GPIO interrupts via persistent AnyEdge handlers.
//! The encoder is built, dropped and built again once at boot to prove that teardown releases the pins and the ISR cleanly.
//!
//! Rotate the knob and watch the position increment (CW) / decrement (CCW) on the serial monitor.
//!
//! ## Components
//!
//! - ESP32-C3 development board (e.g. ESP32-C3 SuperMini)
//! - 1 × EC11 rotary encoder (the push button is not used)
//!
//! ## Wiring
//!
//! ```text
//! EC11 pin      ESP32-C3
//! ────────      ────────
//! A / CLK       GPIO 0
//! B / DT        GPIO 1
//! C / common    GND
//! ```
//!
//! Both pins use internal pull-ups.
//! The C3 is single-core.
//!
//! ## Build
//!
//! Requires espup + device target configuration.
//!
//! ```sh
//! just build-example idf_c3_quadrature
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash idf_c3_quadrature
//! ```

#![deny(clippy::unwrap_used)]

use anyhow::Context;
use esp_idf_hal::peripherals::Peripherals;
use esp_idf_svc::log::EspLogger;
use log::info;
use rustyfarian_esp_idf_peripherals::rotary::QuadratureEncoder;

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    let mut pins = peripherals.pins;

    // Build, drop, build again: the second build only succeeds if the first
    // released both pins and its ISR context.
    // SAFETY: `reborrow` hands out a second handle to a pin; each call below is
    // made only after the previous encoder holding that pin has been dropped,
    // so at most one handle per pin is ever live.
    let first = QuadratureEncoder::new(unsafe { pins.gpio0.reborrow() }, unsafe {
        pins.gpio1.reborrow()
    })
    .context("Failed to initialize quadrature encoder")?;
    drop(first);
    let encoder = QuadratureEncoder::new(pins.gpio0, pins.gpio1)
        .context("Failed to initialize quadrature encoder")?;
    info!("quadrature ready (A=GPIO0 B=GPIO1)");
    info!("teardown ok");

    let mut last_pos = encoder.position();

    loop {
        let pos = encoder.position();
        if pos != last_pos {
            let dir = if pos > last_pos { "CW" } else { "CCW" };
            info!(
                "rotated {dir} position {pos} (isr {}, edges {}, skipped {})",
                encoder.isr_count(),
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
