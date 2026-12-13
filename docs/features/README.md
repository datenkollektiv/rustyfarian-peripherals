# Feature Docs

A feature doc holds the design of one feature while it is in flight: decisions, constraints, open questions.
Durable rationale goes to an ADR (`docs/adr/`); what shipped is in [`CHANGELOG.md`](../../CHANGELOG.md); a shipped feature's doc is deleted, git keeps it.
Name files `feature-name-vN.md` and start from [`template.md`](template.md).

| Feature | Stage |
|:--|:--|
| [Chip matrix](chip-matrix-v1.md) | ships in 0.2.0 |
| [signwriter](signwriter-v1.md) | ships in 0.2.0 |
| [BME680 environmental sensor](bme680-v1.md) | experimental in 0.2.0 |
| [IR codec](ir-codec-v1.md) | ships in 0.2.1 (`tamer::ir` + esp-hal RMT bridge); C6 → C3 end to end passed, carrier unmeasured |
| [SHT3x temperature / humidity](sht3x-v1.md) | ships in 0.2.1; `c6/sht3x` rerun due (driver changed after its pass) |
| [HX711 load-cell scale](hx711-v1.md) | experimental in 0.2.1; hardware unverified |
| [DS3231 real-time clock](ds3231-v1.md) | experimental; host-tested, hardware unverified |
| [BH1750 ambient-light sensor](bh1750-v1.md) | experimental; host-tested, hardware unverified |
| [IRAM-safe ISR](iram-safe-isr-v1.md) | implemented (opt-in); bench validation pending |
| [GPIO LED](led-v1.md) | implemented; host-tested, examples link-checked, hardware unverified; ships with the next `tamer` line |
| [Tier helper aliases](tier-aliases-v1.md) | implemented; host gates and example link-checks only, hardware unverified; ships with the next tier release |
| [Quadrature encoder](quadrature-encoder-v1.md) | implemented; host gates and link checks, hardware unverified |
| [RX8130CE real-time clock](rx8130-v1.md) | experimental; host-tested, hardware unverified (Kiteduino v3 carrier) |
