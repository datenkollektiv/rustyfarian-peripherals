# AGENTS.md

> Fast-path operating guide for AI coding agents on this project.
> Prefer repository truth over assumptions — check the files referenced below.

## Project Overview

`rustyfarian-peripherals` is a Cargo workspace of reusable **hardware peripheral** crates for embedded Rust.

- Input: pins, debounce, presence, rotary encoders, analog controls, button events, Hall/tilt sensing.
- Output: tone/buzzer sequencing.
- The design is **sans-io**: pure decoding/timing/rendering logic lives in a `no_std` crate with no hardware dependency.
- Two thin hardware tiers (esp-hal, ESP-IDF) provide the GPIO glue.
- Target hardware: ESP32 (RISC-V C3/C6 and Xtensa ESP32/S3).
- `tamer` also links on 8-bit AVR (ATmega328P, Arduino Nano); there is no AVR tier crate.
- MSRV is `1.88` for `tamer` and `signwriter`.
- The two hardware tiers declare `1.95` (required by `esp-hal 1.2`; the ESP-IDF tier matches by policy).
- It is the peripheral layer of the rustyfarian family.
- LED output lives in the separate `rustyfarian-ws2812` repo, which this repo never depends on.

## Architecture

Four workspace members under `crates/`:

- `tamer` (`no_std`): pure logic behind traits with `Noop*` mocks.
- `tamer` modules: `debounce`, `presence`, `rotary`, `button`, `analog`, `range_map`, `smoothing`, `hall`, `tilt`, `mpu6050`, `bme680`, `sht3x`, `hx711`, `ds3231`, `calendar`, `rx8130`, `bh1750`, `tone`, `morse`, `staged`, `touch`, `hotplug`, `polarity`, `led`, `hysteresis`, `line`, `edge`, `i2c_scan`.
- `signwriter` (`no_std`): graphics-side driver for 128x64 I2C OLEDs (SSD1306 and SH1106) behind `embedded-graphics` `DrawTarget`.
- `signwriter` hot-plugs through `tamer::hotplug`; see [ADR-013](docs/adr/013-signwriter.md).
- `rustyfarian-esp-hal-peripherals` (`no_std`): bare-metal esp-hal drivers plus device examples.
- It ships async `rotary::Encoder` (edge futures; `embassy` feature for examples) and re-exports `tamer`.
- `rustyfarian-esp-idf-peripherals` (`std`, ESP-IDF): ESP-IDF drivers.
- It ships `rotary::Encoder` (interrupt-driven, persistent raw-FFI) and re-exports `tamer`.
- Both tiers have an opt-in `led` feature that enables `tamer/hal` and ships `led::output_led`, which builds the LED pin already at its off level.
- Both tiers have an opt-in `button` feature that enables `tamer/hal` and ships `button::input_button`, which sets the pull and seeds the decoder from the pin.
- A tier helper that returns a pin-generic `tamer` type returns a public alias named after the helper (`output_led` returns `OutputLed<'d>`, `input_button` returns `InputButton<'d>`) in the helper's module in both tiers ([ADR-017](docs/adr/017-tier-helper-aliases.md)).
- Both tiers have an opt-in `hx711` feature that enables `tamer/hx711` and ships the `hx711::MaskedSection` interrupt mask ([ADR-016](docs/adr/016-clocked-gpio-drivers-in-tamer.md)).
- Both tiers have an opt-in `rx8130` feature that enables `tamer/rx8130` and `tamer/hal`, with no tier module.
- Both tiers have an opt-in `ds3231` feature that enables `tamer/ds3231` and `tamer/hal`, with no tier module.
- The `rx8130` and `ds3231` driver types reach a consumer through the tier's `pub use tamer::*` glob.

The pure logic in `tamer` is the contract.
The hardware crates are thin wrappers that delegate all decoding/rendering to it.
`embedded-hal`'s `InputPin` (and the relevant output/bus traits) is the seam, behind `tamer`'s optional `hal` feature.
Each hardware tier has a `board` module, selected by one `board-*` feature per board, that names the board's I2C pins for examples ([ADR-014](docs/adr/014-board-profiles.md)).

`tamer` has these opt-in features:

- `hal`: embedded-hal adapters.
- `hal-async`: implies `hal`; async runners over `embedded-hal-async`.
- `bme680`: BME680 register map and compensation.
- `sht3x`: SHT3x command set, CRC-8, fixed-point conversion and single-shot machine; the I2C driver needs `hal`.
- `hx711`: HX711 load-cell ADC sign extension, tare / scale / temperature math and the `InterruptMask` trait; the clocked driver needs `hal` (ADR-016).
- `ds3231`: DS3231 real-time clock BCD calendar codec, validated `DateTime`, battery-backed daily alarm and status / temperature decoding; the I2C driver needs `hal`.
- `rx8130`: Epson RX8130CE real-time clock calendar codec, battery-backed daily alarm and status flags, sharing the `calendar` types with `ds3231`; the I2C driver needs `hal`.
- `bh1750`: BH1750FVI ambient-light sensor opcodes and fixed-point lux conversion; the I2C driver needs `hal`.
- `tilt`: `atan2` trig via `micromath`.
- The default build is dependency-free.

`signwriter` is the graphics side of the workspace: it owns the OLED driver and the `embedded-graphics` `DrawTarget`, and it depends on `tamer` only for `hotplug`.
`tamer` never depends on `signwriter` or on `embedded-graphics` ([ADR-008](docs/adr/008-display-scope.md), [ADR-013](docs/adr/013-signwriter.md)).

## Development Workflow

`just` is the canonical interface — CI calls the same recipes, so local and CI behaviour cannot drift.
Host work needs only `rustc`, `cargo`, and `just`.

- `just check` / `just test`: check / host-test the pure core (`-p tamer`) and `signwriter` (`-p signwriter`).
- `just clippy`: clippy, warnings denied.
- `just verify`: non-modifying gate — fmt-check + check + clippy + test.
- `just pre-commit`: `fmt` then `verify` (modifies files).
- `just ci`: CI-equivalent host gate — `verify` + `deny` (`just audit` runs on its own).
- `just ci-fmt` / `ci-clippy` / `ci-test` / `ci-deny` / `ci-audit`: one host CI job each (`ci-test` = check + test).
- The GitHub host jobs call exactly one of the host `ci-*` recipes.
- `just ci-riscv` / `ci-xtensa` / `ci-avr` / `ci-avr-upstream`: one device CI job each (cross-target workflows).
- The AVR upstream form is the weekly canary.
- `just ci-idf <chip>`: ESP-IDF tier for one chip (`esp32`, `c3`, `c6` or `s3`) — check + clippy, then link `idf_<chip>_b3f`.
- `just act [job]`: run workflow jobs locally through `act`.
- `just act` with no args runs the five host jobs.
- `just act idf:chip:c3` runs one matrix cell.
- `just act list` lists the jobs.
- `just test-all-features` / `just clippy-all-features`: exercise the `hal`, `hal-async`, `bme680`, `sht3x`, `hx711`, `ds3231`, `rx8130`, `bh1750` + `tilt` features.
- `just check-hal` / `just check-idf`: check a hardware tier on device targets (`check-hal`: C3 + S3; `check-idf`: C3).
- `just check-matrix`: check and clippy both tier libraries on all four ESP32 chips, one at a time.
- `check-matrix` is slow, needs `espup`, and is not part of `verify`.
- `just check-matrix-hal-chip <chip>` / `just check-matrix-idf-chip <chip>`: one chip of the matrix; `<chip>` is `esp32`, `esp32c3`, `esp32c6` or `esp32s3`.
- `just build-matrix`: build and link the `b3f` smoke example for every chip on both tiers (`-hal` / `-idf` forms).
- `check-matrix` never links.
- `just build-all-examples [prefix]`: build and link every example of both tiers on its chip, flashing nothing; the release gate, because only a link sees an SDK function ESP-IDF declares but does not build.
- `KEEP_GOING=1` makes it continue past a failure.
- `just setup [esp|avr|tools]`: install what a fresh clone is missing (no args: all).
- `just setup avr` installs the pinned AVR nightly (`nightly-2025-04-27`) with `rust-src` via `rustup`.
- `just check-avr-target`: check `tamer --features hal` on `avr-none` (needs `just setup avr` and `avr-gcc`).
- `just build-avr-example` / `just build-avr-example-upstream`: build every bin of `examples/avr-nano-tamer` with `--locked`.
- The upstream form builds a throwaway copy against avr-hal `main` (weekly canary).
- `just examples` / `just build-example <name>` / `just run <name>`: list / build / flash+monitor device examples.
- `just deny` / `just audit` / `just doctor`: license-advisory checks / RUSTSEC audit / tooling report.

Each GitHub Actions job runs exactly one `just ci-<job>` recipe, so a job reproduces locally with that recipe.
The workflows call the shared `datenkollektiv/rustyfarian-ci` at `@v1`; `RUSTYFARIAN_CI=../rustyfarian-ci` makes `just act` use a local checkout instead.
The `esp` toolchain (`just setup esp`, via espup) is needed only for the hardware crates and examples.
Their device target config, including the ESP-IDF pin, is the committed `.cargo/config.toml`.

### On-device checks

`just bench <board> [check]` runs a guided on-device check from `bench/<board>/`, builds and flashes it, and judges each step; `bench/README.md` lists the boards and checks.
`just bench-list` lists every scenario, and `just bench-detect` shows the chip and MAC of each connected board.
The runner is `rustyfarian-bench`; `RUSTYFARIAN_BENCH=<path>` points the recipes at a local checkout instead of the pinned `v0.9.0` release (ADR-011 records the pin and the bench layout).
Bench logs and `results.jsonl` are git-ignored, because they record board MACs.
The C3 has two rigs, `c3` and `c3-rotary` (the EC11); with both attached, pass `--port`.

### Chip matrix

Every tier's library is checked and linted on all four ESP32 chips, and `tamer` links on AVR.
The chip tokens below are the recipe arguments and the example-name tokens.

| Chip | Recipe argument | Example token |
|:-----|:----------------|:--------------|
| ESP32 (WROOM-32, Feather V2) | `esp32` | `esp32` |
| ESP32-C3 | `esp32c3` | `c3` |
| ESP32-C6 | `esp32c6` | `c6` |
| ESP32-S3 | `esp32s3` | `s3` |

The matrix runs one chip at a time so that target directories and the RAM disk do not fill up.
ESP-IDF builds for every chip use `cargo +esp`, and Xtensa esp-hal builds do too.
The AVR gate covers `tamer` only, on `avr-none` with the pinned nightly.
Feature examples stay on their reference chip unless a second bench board carries the part (the OLED, SHT3x and HX711 pairs), while rotary examples exist per chip.
The decisions behind the matrix are in `docs/features/chip-matrix-v1.md`.

## Key Conventions

**Sans-io boundary.** Anything host-testable must stay out of the hardware crates
and live in `tamer`. A green host run must mean the decode/render logic is
verified. Never put pure logic inside an esp-hal/esp-idf wrapper.

**Trait-first + `Noop*` mocks.** Every hardware *interaction* is behind a trait;
ship its `Noop*` mock in the same change (the rule applies to interaction traits,
not pure value modules like `tone`). Consumers test against these mocks.

**Demand-driven.** Add primitives and tier adapters when a downstream project
needs them, not speculatively — glue stays inline in the first example until a
second consumer justifies a shared adapter.

**Chip cfg seam.** Both hardware crates' `build.rs` emit `cfg(esp32)` /
`cfg(esp32s3)` from the target triple (with `rustc-check-cfg` registration) so
driver code branches without depending on esp-hal's own cfgs, which do not
propagate to dependents.

**Exact-pinned esp stacks.** The `esp-hal` / `esp-idf` stacks are pinned with `=`
in `[workspace.dependencies]`, coordinated with the sibling repos' release waves —
never caret. See the rationale comments there.

**Documentation style.**

- One sentence per line.
- Use `sh` / `shell` / `text` fences (not `bash`).
- Never put comments inside code snippets — explanatory text goes above.
- ADRs follow the Michael Nygard format under `docs/adr/NNN-short-description.md`.
- Feature docs go in `docs/features/name-vN.md`.

**Example naming.** `{hal|idf}_{chip}_{name}` (chip ∈ `c3|c6|s3|esp32`, the family chip tokens; `scripts/lib.sh` also accepts `esp32c3`, `esp32c6` and `esp32s3`),
e.g. `hal_c3_passive_buzzer_arpeggio`, `idf_s3_rotary`, `hal_esp32_rotary_isr`.

## Shared-logic ladder (ADR-010)

Shared tier logic takes the lowest rung that fits, as `docs/adr/010-shared-logic-ladder.md` records.
The rungs and the review rule match `rustyfarian-network` ADR-023, `rustyfarian-power` ADR-004 and `rustyfarian-ws2812` ADR-012.

- **Rung 1, generic driver (default):** `bme680::Bme680` and `mpu6050::Mpu6050` in `tamer`, generic over `embedded-hal` traits.
- **Rung 2, event machine:** `update(sample, now) -> Option<Event>`, for example `rotary::QuadratureDecoder`, `button::ButtonDecoder`, `touch::TouchTracker` and `presence::PresenceSession`.
- **Rung 3, action machine:** `poll(input) -> Action` with a thin loop per tier, for example `bme680::ForcedConversion` and `mpu6050::OffsetSampler`.
- **Review rule:** a branch in a tier adapter that is not an error or event mapping is logic and moves into `tamer`.
- **Time is an input:** a machine never reads a clock; the caller passes `now`.

## Coding Principles

- **State assumptions** before starting.
- If a task has multiple valid interpretations, present them rather than picking silently.
- **Simplicity first.** Minimum code that solves the problem.
- No features beyond what was asked.
- No abstractions for single-use code.
- No error handling for impossible scenarios.
- **Surgical changes.** Touch only what the task requires.
- Do not improve adjacent code, comments, or formatting.
- Every changed line should trace directly to the request.
- When your changes create orphans (unused imports, variables, functions), remove them.
- Do not remove pre-existing dead code unless asked.

## Important Files

- `justfile` — every standard task; read first when unsure how to build/test
- `Cargo.toml` (root) — workspace metadata and the exact-pinned hardware-dep stacks
- `.cargo/config.toml` — device target config: default target, per-target rustflags / runners / linkers, the `ESP_IDF_VERSION` pin
- `crates/tamer/src/lib.rs` — the pure-core contract and the pattern new primitives follow
- `docs/key-insights.md` — CI/build conventions and resolved gotchas
- `docs/project-lore.md` — non-obvious hardware/build discoveries
- `docs/adr/` — architecture decisions (raw-FFI interrupts, I2C bus pattern, etc.)
- `VISION.md` / `docs/ROADMAP.md` — what this is for and what's planned
- `CHANGELOG.md` — release history (Keep a Changelog format)
