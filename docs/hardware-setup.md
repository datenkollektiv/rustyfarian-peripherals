# Hardware Setup Guide

Board wiring lives with the bench, one page per board:

| Board | Wiring |
|:--|:--|
| CrowPanel 1.28" HMI (ESP32-S3) | [`bench/s3/README.md`](../bench/s3/README.md) |
| ESP32-C3 bench rig and SuperMini | [`bench/c3/README.md`](../bench/c3/README.md) |
| ESP32-C3 SuperMini, EC11 rig | [`bench/c3-rotary/README.md`](../bench/c3-rotary/README.md) |
| ESP32-C6-DevKitC-1 | [`bench/c6/README.md`](../bench/c6/README.md) |
| ESP32 WROOM-32 | [`bench/esp32/README.md`](../bench/esp32/README.md) |
| Adafruit ESP32 Feather V2 | [`bench/esp32-feather/README.md`](../bench/esp32-feather/README.md) |

The ESP32-C3 pin map is in [ADR-012](adr/012-esp32-c3-pin-map.md).
The pogo set (I2C, 3V3, 5V) and the button pin of every board are in [ADR-015](adr/015-pogo-ports.md).
This page keeps only what the bench pages do not cover.
Each example's doc comment lists its own pins.

## Wiring — shared I2C pogo header (ESP32-C3 SuperMini)

The 4-pin header uses the Qwiic / STEMMA QT order GND, 3V3, SDA (GPIO 6), SCL (GPIO 7) at 100 kHz and 3.3 V logic.

| Device | Address | Alternate (strap) |
|:--|:--|:--|
| BME680 | 0x76 (SDO low) | 0x77 |
| SSD1306 / SH1106 OLED | 0x3C | 0x3D |
| MPU6050 (GY-521) | 0x68 (AD0 low or open) | 0x69 |
| SHT3x (SHT30 / SHT31 / SHT35) | 0x44 (ADDR low) | 0x45 (ADDR high) |
| DS3231 (ZS-042) | 0x68 (fixed; same as the MPU6050) | none |
| BH1750 (GY-302) | 0x23 (ADDR low or open) | 0x5C (ADDR high) |

- Breakout pull-ups add in parallel; two or three boards are fine at 100 kHz.
- The C3 rig adds 4.7 kΩ pull-ups, because the OLED module has none.
- The GY-521 header order is VCC, GND, SCL, SDA, so a pin-for-pin lead to the pogo crosses SDA and SCL.
- Calibrate a GY-521 chip up (header pins down); pins up calibrates −1 g and caps tilt at about ±26°.
- Isolated `AcknowledgeCheckFailed` reads while the power LED dims mean a loose VCC or GND jumper.
- The SHT3x ADDR pin must be tied to GND or 3V3, never left floating (datasheet section 3.4, Table 8); a bare sensor needs that tie made explicitly.
- The ZS-042 charges its backup cell through a diode and a 200 Ω resistor from VCC.
- That is only safe with a rechargeable LIR2032; for a non-rechargeable CR2032, remove the charging diode first.
- The DS3231 and the MPU6050 both answer at 0x68, so fit only one of them on the pogo at a time.

## Wiring — HX711 load cell on the I2C pogo pins (ESP32-C3, ESP32-C6)

The HX711 module uses the same 4-pin header, but its two lines are a clocked protocol, not I2C.
`hal_c3_hx711` / `idf_c3_hx711` read it on the pins below.
`hal_c6_hx711` / `idf_c6_hx711` do the same on the C6 DevKitC-1's I2C pogo pins, DT GPIO 21 (J3-7) and SCK GPIO 22 (J3-6), with GND on J3-1 and 3V3 on J1-1, wired directly until the C6 pogo is fitted.

| Signal | GPIO | Notes |
|:--|:--|:--|
| DT (DOUT) | 6 | Input; the module drives it low when a conversion is ready |
| SCK (PD_SCK) | 7 | Push-pull output, low at power-up; high for over 60 µs powers the chip down |
| GND | pogo GND | Common ground with the load-cell bridge |
| VCC | pogo 3V3 | Supply the module from 3V3 only |

- Never run the module from 5 V: its DOUT would swing to 5 V, above the 3.3 V logic level of the C3 and the C6.
- While the HX711 is plugged in, the pogo is not an I2C bus, so no I2C device shares these pins.
- The rig's 4.7 kΩ pull-ups on GPIO 6 and 7 are harmless here, because the module drives DT and the MCU drives PD_SCK push-pull.
- The bridge is excited from the 3V3 rail, so its output is about two thirds of a 5 V build for the same load; calibrate on the real rig.
- Wait 400 ms after power-up for the 10 Hz output rate, and discard the first sample; the examples do both.
- The examples read at 10 Hz and print once per second (every tenth sample).

## Wiring — passive piezo (C6)

`hal_c6_passive_buzzer_arpeggio` drives the piezo from GPIO 6; it is compile-verified only and may sound an octave high (see its Caveats).
The C3 piezo is on the bench rig, GPIO 10 through an NPN.

## Wiring — active-buzzer Morse keying (ESP32-C3 SuperMini)

`hal_c3_active_buzzer_morse` / `idf_c3_active_buzzer_morse` key a TMB12A03 active buzzer on GPIO 10 (HIGH = on), other terminal to GND.

- The TMB12A03 draws up to about 30 mA at 3 V; the examples set GPIO 10 to 40 mA drive.
- Drive a larger buzzer through an NPN with a flyback diode.
- Keep the `Relaxed` preset (100 ms dot) as the default; a 60 ms `Standard` dot is near the buzzer's acoustic response time.

## Wiring — infrared transmit and receive (ESP32-C3)

Both pins reuse existing ADR-012 roles, so there is no new ADR.

- `hal_c3_ir_tx` drives an IR LED from GPIO 10, the NPN output row: GPIO to a base resistor, NPN, IR LED plus a series resistor to 3V3.
- The buzzer and the IR LED cannot be connected to GPIO 10 at the same time.
- `hal_c3_ir_rx` reads a 3-pin demodulating receiver (GND, 3V3, OUT) on GPIO 4, the 3-pin pogo row.
- The receiver output is active low; the examples need no pull-up.
- The 38 kHz / 33 % carrier is source-derived and not yet confirmed: put a scope or a second board with a TSOP on the LED before relying on it.

## Wiring — infrared transmit (ESP32-C6)

- `hal_c6_ir_tx` drives the emitter from GPIO 3, the C6 5V pogo (ADR-015): J1 15 / 14 / 13 = GND / 5V / GPIO 3.
- An emitter module takes GND / VCC / SIG on those pins directly; a bare IR LED needs the C3's NPN stage, from GPIO 3.
- A module that generates its own 38 kHz expects an unmodulated envelope on SIG, so it hides the RMT carrier.

## Wiring — Arduino Nano button (examples/avr-nano-tamer)

A button from D2 to GND (internal pull-up, active-low); the on-board LED on D13 toggles on each click; serial at 57600 baud through the ravedude runner.
