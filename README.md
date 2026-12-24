# Rustyfarian Peripherals

<p align="center">
  <img src="docs/tamer.png" alt="tamer — the pure, host-testable core of rustyfarian-peripherals" width="720">
</p>

[![CI](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/rust.yml/badge.svg)](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/rust.yml)
[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](#license)
[![Rust](https://img.shields.io/badge/rust-1.88%2B%20tamer%20%7C%201.95%2B%20esp%20tiers-orange.svg)](https://www.rust-lang.org)
[![cargo fmt](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/fmt.yml/badge.svg)](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/fmt.yml)
[![cargo clippy](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/clippy.yml/badge.svg)](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/clippy.yml)
[![cargo audit](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/audit.yml/badge.svg)](https://github.com/datenkollektiv/rustyfarian-peripherals/actions/workflows/audit.yml)

Library-only workspace providing hardware peripheral abstractions — input
(pins, debounced presence sensors, debounced switches, rotary encoders, analog
controls, button events) and output (tone/buzzer sequencing) — for ESP32 and `no_std`
embedded Rust projects. No application code, just reusable, composable crates.

> **Note:** Large parts of this library (and its documentation) were developed
> with the assistance of AI tools. All generated code has been reviewed and
> curated by the maintainer.

## Vision

> One home for every hardware peripheral the rustyfarian ecosystem touches —
> buttons, encoders, buzzers, displays, LEDs — each built as pure, host-testable
> logic behind a thin hardware wrapper, so a new device never means a new repo.

**We are building this for:** developers building battery-powered ESP32
applications in the rustyfarian ecosystem who want clean, tested peripheral
drivers without re-writing debounce, quadrature, tone, and framebuffer code per
project.

**Long-term goals:**
- Pure, host-testable peripheral logic in `tamer` (decode *and* render).
- Thin, trait-first esp-hal / esp-idf hardware tiers, each with `Noop*` mocks.
- One repo for many peripherals, input *and* output, grown on demand.

**Out of scope:** network and radio (`rustyfarian-network`), application-level
business logic, and any hardware-only driver that skips the pure `tamer` core.

*Full vision, success signals, and open questions: [VISION.md](./VISION.md)*

## Rustyfarian Philosophy

This library embodies the principle of **extracting testable pure logic from
hardware-specific code** — a pattern common in application development but rare
in embedded Rust.

- **Hardware-independent core:** debounce, digital presence detection, rotary
  quadrature decoding, analog normalization, and button-event timing live in
  [`tamer`](crates/tamer) — plain `no_std` Rust with no hardware dependency,
  always compiled, fully testable on the host.
- **Thin hardware wrappers:** the `rustyfarian-esp-*` crates are minimal
  translation layers between `embedded-hal` pins and the pure logic.
  - Real logic stays in the core.
- **Trait-first design:** every hardware interaction is behind a trait, with a
  `Noop*` mock shipped beside it so consumer crates test against the library's
  mocks rather than inventing their own.
- **Demand-driven growth:** primitives are added when a real downstream project
  needs them, not speculatively.

The core logic in `tamer` can be fully unit-tested on your laptop without an
ESP32 or ESP toolchain.
How shared tier logic is split across the rungs of the ladder is recorded in [ADR-010](docs/adr/010-shared-logic-ladder.md).

## Rustyfarian Family

`rustyfarian-peripherals` is one repo in the **rustyfarian** family — composable embedded-Rust libraries for battery-powered ESP32 field deployments (e.g. remote beehive monitoring over LoRaWAN).

```mermaid
graph TD
    app["rustyfarian-rgb-clock<br/>reference application"]
    net["rustyfarian-network<br/>Wi-Fi · MQTT · LoRa · ESP-NOW · OTA"]
    leds["rustyfarian-ws2812<br/>WS2812 / NeoPixel effects"]
    pwr["rustyfarian-power<br/>battery · deep sleep · rail gating"]
    periph["rustyfarian-peripherals<br/>pins · debounce · encoders · buttons · tones<br/>(this repo)"]
    app --> leds
    app --> net
    app -.-> pwr
    app -.-> periph
    net --> leds
    net -.->|PowerRailGate| pwr
```

Solid edge: depends on it today.
Dotted edge: a natural fit, not adopted yet.

| Repo                                                                             | Role                                                    |
|:---------------------------------------------------------------------------------|:--------------------------------------------------------|
| [rustyfarian-ws2812](https://github.com/datenkollektiv/rustyfarian-ws2812)       | WS2812 / NeoPixel LED effects and drivers               |
| [rustyfarian-network](https://github.com/datenkollektiv/rustyfarian-network)     | Wi-Fi, MQTT, LoRa, ESP-NOW, OTA                         |
| **rustyfarian-peripherals** (this repo)                                          | Pins, debounce, encoders, buttons, tones                |
| [rustyfarian-power](https://github.com/datenkollektiv/rustyfarian-power)         | Battery monitoring, deep sleep, power rail gating       |
| [rustyfarian-rgb-clock](https://github.com/datenkollektiv/rustyfarian-rgb-clock) | Reference application tying the libraries together      |

`rustyfarian-peripherals` sits at the bottom of the stack: the layer that reads and drives the physical world.

## Crates

| Crate | Tier / target | crates.io | Docs |
|:------|:--------------|:----------|:-----|
| [`tamer`](crates/tamer) | Pure / host-buildable, `no_std` | [![crates.io](https://img.shields.io/crates/v/tamer.svg)](https://crates.io/crates/tamer) | [![docs.rs](https://img.shields.io/docsrs/tamer)](https://docs.rs/tamer) |
| [`signwriter`](crates/signwriter) | Graphics driver (host-testable), `no_std` | [![crates.io](https://img.shields.io/crates/v/signwriter.svg)](https://crates.io/crates/signwriter) | [![docs.rs](https://img.shields.io/docsrs/signwriter)](https://docs.rs/signwriter) |
| [`rustyfarian-esp-hal-peripherals`](crates/rustyfarian-esp-hal-peripherals) | esp-hal (bare-metal), `no_std` | [![crates.io](https://img.shields.io/crates/v/rustyfarian-esp-hal-peripherals.svg)](https://crates.io/crates/rustyfarian-esp-hal-peripherals) | [![docs.rs](https://img.shields.io/docsrs/rustyfarian-esp-hal-peripherals)](https://docs.rs/rustyfarian-esp-hal-peripherals) |
| [`rustyfarian-esp-idf-peripherals`](crates/rustyfarian-esp-idf-peripherals) | ESP-IDF (std), `std` | [![crates.io](https://img.shields.io/crates/v/rustyfarian-esp-idf-peripherals.svg)](https://crates.io/crates/rustyfarian-esp-idf-peripherals) | [![readme](https://img.shields.io/badge/docs-readme-blue)](crates/rustyfarian-esp-idf-peripherals/README.md) |

- `tamer`: debounce, digital presence detection, rotary decoding, analog normalization, tone sequencing and button-event logic behind traits, with `Noop*` mocks.
- `tamer`'s opt-in `ir` feature adds an infrared pulse codec (NEC preset) and a frame assembler.
- `tamer`'s opt-in `ds3231`, `rx8130` and `bh1750` features add real-time clocks (calendar codec, battery-backed daily alarm) and an ambient-light sensor (fixed-point lux), each with an I2C driver under `hal`.
- `tamer` also has small building blocks: `analog::read_average`, `hysteresis::SchmittTrigger`, `line::LineBuffer`, `edge::EdgeLatch`, and the `i2c_scan` bus scanner under `hal`.
- `tamer` has no hardware dependency.
- `signwriter`: 128x64 I2C OLED driver for SSD1306 and SH1106 behind `embedded-graphics` `DrawTarget`, with hot-plug over `tamer::hotplug`.
- `signwriter` is not part of the `tamer` core.
- `rustyfarian-esp-hal-peripherals`: async `Encoder` and ISR-decoded `InterruptEncoder`.
- `rustyfarian-esp-hal-peripherals` re-exports `tamer`, with examples on ESP32, ESP32-C3, C6, S3.
- `rustyfarian-esp-idf-peripherals`: interrupt-driven rotary encoder with persistent raw-FFI edge capture.
- `rustyfarian-esp-idf-peripherals` re-exports `tamer`.

> `rustyfarian-esp-idf-peripherals` links to its crate README rather than docs.rs — `esp-idf-sys` cannot build in the docs.rs sandbox.

`signwriter` is the one graphics-side crate: it drives the OLED and implements `embedded-graphics` `DrawTarget`.
`tamer` never depends on `signwriter` or on `embedded-graphics`, so the pure core stays graphics-free ([ADR-008](docs/adr/008-display-scope.md), [ADR-013](docs/adr/013-signwriter.md)).

Each hardware tier has a `board-*` feature per board (for example `board-feather-v2`).
Its `board` module names that board's I2C pins, so one example runs on every board of a chip ([ADR-014](docs/adr/014-board-profiles.md)).

The pure core uses the rustyfarian family's funfair naming (`tamer`, joining
`bunting` / `pennant` / `ferriswheel` / `juggler` / `stoker`); the hardware
tiers use the technical `rustyfarian-<hal>-<repo>` convention.

> **Status: growing on demand.** The workspace structure, tooling, and CI are in place.
> `tamer` core modules are complete (debounce, rotary, button, analog, tone). The hardware
> tiers now ship drivers as real downstream projects need them: `rustyfarian-esp-idf-peripherals`
> with interrupt-driven rotary encoder (ISR-sampled), and `rustyfarian-esp-hal-peripherals` with
> async rotary encoder (edge-future-driven) plus an ISR-decoded `InterruptEncoder` for blocking work. See [ROADMAP.md](./docs/ROADMAP.md).

> **⚠️ IRAM-safe ISR: implemented, not yet validated on hardware.**
> In the default mode, the ESP-IDF interrupt-driven rotary encoder defers and coalesces edges during a flash-cache-disabled window (NVS/OTA write), so a detent may glitch rather than register.
> The opt-in `iram_isr` flag of `rustyfarian_esp_idf_peripherals::rotary::EncoderConfig` installs the GPIO ISR service with `ESP_INTR_FLAG_IRAM`, so edges are serviced while the flash cache is off.
> On the ESP32-C3 the ISR relies on `CONFIG_LIBC_MISC_IN_IRAM=y` (the ESP-IDF default) for the IRAM-resident atomics libcalls; do not disable it.
> IRAM mode needs this crate built with `opt-level` 1 or more, and with debug assertions off, in practice `--release`.
> Otherwise construction returns `EncoderError::IramIsrUnoptimisedBuild`, because the ISR would call flash-resident code.
> In such a build a default-mode encoder returns the same error whenever the GPIO ISR service already exists, because that service may carry the IRAM flag: one encoder, created before any other GPIO interrupt user.
> A profile override for this crate alone (`opt-level = 1`, `debug-assertions = false`) lifts that limit.
> With `iram_isr` set, every GPIO interrupt handler in the firmware must be IRAM-safe; esp-idf-hal `PinDriver` interrupts are not.
> Bench validation under NVS and OTA writes is pending; see [IRAM-safe ISR v1](./docs/features/iram-safe-isr-v1.md).

## Development

[`just`](https://github.com/casey/just) is the canonical interface; run it with
no arguments to list all recipes. Host work needs only `rustc`, `cargo`, and
`just` — no ESP toolchain.

```shell
just check     # check the host-buildable crates
just test      # run host-side unit tests
just verify    # non-modifying full gate: fmt-check + check + clippy + test
just pre-commit # same, but auto-formats (modifies files)
just doctor    # report tooling status
```

Building the hardware crates for a device needs the Espressif toolchain
(`just setup esp`); `just build-example` / `flash` / `run` then build,
flash, and monitor a named example.
The committed `.cargo/config.toml` pins ESP-IDF v6.1 and configures the linker and target-specific flags for every ESP-IDF and bare-metal target.
Cargo never reads it when this workspace is a dependency, so it does not affect consumers.

**MSRV:**

- `tamer` and `signwriter` require Rust **1.88+**, and the host gates above run on it.
- The two hardware tiers require Rust **1.95+** — the floor declared by `esp-hal 1.2` and its companion crates.
- Cargo checks `rust-version` against the active toolchain.
- A device build on an older stable (or an older nightly, whose `-nightly` suffix Cargo ignores) fails with "not supported by the following package".

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT License](LICENSE-MIT)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
