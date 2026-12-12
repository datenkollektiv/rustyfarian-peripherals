---
gate: none
desk-work: available
---

# Feature: GPIO LED v1

Requested from rustyfarian-kiteduino (var/requests/tamer-led/README.md), 2026-12-12.

A plain on/off LED over any `embedded-hal` `OutputPin`, plus a pure blink pattern, so one app drives an LED identically on esp-hal and esp-idf.
The first consumer blinks the ESP32-C3 SuperMini onboard LED (GPIO 8, active low) in both tiers.
Addressable LEDs stay out of scope: this does not settle the `ws2812` merge question.

## Decisions
| Decision | Reason | Rejected Alternative |
|:--|:--|:--|
| `tamer::led::Led<P: OutputPin>` behind `hal`, no own feature | A pin primitive, as `ButtonInput`; Kiteduino's API as proposed | A `led` tamer feature |
| `new` drives off; `on`, `off`, `toggle`, `is_on` as requested | Kiteduino swaps `lanternist::led` by imports only | `StatefulOutputPin` for `toggle` |
| State changes only after a successful pin write | A failed write leaves `is_on` true to the pin | Update state first |
| Add `set(on: bool)` and `release(self) -> P` | Lets a `Blinker`/`MorseKeyer` drive it; `release` as every driver | Requested API only |
| One `Polarity` in `tamer::polarity`, re-exported by `presence` and `led` | Root and prelude already export `presence::Polarity` | `led::Polarity` twin; `LedPolarity` |
| Pure `tamer::led::Blinker`: `start(now)`, `update(now)`, `output() -> KeyState` | Same shape as `MorseKeyer`; apps differ only in their time source | Blocking blink with a delay |
| `Blinker` emits `KeyState` only, generic over no LED type | One app line drives a `Led` or a pennant `StatusLed` (WS2812) | `Blinker<L: Led>` |
| Tier helper `led::output_led(pin, polarity)` in both tier crates | Builds the pin already at the off level; one call per tier | Board helpers (`onboard_led`) |
| Helper returns honest types: hal `Led<Output>`, idf `Result<_, EspError>` | Only the `?` line differs between the two apps | `Result<_, Infallible>` on hal |
| Tier feature `led = ["tamer/hal"]`, opt-in | Tier libraries keep the pure `tamer` by default, as `hx711` | Always-on `tamer/hal` |
| Examples `{hal,idf}_c3_blink`, loop line-for-line identical | Proves the both-tier promise in code | Kiteduino's examples as proof |

## Constraints
- `tamer` stays `no_std`, alloc-free, panic-free and without `unsafe`; MSRV 1.88.
- `tamer::presence::Polarity` and `tamer::Polarity` keep working: the move is not a breaking change.
- Kiteduino's `use tamer::led::{Led, Polarity}` and its calls compile unchanged.
- `Blinker` never touches a pin and is host-tested over tick boundaries.
- The helper must keep C3 GPIO 8 high from the moment it becomes an output.

## Open Questions
- [x] Does esp-idf `PinDriver::output` drive low briefly before the helper sets the off level? Yes on esp-idf (it only switches the direction and leaves the latch at 0, so an active-low pin lights); the esp-idf helper writes the off level with `gpio_set_level` first. No on esp-hal: `Output::new` latches the level before enabling the driver.
- [x] `Blinker` modes: repeating only in v1 (plus `stop`); a one-shot mode waits for a consumer, Kiteduino being the only one.
- [ ] Which wave-listed `tamer` line ships it (crate-maintainer); Kiteduino waits on it.
- [ ] Should pennant take `KeyState` directly? That adds a `tamer` dependency, so it is the `ws2812` merge question.
- [ ] Tell rustyfarian-network its stale `ActiveLowLed` can go; their call.

## State
- [x] Design approved
- [x] Core implementation (`Polarity` move, `Led`, `Blinker`)
- [x] Tier helpers and `{hal,idf}_c3_blink` examples
- [x] Tests passing (`just verify`)
- [x] Documentation updated (CHANGELOG, features index, ROADMAP)
- [ ] Released in a wave-listed `tamer` line

## Session Log
- 2026-12-12 — Feature doc created via /feature dialog from the Kiteduino request
- 2026-12-12 — Implemented: `tamer::polarity`, `tamer::led` (`Led`, `Blinker`), tier `led` features and `output_led`, `{hal,idf}_c3_blink`, bench check `c3/blink`; `just verify` green; hardware run pending
