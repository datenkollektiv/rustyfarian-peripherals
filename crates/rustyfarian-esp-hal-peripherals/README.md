# rustyfarian-esp-hal-peripherals

Bare-metal (**esp-hal**, `no_std`) input drivers for ESP32 — the bare-metal
hardware tier of the [rustyfarian peripherals](../../README.md) stack.

Binds the pure input logic in [`tamer`](../tamer) to real ESP32 GPIO using
`esp-hal`'s pin and interrupt APIs, and re-exports `tamer` so firmware needs a
single import.

## Status

- Carries `esp-hal` behind the chip features (`esp32c3` / `esp32c6` / `esp32` / `esp32s3`).
- Re-exports `tamer` so firmware needs a single import.
- Ships `rustyfarian_esp_hal_peripherals::rotary::Encoder`, an async quadrature decoder that awaits edges via `Input::wait_for_any_edge`.
- `Encoder` feeds `tamer`'s pure `QuadratureDecoder` and `ButtonDecoder`.
- The example [`hal_s3_rotary`](examples/hal_s3_rotary.rs) demonstrates the CrowPanel 1.28" ESP32-S3 knob.
- Build it with `just build-example hal_s3_rotary` (requires the `embassy` feature, which the example's `required-features` select).

It also ships `rustyfarian_esp_hal_peripherals::rotary::InterruptEncoder`:

- A synchronous quadrature decoder that runs in a GPIO interrupt.
- It keeps `position()` current while the application does blocking work (for example a ~90 ms display redraw).
- Its method surface matches the ESP-IDF tier's `Encoder`, so a consumer switches tiers by changing the import and constructor.
- The application installs the single esp-hal GPIO handler and calls `rotary::on_gpio_interrupt()` from it.
- The [`hal_s3_rotary_isr`](examples/hal_s3_rotary_isr.rs) example shows the wiring, and the `rotary` module docs state the handler requirements.
- Build it with `just build-example hal_s3_rotary_isr`.
- `rotary::QuadratureEncoder` is the same ISR decoder without a button pin, for an encoder wired A/B only; `InterruptEncoder` is built on it.
- The example [`hal_c3_quadrature`](examples/hal_c3_quadrature.rs) wires A to GPIO 0 and B to GPIO 1 on ESP32-C3, and builds, drops and rebuilds the encoder once at boot.
- Build it with `just build-example hal_c3_quadrature`.

With the opt-in `ir` feature it also ships `rustyfarian_esp_hal_peripherals::ir`:

- `IrTransmitter` and `IrReceiver` run on the RMT peripheral and delegate all pulse encoding, decoding and carrier arithmetic to `tamer::ir`.
- The examples [`hal_c3_ir_tx`](examples/hal_c3_ir_tx.rs) (GPIO 10) and [`hal_c3_ir_rx`](examples/hal_c3_ir_rx.rs) (GPIO 4) are ESP32-C3 only.
- The carrier timing is not yet confirmed on hardware; see [`docs/features/ir-codec-v1.md`](../../docs/features/ir-codec-v1.md).
- Build them with `just build-example hal_c3_ir_tx` and `just build-example hal_c3_ir_rx`.

Contract:

- `Encoder` awaits rotation asynchronously.
- `InterruptEncoder` and `QuadratureEncoder` decode rotation in the GPIO interrupt.
- Button gestures are polled synchronously.
- All decoding lives in `tamer`.
- The `Encoder` itself is executor-agnostic and depends only on `esp-hal`.
- The `embassy` feature (`esp-rtos` + Embassy) exists only for the example runtime.
- Firmware without an async executor can use `InterruptEncoder`, or `tamer`'s polled adapters (`tamer::rotary::QuadratureInput`, `tamer::button::ButtonDecoder`).
- Earlier examples like [`hal_c3_b3f`](examples/hal_c3_b3f.rs) debounce and decode a B3F button on ESP32-C3 through `button::input_button`.
- Check it all with `just check-hal`; hardware examples run with `just run`.

## License

Licensed under either of [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT) at
your option.
