#!/usr/bin/env bash
set -euo pipefail
# check-isr-placement.sh — assert that an example's encoder ISR is IRAM-resident and calls no
# flash-resident code (docs/features/iram-safe-isr-v1.md, required change 7).
# Usage: scripts/check-isr-placement.sh [--symbol NAME] [--elf PATH] <example> [hal_dir [idf_dir]]
#   example: {hal|idf}_{chip}_{name}, chip ∈ {c3, c6, esp32, s3}
#   --symbol NAME: check NAME instead of rustyfarian_rotary_isr. A flash-resident symbol is the
#                  negative control: the check must fail on it.
#   --elf PATH:    check the already-built ELF at PATH and skip the build (the chip still comes
#                  from <example>); used to check pre-change builds.
#
# Builds the example (scripts/build-example.sh, release), then reads the linked ELF:
#   1. the symbol exists, sits in an .iram* section, and its address is inside the chip's IRAM window;
#   2. every 8-hex-digit address in its disassembly (call/jump targets, pc-relative `# addr`
#      comments, the Xtensa l32r operand and its literal value) lies outside the chip's flash-mapped
#      IROM/DROM windows. IRAM, ROM and peripheral targets pass; that is how the RISC-V __atomic_*
#      libcalls pass.
# Window values are from ESP-IDF v6.1 components/soc/<chip>/include/soc/soc.h. The ELF's own
# .flash* sections must lie inside those windows, or the table is stale and the check fails.
# Only direct references are checked; callees of the symbol are not followed.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
# shellcheck source=./lib.sh
. "$SCRIPT_DIR/lib.sh"

usage() {
    printf 'Usage: %s [--symbol NAME] [--elf PATH] <example> [hal_dir [idf_dir]]\n  example: {hal|idf}_{chip}_{name}\n' "$0" >&2
    exit 2
}

die() {
    printf 'error: %s\n' "$1" >&2
    exit 1
}

# in_range <value> <lo> <hi>: decimal values, hi exclusive
in_range() {
    [ "$1" -ge "$2" ] && [ "$1" -lt "$3" ]
}

# find_tool <tool> <toolchain dir name>: PATH first, then the espup and rustup toolchain trees
find_tool() {
    local name="$1" base="$2" d found=""
    if command -v "$name" >/dev/null 2>&1; then
        command -v "$name"
        return 0
    fi
    for d in "$HOME/.espressif/tools/$base"/*/"$base"/bin "$HOME/.rustup/toolchains/esp/$base"/*/"$base"/bin; do
        if [ -x "$d/$name" ]; then found="$d/$name"; fi
    done
    [ -n "$found" ] || return 1
    printf '%s\n' "$found"
}

symbol="rustyfarian_rotary_isr"
elf=""
while [ $# -gt 0 ]; do
    case "$1" in
        --symbol)
            [ $# -ge 2 ] || usage
            symbol="$2"
            shift 2
            ;;
        --elf)
            [ $# -ge 2 ] || usage
            elf="$2"
            shift 2
            ;;
        -*) usage ;;
        *) break ;;
    esac
done
[ $# -ge 1 ] || usage

example="$1"
hal_dir="${2:-$REPO_ROOT/target/hal}"
idf_dir="${3:-$REPO_ROOT/target/idf}"

cd "$REPO_ROOT"
resolve_example "$example" "$hal_dir" "$idf_dir"

case "$EX_MCU" in
    esp32)
        IRAM_LO=0x40080000 IRAM_HI=0x400AA000
        IROM_LO=0x400D0000 IROM_HI=0x40400000
        DROM_LO=0x3F400000 DROM_HI=0x3F800000 ;;
    esp32c3)
        IRAM_LO=0x4037C000 IRAM_HI=0x403E0000
        IROM_LO=0x42000000 IROM_HI=0x42800000
        DROM_LO=0x3C000000 DROM_HI=0x3C800000 ;;
    esp32c6)
        IRAM_LO=0x40800000 IRAM_HI=0x40880000
        IROM_LO=0x42000000 IROM_HI=0x43000000
        DROM_LO=0x42000000 DROM_HI=0x43000000 ;;
    esp32s3)
        IRAM_LO=0x40370000 IRAM_HI=0x403E0000
        IROM_LO=0x42000000 IROM_HI=0x44000000
        DROM_LO=0x3C000000 DROM_HI=0x3E000000 ;;
    *) die "no IRAM/flash window table for chip $EX_MCU" ;;
esac

if [ "$EX_XTENSA" = 1 ]; then
    base=xtensa-esp-elf
    case "$EX_MCU" in
        esp32) tool=xtensa-esp32-elf-objdump ;;
        esp32s3) tool=xtensa-esp32s3-elf-objdump ;;
    esac
else
    base=riscv32-esp-elf
    tool=riscv32-esp-elf-objdump
fi
if ! OBJDUMP=$(find_tool "$tool" "$base"); then
    die "$tool not found (run: just setup esp)"
fi

if [ -n "$elf" ]; then
    artifact="$elf"
else
    printf 'check-isr-placement: building %s (release)\n' "$example"
    if ! "$SCRIPT_DIR/build-example.sh" "$example" "$hal_dir" "$idf_dir"; then
        die "build of $example failed"
    fi
    artifact="$EX_TARGET_DIR/$EX_TARGET/release/examples/$example"
fi
[ -f "$artifact" ] || die "artifact not found: $artifact"
printf 'artifact: %s\n' "$artifact"
printf 'chip: %s  IRAM 0x%s..0x%s  IROM 0x%s..0x%s  DROM 0x%s..0x%s\n' \
    "$EX_MCU" "${IRAM_LO#0x}" "${IRAM_HI#0x}" "${IROM_LO#0x}" "${IROM_HI#0x}" "${DROM_LO#0x}" "${DROM_HI#0x}"

if ! symtab=$("$OBJDUMP" -t "$artifact" 2>&1); then
    die "$tool -t failed on $artifact"
fi
sym_info=$(awk -v s="$symbol" '$NF == s { print $1, $(NF-2); exit }' <<< "$symtab")
[ -n "$sym_info" ] || die "symbol '$symbol' not found in $artifact (missing or dead-stripped)"
sym_addr=${sym_info%% *}
sym_sec=${sym_info#* }
printf 'symbol: %s at 0x%s in section %s\n' "$symbol" "$sym_addr" "$sym_sec"

violations=0
refs=0
fail() {
    printf 'FAIL  %s\n' "$1" >&2
    violations=$((violations + 1))
}

# Step 1: placement
case "$sym_sec" in
    .iram*) ;;
    *) fail "$symbol: section $sym_sec, expected an .iram* section" ;;
esac
sym_val=$((16#$sym_addr))
if in_range "$sym_val" "$((IRAM_LO))" "$((IRAM_HI))"; then
    printf 'PASS  placement: %s 0x%s is inside the %s IRAM window\n' "$symbol" "$sym_addr" "$EX_MCU"
else
    fail "$symbol: 0x$sym_addr is outside the $EX_MCU IRAM window $IRAM_LO..$IRAM_HI"
fi

# Step 2: direct references from the symbol's body
if ! disasm=$("$OBJDUMP" -d --no-show-raw-insn --disassemble="$symbol" "$artifact" 2>&1); then
    die "$tool -d failed for $symbol"
fi
instr=$(grep -E '^[[:space:]]*[0-9a-f]+:' <<< "$disasm" || true)
while IFS= read -r line; do
    [ -n "$line" ] || continue
    iaddr=$(sed -E 's/^[[:space:]]*([0-9a-f]+):.*/\1/' <<< "$line")
    body=$(sed -E 's/^[[:space:]]*[0-9a-f]+:[[:space:]]*//' <<< "$line")
    stripped=$(sed -E 's/<[^>]*>//g' <<< "$body")
    for tok in $(grep -oE '[0-9a-f]{8}' <<< "$stripped" || true); do
        refs=$((refs + 1))
        val=$((16#$tok))
        region=""
        if in_range "$val" "$((IROM_LO))" "$((IROM_HI))"; then
            region=IROM
        elif in_range "$val" "$((DROM_LO))" "$((DROM_HI))"; then
            region=DROM
        fi
        if [ -n "$region" ]; then
            target_sym=$(sed -nE "s/.*${tok}[^<]*<([^>]*)>.*/\1/p" <<< "$body" | head -1)
            fail "$symbol: insn 0x$iaddr references 0x$tok in flash $region (target symbol: ${target_sym:-<none>}): $body"
        fi
    done
done <<< "$instr"
if [ "$violations" -eq 0 ]; then
    printf 'PASS  references: %d address(es) in %s disassembly, none in flash IROM/DROM\n' "$refs" "$symbol"
fi

# Step 3: the window table must agree with the ELF's own flash-mapped sections
if ! headers=$("$OBJDUMP" -h "$artifact" 2>&1); then
    die "$tool -h failed on $artifact"
fi
flash_secs=$(awk '$2 ~ /^\.flash/ && $3 != "00000000" { print $2, $4 }' <<< "$headers")
while read -r sname svma; do
    [ -n "$sname" ] || continue
    fv=$((16#$svma))
    if in_range "$fv" "$((IROM_LO))" "$((IROM_HI))" || in_range "$fv" "$((DROM_LO))" "$((DROM_HI))"; then
        :
    else
        fail "table: ELF section $sname at 0x$svma is outside the $EX_MCU flash windows (soc.h table is stale)"
    fi
done <<< "$flash_secs"

if [ "$violations" -gt 0 ]; then
    printf 'check-isr-placement: %s FAILED with %d violation(s) (%d address(es) checked)\n' \
        "$symbol" "$violations" "$refs" >&2
    exit 1
fi
printf 'check-isr-placement: %s OK (%d address(es) checked, none in flash)\n' "$symbol" "$refs"
