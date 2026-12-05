//! Shared body of the `idf_<chip>_rotary_nvs` bench examples (not an example itself).
//!
//! Proves the IRAM-safe rotary ISR against flash-cache-off windows.
//! A person cannot reproduce that load, so two LEDC channels drive the encoder's own A and B pads with a 100 Hz quadrature signal (400 edges/s, one edge every 2.5 ms).
//! The rate is set by the control phase: a sector erase keeps the cache off for roughly 15 to 25 ms, and at 100 edges/s the ESP32-C3 lost nothing in default mode (2026-12-05), so the check could not tell the modes apart.
//! LEDC is hardware-clocked and keeps producing edges while the cache is off; software could not.
//! The pads are switched to input plus open-drain output, so a hand on the knob cannot fight the stimulus.
//! A writer thread hammers NVS (`nvs_set_u32` plus commit, once per FreeRTOS tick, 10 ms), which erases and programs flash.
//!
//! One boot runs two phases:
//!
//! 1. `mode=default`: the encoder with the plain ISR service (flag 0), the negative control.
//!    It must lose edges, otherwise the check cannot see flash windows.
//! 2. `mode=iram`: the encoder with `EncoderConfig::iram_isr`, which must lose none.
//!
//! This file is glue and printing only: the decoding is `tamer`'s, the placement is the tier's.
//! Each window (about 2 s) prints one buffered line of per-window deltas:
//!
//! ```text
//! WIN <n> mode=<default|iram> exp_edges=<e> edges=<d> det=<d> det_exp=<d> drift=<d> align=<0|1> resid_us=<us> skipped=<d> lost=<l> ok=<0|1> writes=<w> werr=<n> stall_max_ms=<ms>
//! ```
//!
//! Window boundaries are aligned to the stimulus phase: a boundary is the instant the edge counter was seen to advance, with the clock read inside `SAMPLE_SKEW_US` on either side.
//! Two boundaries are therefore a whole number of edge periods apart, and `exp_edges`, the edges generated in between, is that length divided by the edge period, rounded.
//! Rounding has half an edge period of margin on either side, so no elapsed-time quantisation is left: the expected count is exact, not within one.
//! `resid_us` is the distance of the window length from a whole number of periods; above `RESID_MAX_US` the stimulus is not at its nominal rate against the clock and the count cannot be trusted.
//! `align` is 0 when no clean edge was seen within `ALIGN_TIMEOUT_US` at either end of the window.
//! The next window starts at the same instant and counters, so the log line cannot shift edges between windows; only the stall measurement excludes the log time.
//! The NVS writer starts no write while a boundary is sampled (one or two edge periods every window), because a write phase-locked to the stimulus would otherwise hide every boundary edge.
//! An edge lost at a boundary moves the boundary to the next counted edge: the window is one period longer and one count short, so it fails like any other loss.
//! `ok` is 1 only when both checks hold:
//!
//! - Edges: `align` is 1, `resid_us` is within `RESID_MAX_US`, `edges` equals `exp_edges`, and `drift` is 0.
//!   `drift` is the edges counted since the phase started minus the edges generated since then, so a loss never recovers and fails every later window.
//! - Detents: the signed detent delta of the window has the direction latched from the first window of the phase (the stimulus direction is fixed, its sign is not hard-coded) and its magnitude is within one detent of `det_exp`, the expected edges divided by the encoder's `steps_per_detent`.
//!   A zero delta in a window with edges fails.
//!
//! `lost` stays on the line: the control phase expects `lost=[1-9]`.
//! `HB` lines carry cumulative counters and are never to be rejected on.
//! The loop sleeps one FreeRTOS tick (10 ms at the default 100 Hz), so a normal `stall_max_ms` is 10 to 20.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;

use esp_idf_hal::cpu::Core;
use esp_idf_hal::delay::FreeRtos;
use esp_idf_hal::gpio::AnyIOPin;
use esp_idf_hal::ledc::{
    config::TimerConfig, LedcDriver, LedcTimerDriver, Resolution, CHANNEL0, CHANNEL1, TIMER0,
};
use esp_idf_hal::task::thread::ThreadSpawnConfiguration;
use esp_idf_hal::units::FromValueType;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs};
use esp_idf_svc::sys;
use log::{error, info};
use rustyfarian_esp_idf_peripherals::rotary::{Encoder, EncoderConfig};

/// Stimulus frequency of each channel; a full quadrature cycle is four edges.
const STIM_HZ: u32 = 100;
/// Edges per second the stimulus produces.
const EDGES_PER_S: u64 = 4 * STIM_HZ as u64;
/// Window length.
const WINDOW_US: i64 = 2_000_000;
/// Windows of the control phase.
const CONTROL_WINDOWS: u32 = 8;
/// A heartbeat line every this many windows (cumulative counters).
const HB_EVERY: u32 = 5;
/// Period of one stimulus edge.
const EDGE_US: i64 = 1_000_000 / EDGES_PER_S as i64;
/// Widest accepted bracket around the instant the edge counter advanced.
const SAMPLE_SKEW_US: i64 = 100;
/// Longest wait for a cleanly bracketed edge; it outlasts a sector erase in flight.
const ALIGN_TIMEOUT_US: i64 = 200_000;
/// Widest accepted distance of a window length from a whole number of edge periods.
/// Rounding to the edge count is unambiguous up to half a period.
const RESID_MAX_US: i64 = EDGE_US / 5;

/// Pins, banner and writer placement of one board.
pub struct Rig {
    pub a: u8,
    pub b: u8,
    pub btn: u8,
    /// Core for the NVS writer; `None` on single-core chips.
    pub writer_core: Option<Core>,
}

/// Counters shared with the NVS writer thread.
struct Writer {
    writes: AtomicU32,
    errors: AtomicU32,
    /// Set while a window boundary is sampled; the writer starts no write then.
    pause: AtomicBool,
}

/// Clock and counters at one stimulus edge.
struct Sample {
    t: i64,
    edges: u32,
    skipped: u32,
    pos: i32,
    /// The edge counter advanced inside a `SAMPLE_SKEW_US` bracket around `t`.
    aligned: bool,
}

/// Samples clock and counters at the next counted stimulus edge.
///
/// Spins (at most one edge period in a healthy run) until the edge counter
/// advances between two reads that lie within `SAMPLE_SKEW_US`.
/// An advance seen across a wider gap (the task stalled, a flash window) does
/// not date the edge, so the next one is awaited.
/// After `ALIGN_TIMEOUT_US` the last reading is returned with `aligned` unset.
///
/// The writer is paused meanwhile: stimulus, tick and writer share one
/// crystal, so a write that lands on the edge once would land on it at every
/// retry. A write already in flight still finishes, which the retries absorb.
fn sample_at_edge(encoder: &Encoder<'_>, writer: &Writer) -> Sample {
    writer.pause.store(true, Ordering::Relaxed);
    let sample = sample_at_edge_inner(encoder);
    writer.pause.store(false, Ordering::Relaxed);
    sample
}

fn sample_at_edge_inner(encoder: &Encoder<'_>) -> Sample {
    let start = now_us();
    let mut prev_t = start;
    let mut prev_edges = encoder.edge_count();
    loop {
        let t0 = now_us();
        let edges = encoder.edge_count();
        let skipped = encoder.skipped_count();
        let pos = encoder.position();
        let t = now_us();
        // The previous counter read is not older than `prev_t`, this one not
        // younger than `t`: the edge was counted between the two.
        let aligned = edges != prev_edges && t - prev_t <= SAMPLE_SKEW_US;
        if aligned || t - start > ALIGN_TIMEOUT_US {
            return Sample {
                t,
                edges,
                skipped,
                pos,
                aligned,
            };
        }
        prev_t = t0;
        prev_edges = edges;
    }
}

fn now_us() -> i64 {
    // SAFETY: FFI read of the esp_timer subsystem, which ESP-IDF initialises
    // before `main` and keeps alive for the program's lifetime.
    unsafe { sys::esp_timer_get_time() }
}

/// Starts the NVS writer thread; it runs for the rest of the boot.
fn spawn_writer(core: Option<Core>) -> anyhow::Result<Arc<Writer>> {
    let part = EspDefaultNvsPartition::take()?;
    let nvs = EspNvs::new(part, "rotbench", true)?;
    let shared = Arc::new(Writer {
        writes: AtomicU32::new(0),
        errors: AtomicU32::new(0),
        pause: AtomicBool::new(false),
    });
    let w = Arc::clone(&shared);

    ThreadSpawnConfiguration {
        name: Some(c"nvs-writer"),
        stack_size: 8192,
        pin_to_core: core,
        ..Default::default()
    }
    .set()?;
    let spawned = thread::Builder::new().stack_size(8192).spawn(move || {
        let mut value: u32 = 1;
        loop {
            if w.pause.load(Ordering::Relaxed) {
                FreeRtos::delay_ms(1);
                continue;
            }
            // A changing value: NVS skips a write of an identical one.
            match nvs.set_u32("ctr", value) {
                Ok(()) => w.writes.fetch_add(1, Ordering::Relaxed),
                Err(_) => w.errors.fetch_add(1, Ordering::Relaxed),
            };
            value = value.wrapping_add(1);
            // A whole tick: a `thread::sleep` below one tick is a busy-wait on
            // ESP-IDF, and this thread would starve the main task and IDLE.
            FreeRtos::delay_ms(1);
        }
    });
    // Later spawns (std, logger) must not inherit the writer's placement.
    ThreadSpawnConfiguration::default().set()?;
    spawned?;
    Ok(shared)
}

/// Runs one phase: `windows` windows, or forever when `None`.
fn run_phase(
    rig: &Rig,
    mode: &'static str,
    iram: bool,
    windows: Option<u32>,
    writer: &Writer,
    win_no: &mut u32,
) -> anyhow::Result<()> {
    let mut config = EncoderConfig::default();
    config.iram_isr = iram;

    // SAFETY: the pads are used by this encoder and by the LEDC stimulus
    // below; nothing else in the firmware touches them.
    let encoder = Encoder::new_with_config(
        unsafe { AnyIOPin::steal(rig.a) },
        unsafe { AnyIOPin::steal(rig.b) },
        unsafe { AnyIOPin::steal(rig.btn) },
        config,
    )?;

    // SAFETY: these LEDC blocks have no other user, and the previous phase
    // dropped its drivers before this one starts.
    let (timer0, channel0, channel1) =
        unsafe { (TIMER0::steal(), CHANNEL0::steal(), CHANNEL1::steal()) };
    let timer = LedcTimerDriver::new(
        timer0,
        &TimerConfig::default()
            .frequency(STIM_HZ.Hz())
            .resolution(Resolution::Bits13),
    )?;
    // SAFETY: as above, the pads are shared only with this encoder.
    let mut ch_a = LedcDriver::new(channel0, &timer, unsafe { AnyIOPin::steal(rig.a) })?;
    let mut ch_b = LedcDriver::new(channel1, &timer, unsafe { AnyIOPin::steal(rig.b) })?;
    let max = ch_a.get_max_duty();
    // B lags A by a quarter period: 10, 11, 01, 00 as (A, B).
    ch_a.set_duty_with_hpoint(max / 2, 0)?;
    ch_b.set_duty_with_hpoint(max / 2, max / 4)?;
    for pin in [rig.a, rig.b] {
        // Not `gpio_set_direction`: an output mode there routes the pad back
        // to the plain GPIO output signal and detaches LEDC.
        // SAFETY: plain FFI calls on a valid pad; they leave the LEDC signal
        // routing and the pull-up in place and add the input path and open drain.
        sys::esp!(unsafe { sys::gpio_input_enable(pin as _) })?;
        sys::esp!(unsafe { sys::gpio_od_enable(pin as _) })?;
    }

    // Let the first stimulus periods pass, so the start transient is not counted.
    FreeRtos::delay_ms(400);

    // Every boundary is a counted stimulus edge; a window starts at the `t`
    // and counters of the previous window's end.
    let first = sample_at_edge(&encoder, writer);
    let phase_edges = first.edges;
    let mut win_start = first.t;
    let mut start_aligned = first.aligned;
    let mut last_loop = now_us();
    let mut stall_max_us: i64 = 0;
    let mut base_edges = first.edges;
    let mut base_skipped = first.skipped;
    let mut base_pos = first.pos;
    // Edges the stimulus generated since the phase started.
    let mut gen_total: u64 = 0;
    let mut base_writes = writer.writes.load(Ordering::Relaxed);
    let mut base_werr = writer.errors.load(Ordering::Relaxed);
    let mut done = 0u32;
    let first_win = *win_no;
    // Detent direction of this phase, latched from its first window.
    let mut det_sign: Option<i32> = None;

    loop {
        // One tick at least: busy-wait style sleeps starve IDLE and trip the watchdog.
        FreeRtos::delay_ms(1);
        let now = now_us();
        stall_max_us = stall_max_us.max(now - last_loop);
        last_loop = now;
        if now - win_start < WINDOW_US {
            continue;
        }

        // This edge is the boundary of this window and the start of the next.
        let Sample {
            t,
            edges,
            skipped,
            pos,
            aligned,
        } = sample_at_edge(&encoder, writer);
        let writes = writer.writes.load(Ordering::Relaxed);
        let werr = writer.errors.load(Ordering::Relaxed);

        let d_edges = edges.wrapping_sub(base_edges);
        // Both ends are stimulus edges, so the length is a whole number of
        // edge periods and the rounding is exact, not within one edge.
        let len = t - win_start;
        let exp = ((len + EDGE_US / 2) / EDGE_US) as u32;
        let resid = (len - i64::from(exp) * EDGE_US).abs();
        let align = start_aligned && aligned;
        let lost = exp.saturating_sub(d_edges);
        // Cumulative since the phase started, so a loss never recovers.
        gen_total += u64::from(exp);
        let drift = i64::from(edges.wrapping_sub(phase_edges)) - gen_total as i64;
        let edges_ok = align && resid <= RESID_MAX_US && d_edges == exp && drift == 0;

        let det = pos.wrapping_sub(base_pos);
        if det_sign.is_none() {
            det_sign = Some(det.signum()).filter(|s| *s != 0);
        }
        // Expected detents, signed like the stimulus direction (0 until latched).
        let det_exp = det_sign.unwrap_or(0) * (exp / u32::from(config.steps_per_detent)) as i32;
        let det_ok = det_sign.is_some_and(|s| det.signum() == s) && det.abs_diff(det_exp) <= 1;
        let ok = u32::from(edges_ok && det_ok);
        *win_no += 1;
        info!(
            "WIN {} mode={mode} exp_edges={exp} edges={d_edges} det={det} det_exp={det_exp} drift={drift} align={} resid_us={resid} skipped={} lost={lost} ok={ok} writes={} werr={} stall_max_ms={}",
            *win_no,
            u32::from(align),
            skipped.wrapping_sub(base_skipped),
            writes.wrapping_sub(base_writes),
            werr.wrapping_sub(base_werr),
            stall_max_us / 1000
        );
        if (*win_no - first_win + 1).is_multiple_of(HB_EVERY) {
            info!(
                "HB mode={mode} windows={} edges={edges} skipped={skipped} writes={writes} werr={werr}",
                *win_no
            );
        }

        base_edges = edges;
        base_skipped = skipped;
        base_pos = pos;
        base_writes = writes;
        base_werr = werr;
        stall_max_us = 0;
        done += 1;
        if windows.is_some_and(|n| done >= n) {
            return Ok(());
        }
        // The next window starts at this window's edge and counters, so the time
        // the log line took stays inside the window, edges and expectation alike.
        // Only the stall measurement excludes it.
        win_start = t;
        start_aligned = aligned;
        last_loop = now_us();
    }
}

/// Runs the control phase, then the IRAM phase; does not return on success.
pub fn run(rig: &Rig, banner: &str) -> anyhow::Result<()> {
    info!("{banner}");
    let writer = spawn_writer(rig.writer_core)?;
    let mut win_no = 0u32;

    info!("PHASE mode=default");
    if let Err(e) = run_phase(
        rig,
        "default",
        false,
        Some(CONTROL_WINDOWS),
        &writer,
        &mut win_no,
    ) {
        error!("ERR control phase failed: {e:#}");
        return Err(e);
    }

    // The control phase installed the ISR service with flags 0; an IRAM-mode
    // encoder refuses such a service, so remove it first.
    // SAFETY: plain FFI call; the control encoder (its only handlers) is
    // dropped, and nothing else uses the GPIO ISR service.
    unsafe { sys::gpio_uninstall_isr_service() };

    info!("PHASE mode=iram");
    if let Err(e) = run_phase(rig, "iram", true, None, &writer, &mut win_no) {
        error!("ERR iram phase failed: {e:#}");
        return Err(e);
    }
    Ok(())
}
