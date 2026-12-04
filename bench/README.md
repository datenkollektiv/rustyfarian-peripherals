# Bench

Guided hardware checks for the final hardware pass, one directory per board ([ADR-011](../docs/adr/011-adopt-rustyfarian-bench.md)).
The runner is [`rustyfarian-bench`](https://github.com/datenkollektiv/rustyfarian-bench), pinned to `v0.9.0` in the justfile; `RUSTYFARIAN_BENCH=<path>` uses a local checkout.

| Where | Source of truth for |
|:--|:--|
| `<board>/<check>.toml` | what a check does (header comment and `say` lines) |
| `<board>/README.md` | the board's wiring and its check names |
| [`release-plan.md`](../release-plan.md) § Final hardware pass | gate results |
| `bench.toml` | build and flash commands, boards |

| Board | Directory | Last full pass |
|:--|:--|:--|
| CrowPanel 1.28" HMI (ESP32-S3) | [s3/](s3/) | 2026-11-11 |
| ESP32-C3 SuperMini | [c3/](c3/) | open |
| ESP32-C3 SuperMini, EC11 rig | [c3-rotary/](c3-rotary/) | open |
| ESP32-C6-DevKitC-1 | [c6/](c6/) | open |
| ESP32-WROOM-32 DevKit | [esp32/](esp32/) | open |
| Adafruit ESP32 Feather V2 | [esp32-feather/](esp32-feather/) | open |

A full pass is every gate of the board in both modes, as recorded in the release plan; the date is taken from those rows, never ahead of the run.

## Running

```sh
just bench <board> <check> --unattended    # log-judged steps only; walk away
just bench <board> <check> --attended --no-build   # the steps that need a person
just bench <board>                          # every check of the board
just bench-list                             # all scenarios
just bench-detect                           # chip and MAC per port
```

Add `--port <port>` when two boards of the same chip are attached (`c3` and `c3-rotary`, `esp32` and `esp32-feather`).
A MAC pin in the git-ignored `bench/bench.local.toml` replaces `--port`.
A gate passes only when both modes pass on the same commit; record it as one row in the release plan.
Logs and `results.jsonl` stay local and git-ignored, because they record board MACs.

## Remote bench

`just bench-submit BOARD EXAMPLE` builds here, writes the merged image (`just bench-image`), uploads it with the scenario to a bench host's `rustyfarian-bench serve`, waits, and exits with the verdict.

```sh
just bench-submit c6 hal_c6_b3f
just bench-boards
```

The settings come from the environment first, otherwise from `shared-secrets/secrets.env`, a SOPS-encrypted dotenv decrypted in memory only (`scripts/bench-remote-env.sh`, as in the sibling rustyfarian repos):

| Key                        | Required | Meaning                                            |
|:---------------------------|:---------|:---------------------------------------------------|
| `RUSTYFARIAN_BENCH_URL`    | yes      | Bench host, e.g. `https://bench.example.net:8443`  |
| `RUSTYFARIAN_BENCH_TOKEN`  | yes      | Bearer token                                       |
| `RUSTYFARIAN_BENCH_CA_B64` | no       | Base64 of the bench's private CA certificate (PEM) |

- An exported `RUSTYFARIAN_BENCH_CA` (a PEM file path) wins over `RUSTYFARIAN_BENCH_CA_B64`.
- `shared-secrets/` and `.sops.yaml` are git-ignored, because this repository is public; set them up once, then run `just secrets-edit`.
- `--check NAME`, `--no-build` and `--image PATH` pass through.
- The remote run is unattended: only the steps without a `confirm` or `attended = true` run, so its verdict is never a full pass and ticks no gate.
- The host picks a board by chip, and its boards may carry none of the rig's parts: a remote pass shows the firmware boots and runs without a crash, and a step that waits for a sensor line fails there.

## If it hangs

- No port: the board sleeps or sits in download mode; replug it, holding BOOT only if it is truly stuck.
- Output ends in `waiting for download` on the S3: power-cycle it without BOOT (see lore).
- Ctrl-C ends a run; it is recorded as `aborted`.
