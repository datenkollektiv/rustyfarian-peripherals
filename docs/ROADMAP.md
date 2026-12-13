# Roadmap

*Last updated: December 2026*

This repo is the single home for **all** hardware peripherals, input *and* output, so a new device never means a new repo.
The pure `tamer` core plus thin esp-hal / esp-idf tiers is the non-negotiable spine.
The roadmap is **fuzzy by design**: peripherals land when a real downstream project needs them, and the order reflects likely demand, not a commitment.
Shipped work is recorded in [`CHANGELOG.md`](../CHANGELOG.md); this roadmap tracks only upcoming work.

```mermaid
%%{init: {
  "theme": "base",
  "themeVariables": {
    "cScale0": "#e8f5e9",
    "cScaleLabel0": "#2e7d32",
    "cScale1": "#c8f7c5",
    "cScaleLabel1": "#1b5e20",
    "cScale2": "#fff3cd",
    "cScaleLabel2": "#7a5a00",
    "cScale3": "#e3f2fd",
    "cScaleLabel3": "#0d47a1"
  }
}}%%

timeline
    title rustyfarian-peripherals Roadmap

    Near term : BME680 hardware validation — lift `bme680` out of experimental (feature-doc)
              : HX711 hardware validation — lift `hx711` out of experimental (feature-doc)
              : DS3231 examples and hardware validation — lift `ds3231` out of experimental (feature-doc)
              : BH1750 examples and hardware validation — lift `bh1750` out of experimental (feature-doc)
              : IR hardware validation — `c3/ir-rx`, then the RMT carrier with a logic analyser, then close-out (feature-doc)
              : GPIO LED + Blinker — `tamer::led` and tier helpers for rustyfarian-kiteduino (feature-doc)
              : Quadrature encoder — button-less interrupt `rotary::QuadratureEncoder` in both tiers for rustyfarian-kiteduino (feature-doc)
              : RX8130 RTC — `tamer::rx8130` and a shared `tamer::calendar` for rustyfarian-kiteduino; hardware check on its v3 carrier (feature-doc)
              : Temporary dependency holds — drop the `libc` and `esp-rom-sys` holds once upstream moves
              : Prelude clean-up — decide whether `DateTime` / `DailyAlarm` / `Weekday` leave the `tamer` prelude

    Mid term  : IRAM-safe encoder ISR — implemented as opt-in; bench validation under NVS / OTA writes pending (feature-doc)

    Long term : Display UI logic — touch hit-testing + framebuffer dirty-rect diffing (reuse embedded-graphics; ADR-008)
              : Touch adoption — knob (CST816S) re-validation + CYD (XPT2046) validation of the touch tracker on hardware (downstream)
              : CST816S chip driver — knob is the first consumer; ADR-007 chip seam (on demand)
              : Presence SessionState byte codec — promote the consumer's local codec after field proof (on demand)
              : Hall v2 — hysteresis, latch sensors, interrupt-driven ADC, shared calibration helper (on demand)
              : Decide — fold ws2812 in vs. keep sibling (at next addressable-LED use)
              : Ecosystem currency — new chips / HAL waves
```

---

## Architecture Decisions (Frozen)

- **Sans-io boundary:** all decode / render / timing logic lives in `tamer` (pure, `no_std`, host-testable); the hardware crates only read pins and push bytes.
- **Trait-first + mocks:** every hardware interaction sits behind a trait, and every trait ships its `Noop*` mock in the same change.
- **`embedded-hal` is the seam:** adapters behind `tamer`'s `hal` feature read the `embedded-hal` traits and feed the pure logic.
- **I2C sensor drivers live in `tamer`:** per-device feature, driver compiled with `hal`, `MockI2c` in `tamer::mock` ([ADR-009](adr/009-i2c-sensor-drivers-in-tamer.md)).
- **Clocked-GPIO drivers live in `tamer` too:** a timing-critical pulse train runs inside a tier-provided interrupt mask ([ADR-016](adr/016-clocked-gpio-drivers-in-tamer.md)).
- **Shared-logic ladder:** generic `embedded-hal` driver first, then event machine, then sans-IO action machine only on a trigger.
- **Ladder review rule:** adapter branches that are not error/event mapping move to `tamer` ([ADR-010](adr/010-shared-logic-ladder.md)).
- **Two mirrored tiers:** `rustyfarian-esp-hal-peripherals` (bare-metal) and `rustyfarian-esp-idf-peripherals` (std) keep parallel module layouts.
- **Bench pogo set:** every board with free headers carries an I2C, a 3V3 and a 5V pogo (5 V supply, 3V3 logic) plus a fixed button pin that is the wake input, soldered or on a pogo per rig; modules adapt, the rig has no translator ([ADR-015](adr/015-pogo-ports.md)).
- **Demand-driven:** no peripheral lands without a real consumer.
- **Exact-pinned esp stacks:** pins follow the wave the sibling repos are on and move via the cycle in [`maintenance-plan.md`](../maintenance-plan.md).

---

## Near term — BME680 hardware validation

**Goal:** lift `tamer::bme680` out of experimental (it ships so in 0.2.0) by passing `c3/bme680` and `c3/bme680-async` and the manual register checks.
See [Feature: BME680 v1](features/bme680-v1.md).

## Near term — HX711 hardware validation

**Goal:** lift `tamer::hx711` out of experimental by passing `c3/hx711` and `c6/hx711` in both modes on both tiers.
The first `c6/hx711` run read a floating DT line, so it proved nothing; the scenarios now reject stuck words.
See [Feature: HX711 v1](features/hx711-v1.md).

## Near term — DS3231 examples and hardware validation

**Goal:** lift `tamer::ds3231` out of experimental: write `{hal,idf}_c3_ds3231` and `bench/c3/ds3231.toml`, then pass `c3/ds3231` on a ZS-042 module.
The core and driver are host-tested only; the open hardware questions are in the feature doc.
See [Feature: DS3231 v1](features/ds3231-v1.md).

## Near term — BH1750 examples and hardware validation

**Goal:** lift `tamer::bh1750` out of experimental: write `{hal,idf}_c3_bh1750` and `bench/c3/bh1750.toml`, then pass `c3/bh1750` on a GY-302 module.
The core and driver are host-tested only; the open hardware questions are in the feature doc.
See [Feature: BH1750 v1](features/bh1750-v1.md).

## Near term — GPIO LED and Blinker

**Goal:** ship `tamer::led::{Led, Polarity, Blinker}` and an `output_led` helper per tier in a wave-listed `tamer` line, so rustyfarian-kiteduino drops its local `lanternist::led`.
One app drives the LED in both tiers; only pin construction and the time source differ.
See [Feature: GPIO LED v1](features/led-v1.md).

## Near term — Quadrature encoder

**Goal:** ship `rotary::QuadratureEncoder<'d>`, an interrupt-driven A/B encoder without a button, with one constructor and method set in both tiers, so rustyfarian-kiteduino's button-less encoder stops losing fast turns to polling.
The A/B code moves out of the hal `InterruptEncoder` and the idf `Encoder`, which wrap it with unchanged API; the C3 bench reruns both as the regression check.
See [Feature: Quadrature encoder v1](features/quadrature-encoder-v1.md).

## Near term — RX8130 real-time clock

**Goal:** ship `tamer::rx8130`, an Epson RX8130CE driver with calendar read and set, the `VLF` time-lost flag and one daily alarm on `AIE`, for Kiteduino's 08 and 09 examples.
The chip-independent calendar types move out of `ds3231` into `tamer::calendar`, which `ds3231` re-exports unchanged while it is still unreleased.
Desk work and host tests only here; Kiteduino runs the hardware check on its v3 carrier.
See [Feature: RX8130 v1](features/rx8130-v1.md).

## Near term — IR hardware validation

**Goal:** confirm the IR bridge on hardware and close its feature doc; `c6/ir-tx` (C6 transmit, C3 receive) passed on 2026-11-21.
- `c3/ir-rx`: `hal_c3_ir_rx` decodes 20 consecutive NEC frames from `hal_c6_ir_tx`; ready to run.
- Logic analyser run: the RMT carrier on C6 GPIO 3 and C3 GPIO 10, expected 38005 Hz at 33 %; waits on an FX2 24 MHz analyser.
- Close-out: lasting decisions into an ADR, the feature doc deleted.
- Candle-codec runs belong to `rustbox-peripherals`; the esp-idf tier stays out of scope.

See [Feature: IR codec v1](features/ir-codec-v1.md).

## Near term — Temporary dependency holds

**Goal:** remove each hold as soon as its upstream condition is met; both exist only because a fresh resolve breaks the build.
- `libc` held below 0.2.192 in the idf tier: drop when an `esp-idf-sys` release stops checking `flock`.
- `esp-rom-sys` held at `=0.1.5` in the hal tier: drop with the wave that moves `esp-hal` to 1.3.

See [project lore](project-lore.md), "Build & Validation".

## Mid term — IRAM-safe interrupt handler

**Goal:** run the encoder ISR from SRAM so edges survive flash-cache-off windows (NVS / OTA writes).
The ESP-IDF `rotary::Encoder` now runs its ISR from IRAM in both modes, and `EncoderConfig::iram_isr` opts into the IRAM-flagged GPIO service; code is landed, not yet validated on hardware.
Still open: the bench gates `s3/rotary-nvs` and `c3-rotary/rotary-nvs`, the OTA bench pair (not written; it needs an OTA partition table for the example), and the removal of the README caveat with the patch release.
Promote to Near term when the knob adopts OTA or the clock / beekeeper adopt the encoder.
See [Feature: IRAM-Safe ISR v1](features/iram-safe-isr-v1.md).

## Long term — Display UI logic

**Goal:** own only the pure UI-logic gaps above a display, never a display abstraction ([ADR-008](adr/008-display-scope.md)).
Rendering stays with `embedded-graphics`, layout with `embedded-text` / `embedded-layout`, and bus / rotation / backlight glue with the chip tiers.
Two modules land on demand: touch-region hit-testing (`TouchPoint` → region id, composes `tamer::touch`) and framebuffer dirty-rect diffing.
`tamer` takes no `embedded-graphics` dependency, even feature-gated; APIs freeze only at a second consumer.

## Long term — `ws2812` merge decision

**Goal:** decide whether `rustyfarian-ws2812` folds in as just another output peripheral or stays a sibling.
Resolve when an addressable-LED consumer next tests the boundary (see [VISION.md](../VISION.md)).
Kiteduino's plain GPIO LED did not: `tamer::led` stands on its own, and pennant can follow a `Blinker` through one app line.
Open: should pennant take `KeyState` directly, at the cost of a `tamer` dependency?

---

## Open Questions

| Question                                                 | Blocks                | How to resolve                                                    |
|:---------------------------------------------------------|:----------------------|:------------------------------------------------------------------|
| Fold `ws2812` in vs. keep it a sibling?                  | ws2812 merge decision | Decide at the next addressable-LED consumer                       |
| Do battery / charging devices count as peripherals here? | Power-device drivers  | Lean `rustyfarian-power`; revisit if a charging IC needs a driver |
