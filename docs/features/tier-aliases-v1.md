---
gate: none
desk-work: available
---

# Feature: Tier helper aliases v1

Requested from rustyfarian-kiteduino (var/requests/tier-output-aliases/README.md), 2026-12-12.

Each tier names what its pin helpers return, so a consumer writes `OutputLed<'static>` or `InputButton<'static>` in both tiers and never restates a HAL driver type.
Extends the unreleased `led` feature ([GPIO LED v1](led-v1.md)) and adds a button helper; the alias rule is [ADR-017](../adr/017-tier-helper-aliases.md).

## Decisions
| Decision | Reason | Rejected Alternative |
|:--|:--|:--|
| `led::OutputLed<'d>` in both tiers; `output_led` returns it | Consumers stop spelling `Led<Output>` / `Led<PinDriver<Output>>` | Per-consumer aliases (today's Kiteduino) |
| New tier `button` module: `InputButton<'d>`, `input_button` | Same split exists for `ButtonInput<Input>` / `<PinDriver<Input>>` | Button alias only, no helper |
| Alias named after its helper in UpperCamelCase | Predictable: `output_led` → `OutputLed`, `input_button` → `InputButton` | Reusing `ButtonInput`: shadows the generic, breaks callers |
| `input_button(pin, pull, polarity)`, plus `input_button_with(pin, pull, polarity, ButtonConfig)` | Shared `Polarity`, as `output_led`; the plain helper uses the default timing | `active_low: bool` as proposed; three timing arguments on every call |
| `tamer::button::ButtonConfig` (15 / 1000 / 300 ms default) | One pure default in `tamer`, no per-call constants in examples | Per-tier config like `EncoderConfig`; one helper with a config argument |
| Initial state read from the pin (`try_from_pin`) | No `initial_pressed` to get wrong | Explicit `initial_pressed` argument |
| Honest returns: hal `InputButton<'d>`, idf `Result<_, EspError>` | As `output_led`; only the `?` line differs | `Result<_, Infallible>` on hal |
| Tier `button` module re-exports `Pull` and `tamer::button::*` | Same import line in both tiers; root glob stays non-breaking | Callers import the HAL's `Pull` |
| Tier feature `button = ["tamer/hal"]`, opt-in | Libraries keep the pure `tamer` by default, as `led` | Fold into `led`; always-on |
| Aliases live in the helper's module, not in `board` | `board` needs a profile; libraries build without one (ADR-014) | `board::OnboardLed` |
| Written rule, scoped to pin-generic `tamer` types: [ADR-017](../adr/017-tier-helper-aliases.md) | Tier-own types (`AdcReader`, `Encoder`) already share names | "Every tier helper returns an alias" |

## Constraints
- Additive only: `tier::button::*` must still name every `tamer::button` item it named through the root glob.
- `OutputLed` keeps `output_led`'s behaviour: the pin is at the off level from the moment it is an output.
- Pin choice stays in the examples and ADR-012; the helpers take any pin.
- No new `unsafe`; the one in the idf `output_led` stays the only one.
- Shared code uses `Pull::Up` and `Pull::Down` only.
- esp-hal spells the no-pull variant `Pull::None` and esp-idf-hal spells it `Pull::Floating`.
- Both tiers stay line-for-line alike for the caller: same paths, names and argument order.

## Open Questions
- [x] Does esp-hal `Input` need a settle delay after enabling the pull before `try_from_pin` reads it? No delay added: `Input::new` writes the pull registers synchronously (esp-hal 1.2.3 `gpio/mod.rs:984-992`, `apply_input_config` at `:1900-1909`) and esp-idf `PinDriver::input` calls `set_pull` (esp-idf-hal 0.48.0 `gpio.rs:583-588`), neither waits; a high-capacitance line may read stale once, documented on `input_button`, and no hardware evidence asks for more.
- [x] A `{hal,idf}_c3_button` example pair on GPIO 3, or does a doc-test plus `just check` suffice for v1? No new `*_button` pair: the existing B3F examples (`hal_*_b3f`, `idf_*_b3f`) now use `input_button` on all four chips, and Kiteduino's 01 Buttons example is the first external consumer.

## State
- [x] Design approved
- [x] Tier aliases and `input_button` in both tiers
- [x] Tests passing (`just verify`, `just check-hal`, `just check-idf`)
- [x] Documentation updated (ADR-017, AGENTS.md, CHANGELOG, features index)

## Session Log
- 2026-12-12 — Feature doc created via /feature dialog from the Kiteduino request
- 2026-12-12 — Implemented `OutputLed`, the `button` module and feature in both tiers; settle question answered (no delay); no example in v1
- 2026-12-12 — Rewrote the eight B3F examples onto `button::input_button`; they print `click`, `double click` and `long press` besides `pressed` / `released`
- 2026-12-12 — Added `ButtonConfig` and `input_button_with`; `input_button` takes no timing and the examples drop their constants
