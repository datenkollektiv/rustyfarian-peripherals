# ADR-017: Tier helpers return a helper-named alias

## Status
Accepted (2026-12-12).

## Context
`tamer` adapters such as `led::Led<P>` and `button::ButtonInput<P>` are generic over an `embedded-hal` pin.
Each tier fills `P` with its own driver: esp-hal `Output<'d>` / `Input<'d>`, esp-idf `PinDriver<'d, Output>` / `PinDriver<'d, Input>`.
A consumer that keeps two tier crates alike (rustyfarian-kiteduino) had to restate that difference in its own aliases, once per type and tier.
The tier crates are the one place that must know each HAL's driver type.
Types the tiers define themselves (`AdcReader`, `rotary::Encoder`, `hx711::MaskedSection`) already share a name in both tiers.
A shared name does not promise a shared contract: `rotary::Encoder` is async on esp-hal and interrupt-driven on ESP-IDF.

## Decision
A tier helper that returns a `tamer` type generic over the tier's pin driver returns a public type alias.

- The alias is named after the helper in UpperCamelCase: `output_led` returns `OutputLed<'d>`, `input_button` returns `InputButton<'d>`.
- It has one lifetime parameter, `'d`, the pin's borrow, and no other parameters.
- It lives in the helper's module in both tiers, under the same path and name.
- The helper's error stays honest: esp-hal returns the alias directly where writes are infallible, esp-idf returns `Result<Alias<'d>, EspError>`.
- A `_with` variant that takes a config returns its base helper's alias: `input_button_with` returns `InputButton<'d>`.
- A tier module that shares a name with a `tamer` module re-exports that module's items, so the root `pub use tamer::*` glob keeps resolving.

Types the tier defines itself need no alias.

A type exported under one name in both tiers has one contract: the same constructors and the same method set.
The instance count and the error enum may differ, and the rustdoc of each tier states the difference.
`rotary::Encoder` is the known exception, async on esp-hal and interrupt-driven on ESP-IDF.
`rotary::QuadratureEncoder` is the first type built to the rule.

## Consequences
- A consumer writes `pub type OnboardLed = OutputLed<'static>;` identically in both tiers.
- Adding an alias is additive; renaming or removing one is a breaking change for the tier.
- The alias fixes the driver type, so a caller with an unusual driver (an open-drain `Flex`, say) uses the generic `tamer` type directly.
- `InputButton` reads as the reverse of `tamer`'s `ButtonInput`; the helper-name rule is what makes it predictable.
- A tier type that breaks the one-contract rule is recorded here as an exception, not left to drift.

## Alternatives Considered
| Alternative | Pros | Cons | Why Rejected |
|:--|:--|:--|:--|
| Every tier helper returns an alias | One uniform rule | Aliases a tier-own type to itself | Only pin-generic `tamer` types need one |
| Reuse the `tamer` name (`ButtonInput<'d>`) | No new names | Shadows the generic in the glob; breaks callers | Breaking, and ambiguous to read |
| Aliases in the `board` module | Next to the pin choice | `board` needs a profile (ADR-014) | Libraries must build without a profile |
| Consumers keep their own aliases | No tier change | Every consumer restates the HAL types | The tier is where the driver type is known |
