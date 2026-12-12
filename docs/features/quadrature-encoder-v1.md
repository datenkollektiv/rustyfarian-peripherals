---
gate: none
desk-work: available
---

# Feature: Quadrature encoder v1

Requested from rustyfarian-kiteduino (var/requests/quadrature-encoder/README.md), 2026-12-12.

A button-less, interrupt-driven `rotary::QuadratureEncoder<'d>` with one constructor and method set in both tiers, for encoders wired A/B only.
The hal `InterruptEncoder` and the idf `Encoder` are recomposed on top of it, with unchanged public API.

## Decisions
| Decision | Reason | Rejected Alternative |
|:--|:--|:--|
| Extract `QuadratureEncoder`; the button types wrap it as `{ quad, button, button_sm }` | One ISR path per tier; the A/B code moves, not rewritten | `InterruptEncoder::without_button` with `Option<Input>` |
| `new(a, b)`, `new_with_config(a, b, EncoderConfig)` | Same shape as the button types; idf needs `iram_isr` | A `steps_per_detent` argument; a new quad-only config |
| Getters: `position`, `set_position`, `reset`, `isr_count`, `edge_count`, `skipped_count`, pin levels | The A/B half of today's API, as is | A new position-only trait in `tamer` |
| No `RotaryEncoder` impl | The trait is button-centric (`update`, `is_button_pressed`) | A no-op button half |
| Wrapper has no `Drop`; `quad` is declared first | Field order then gives today's teardown: quad's `Drop`, its pins, the button | Keep the outer `Drop` calling into `quad` |
| hal: `quad` built first; idf: checks, button `PinDriver`, then `quad` | hal keeps `AlreadyInUse` before any pin; idf leaves no ISR service on a button error | One shared order for both tiers |
| No feature, no alias | `rotary` is always built; tier-defined types need no alias (ADR-017) | A `quadrature` feature |
| idf `rotary` gets `pub use tamer::rotary::*;`; the private `QuadratureDecoder` import goes | ADR-017 re-export rule; the private import shadows the glob (E0603) | Keep the explicit re-exports |
| idf construction `info!` lines become `debug!` (five calls) | Both tiers print the same boot output | Keep them; a config switch |
| Amend [ADR-017](../adr/017-tier-helper-aliases.md): a type exported under one name in both tiers has one contract | `rotary::Encoder` is async on hal, interrupt-driven on idf | No written rule |

## Constraints
- No new `unsafe`; the idf ISR code and SAFETY reasoning move, and only their `Encoder` wording changes to `QuadratureEncoder`.
- `InterruptEncoder` and idf `Encoder` keep their signatures, bounds, `RotaryEncoder` impls and errors.
- `tamer` does not change; decoding stays in `QuadratureDecoder::update` (ADR-010).
- hal `QuadratureEncoder` is single-instance: it shares the encoder slot with `InterruptEncoder`, and `AlreadyInUse` documents that.
- idf allows several instances, so "one contract" means constructors and methods, not instance count; ADR-017 says so.
- hal precondition, documented on `new`: the app's handler calling `on_gpio_interrupt()` is installed first, or esp-hal's default handler disarms the pin after one edge.
- The idf IRAM placement holds: `just check-isr-placement` passes.
- No `unwrap` or `expect` in library paths.

## Open Questions
- [x] Do the examples also loop construct/drop to prove teardown? Answered: rebuild once at boot (user choice); the hal example prints `Encoder rebuild failed` on error, and the bench checks `teardown ok`.
- [ ] Which release carries it, with the `led` aliases or later (maintainer's call)?

## State
- [x] Design approved
- [x] `QuadratureEncoder` in both tiers; `InterruptEncoder` and `Encoder` recomposed
- [x] Guards in both `lib.rs`; `just verify`, `check-hal`, `clippy-hal`, `check-idf`, `check-isr-placement`
- [x] `{hal,idf}_c3_quadrature` on A=GPIO 0, B=GPIO 1 (ADR-012)
- [ ] `c3-rotary/quadrature` bench check (`bench/c3-rotary/quadrature.toml`)
- [ ] Bench: new examples, then `hal_c3_rotary_isr`, `idf_c3_rotary`, `c3-rotary/rotary-nvs` as regression
- [x] Documentation (ADR-017, CHANGELOG, stale `IsrCriticalSection` comment in idf Cargo.toml)

## Session Log
- 2026-12-12 — Feature doc created via /feature from the Kiteduino request; code-reviewer checked the build and drop order, no blocker
- 2026-12-12 — Updated: added to ROADMAP Near term; request archived
- 2026-12-12 — Implemented both tiers, guards, the two examples and docs; host gates green, hardware and the bench checks open
