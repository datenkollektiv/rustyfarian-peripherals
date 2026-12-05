//! ESP32-S3 — IRAM-safe rotary ISR under NVS writes (ESP-IDF / std, bench firmware)
//!
//! Drives the encoder pads with a hardware LEDC quadrature stimulus while a thread writes NVS continuously.
//! First the default ISR service (negative control, must lose edges), then the IRAM-safe one (must lose none).
//! See `rotary_flash/common.rs` for the phases and the `WIN` line format.
//!
//! The stimulus drives GPIO 45 (A) and GPIO 42 (B) in open drain, so the encoder itself can stay fitted.
//! Button on GPIO 41.
//! The NVS writer is pinned to core 1.
//!
//! ```sh
//! just build-example idf_s3_rotary_nvs
//! just bench s3 rotary-nvs --unattended
//! ```

#![deny(clippy::unwrap_used)]

#[path = "rotary_flash/common.rs"]
mod common;

use esp_idf_hal::cpu::Core;
use esp_idf_svc::log::EspLogger;

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    EspLogger::initialize_default();

    let rig = common::Rig {
        a: 45,
        b: 42,
        btn: 41,
        writer_core: Some(Core::Core1),
    };
    common::run(
        &rig,
        "ready (A=GPIO45 B=GPIO42 BTN=GPIO41) rotary-nvs stimulus",
    )
}
