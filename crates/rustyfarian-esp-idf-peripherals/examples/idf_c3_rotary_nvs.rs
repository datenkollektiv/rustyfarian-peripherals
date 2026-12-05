//! ESP32-C3 — IRAM-safe rotary ISR under NVS writes (ESP-IDF / std, bench firmware)
//!
//! Drives the encoder pads with a hardware LEDC quadrature stimulus while a thread writes NVS continuously.
//! First the default ISR service (negative control, must lose edges), then the IRAM-safe one (must lose none).
//! See `rotary_flash/common.rs` for the phases and the `WIN` line format.
//!
//! The stimulus drives GPIO 0 (A) and GPIO 1 (B) in open drain, so the encoder itself can stay fitted.
//! Button on GPIO 5.
//!
//! ```sh
//! just build-example idf_c3_rotary_nvs
//! just bench c3-rotary rotary-nvs --unattended
//! ```

#![deny(clippy::unwrap_used)]

#[path = "rotary_flash/common.rs"]
mod common;

use esp_idf_svc::log::EspLogger;

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    EspLogger::initialize_default();

    let rig = common::Rig {
        a: 0,
        b: 1,
        btn: 5,
        // Single core: the writer shares it with everything else.
        writer_core: None,
    };
    common::run(
        &rig,
        "ready (A=GPIO0 B=GPIO1 BTN=GPIO5) rotary-nvs stimulus",
    )
}
