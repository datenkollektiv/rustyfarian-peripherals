//! ESP32-C3 — Quadrature Encoder Without a Button (esp-hal)
//!
//! Demonstrates [`QuadratureEncoder`], the A/B-only interrupt-driven decoder
//! for boards that have no pin left for the push button.
//! Quadrature decoding runs entirely inside the GPIO interrupt, so
//! `position()` stays current even while the main loop is busy.
//!
//! At boot the encoder is built, dropped and built again to prove that
//! teardown frees the single static slot; the example then prints `teardown ok`.
//! Rotate the knob and watch the position increment (CW) / decrement (CCW) on
//! the serial monitor together with the interrupt, edge and skipped-edge
//! counters.
//!
//! The application owns the single esp-hal GPIO handler and forwards to
//! [`rotary::on_gpio_interrupt`] at `Priority3`.
//!
//! ## Components
//!
//! - ESP32-C3 SuperMini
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
//! Both pins use internal pull-ups and are active-low (ADR-012).
//!
//! ## Build
//!
//! ```sh
//! just build-example hal_c3_quadrature
//! ```
//!
//! ## Flash
//!
//! ```sh
//! just flash hal_c3_quadrature
//! ```

#![no_std]
#![no_main]

esp_bootloader_esp_idf::esp_app_desc!();

use embassy_executor::Spawner;
use embassy_time::{Duration, Timer};
use esp_hal::gpio::Io;
use esp_hal::handler;
use esp_hal::interrupt::Priority;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use rustyfarian_esp_hal_peripherals::rotary::{self, QuadratureEncoder};

/// Poll interval for printing position changes.
const POLL_MS: u64 = 1;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC: {}", info);
    loop {}
}

/// The application's single GPIO handler. It clears no other pins because it
/// listens on none.
#[handler(priority = Priority::Priority3)]
fn gpio_handler() {
    rotary::on_gpio_interrupt();
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    let mut io = Io::new(peripherals.IO_MUX);
    io.set_interrupt_handler(gpio_handler);

    let mut a = peripherals.GPIO0; // A / CLK
    let mut b = peripherals.GPIO1; // B / DT

    let Ok(first) = QuadratureEncoder::new(a.reborrow(), b.reborrow()) else {
        println!("Encoder init failed");
        loop {
            core::hint::spin_loop();
        }
    };
    println!("quadrature ready (A=GPIO0 B=GPIO1)");
    drop(first);

    let Ok(encoder) = QuadratureEncoder::new(a, b) else {
        println!("Encoder rebuild failed");
        loop {
            core::hint::spin_loop();
        }
    };
    println!("teardown ok");

    let mut last_pos = encoder.position();

    loop {
        let pos = encoder.position();
        if pos != last_pos {
            let dir = if pos > last_pos { "CW" } else { "CCW" };
            println!(
                "rotated {} position {} (isr {}, edges {}, skipped {})",
                dir,
                pos,
                encoder.isr_count(),
                encoder.edge_count(),
                encoder.skipped_count()
            );
            last_pos = pos;
        }

        Timer::after(Duration::from_millis(POLL_MS)).await;
    }
}
