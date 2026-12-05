// Emit chip-specific cfg flags from the Cargo target triple, so driver code can
// branch with #[cfg(esp32)] / #[cfg(esp32s3)] on the few ESP-IDF API
// differences between chips — without depending on the MCU env var or on cfg
// flags from another crate's build script (those do not propagate to
// dependents).
//
// The cargo:rustc-check-cfg lines register each key so Cargo's check-cfg lint
// does not warn about unexpected_cfgs.
//
// For ESP-IDF targets this build script also calls
// `embuild::espidf::sysenv::output()`, which re-emits esp-idf-sys's link args
// *and* its `esp_idf_*` sdkconfig cfgs for this crate — neither propagates from
// a dependency's build script on its own. That is how
// `cfg(esp_idf_freertos_unicore)` reaches `rotary` (verified: it appears in
// this crate's build-script output on the C3). If it ever stopped arriving, a
// single-core build fails to compile rather than misbehaving: the dual-core
// branch calls `esp_ipc_call_blocking`, which unicore bindings do not contain.
// See rustyfarian-esp-idf-power/build.rs.
//
// `cfg(opt_level_0)` is emitted when cargo builds this crate at `opt-level = 0`
// (cargo's `OPT_LEVEL` env var for the crate being built). At that level `core`
// atomics and `read_volatile` are out-of-line calls into flash, which the
// IRAM-safe rotary ISR must not make; `rotary` rejects `iram_isr` on it.
// Optimised levels (1, 2, 3, s, z) inline them; debug assertions are a second,
// separate cause, which `rotary` checks with `cfg!(debug_assertions)`.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(esp32)");
    println!("cargo:rustc-check-cfg=cfg(esp32s3)");
    // Chip cfgs for the `board` profile mismatch checks.
    println!("cargo:rustc-check-cfg=cfg(esp32c3)");
    println!("cargo:rustc-check-cfg=cfg(esp32c6)");
    // Emitted by esp-idf-sys for single-core FreeRTOS builds (C3, C6); gates
    // the dual-core-only IPC teardown barrier in `rotary`.
    println!("cargo:rustc-check-cfg=cfg(esp_idf_freertos_unicore)");
    // Emitted below when this crate is built at `opt-level = 0`; see above.
    println!("cargo:rustc-check-cfg=cfg(opt_level_0)");
    println!("cargo:rerun-if-env-changed=OPT_LEVEL");
    if std::env::var("OPT_LEVEL").as_deref() == Ok("0") {
        println!("cargo:rustc-cfg=opt_level_0");
    }

    let target = std::env::var("TARGET").unwrap_or_default();
    match target.as_str() {
        "xtensa-esp32-espidf" => println!("cargo:rustc-cfg=esp32"),
        "xtensa-esp32s3-espidf" => println!("cargo:rustc-cfg=esp32s3"),
        "riscv32imc-esp-espidf" => println!("cargo:rustc-cfg=esp32c3"),
        "riscv32imac-esp-espidf" => println!("cargo:rustc-cfg=esp32c6"),
        _ => {}
    }

    if target.ends_with("-espidf") {
        embuild::espidf::sysenv::output();
    }
}
