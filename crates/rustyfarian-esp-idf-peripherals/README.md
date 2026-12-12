# rustyfarian-esp-idf-peripherals

ESP-IDF (**std**) input drivers for ESP32 — the std hardware tier of the
[rustyfarian peripherals](../../README.md) stack.

Binds the pure input logic in [`tamer`](../tamer) to real ESP32 GPIO via
`esp-idf-hal` (`PinDriver`, interrupt subscriptions), and re-exports `tamer` so
firmware needs a single import.

## Status

- Carries `esp-idf-hal` (with `embuild` re-emitting the ESP-IDF link step in `build.rs`).
- Re-exports `tamer` so firmware needs a single import.
- The first example, [`idf_c3_b3f`](examples/idf_c3_b3f.rs), debounces and decodes a B3F button on an ESP32-C3 through `button::input_button`.
- The interrupt-driven `rotary::Encoder` ships today, and `rotary::QuadratureEncoder` is its A/B-only form without a button pin.
- The example [`idf_c3_quadrature`](examples/idf_c3_quadrature.rs) wires A to GPIO 0 and B to GPIO 1 on ESP32-C3, and builds, drops and rebuilds the encoder once at boot.
- Build it with `just build-example idf_c3_quadrature`.
- Further drivers are added downstream-driven.
- Build or flash examples with `just build-example idf_c3_b3f` / `just run idf_c3_b3f` (needs the ESP toolchain).

## License

Licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT) at
your option.
