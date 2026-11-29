//! Zero-allocation sample-accurate Eurorack CV Clock & Reset pulse synthesizer.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Discrete timing/transport event forwarded from `rt-sync` to `rt-audio` over `rtrb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSyncEventKind {
    /// 24 PPQN clock tick.
    Clock,
    /// Transport start / downbeat reset.
    Start,
    /// Transport continue (resume without reset pulse).
    Continue,
    /// Transport stop.
    Stop,
}

/// Strictly `Copy`, zero-alloc event pushed by `rt-sync` into the `rt-audio` SPSC ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSyncEvent {
    pub kind: AudioSyncEventKind,
    /// Target timestamp in `CLOCK_MONOTONIC` nanoseconds (Linux) or engine monotonic ns.
    pub monotonic_ns: i64,
    /// Whether Link/MIDI transport is currently playing.
    pub playing: bool,
    /// Whether transport start/stop sync is enabled.
    pub start_stop_sync: bool,
    /// Active tempo in centi-BPM (`120.00 BPM` = `12000`).
    pub bpm_centi: u32,
}

/// Snapshot of user-configurable audio CV parameters read lock-free by `rt-audio`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioRuntimeConfig {
    pub sample_rate: u32,
    pub ppqn: u8,
    pub pulse_width_ms: u8,
    pub bipolar: bool,
    pub reset_on_stop: bool,
    pub offset_ms: f32,
}

impl Default for AudioRuntimeConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            ppqn: 4,
            pulse_width_ms: 10,
            bipolar: false,
            reset_on_stop: false,
            offset_ms: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
struct PendingPulse {
    active: bool,
    channel: Channel,
    start_ns: i64,
    duration_frames: u32,
    enforce_pre_clock_gap: bool,
}

impl PendingPulse {
    const EMPTY: Self = Self {
        active: false,
        channel: Channel::Left,
        start_ns: 0,
        duration_frames: 0,
        enforce_pre_clock_gap: false,
    };
}

#[derive(Debug, Clone, Copy)]
struct FrameTrigger {
    frame_idx: usize,
    channel: Channel,
    duration_frames: u32,
}

const MAX_PENDING_PULSES: usize = 64;
const MAX_TRIGGERS_PER_PERIOD: usize = 32;
const RESET_PULSE_MS: u8 = 2;
const RESET_PRE_CLOCK_NS: i64 = 3_000_000;

/// Zero-allocation stereo pulse synthesizer (`Left = Clock`, `Right = Reset`).
#[derive(Debug, Clone)]
pub struct AudioSyncSynth {
    pending: [PendingPulse; MAX_PENDING_PULSES],
    active_left_frames: u32,
    active_right_frames: u32,
    playing: bool,
    seen_first_event: bool,
    min_clock_ns: i64,
    tick_counter: u32,
}

impl Default for AudioSyncSynth {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSyncSynth {
    /// Construct a fresh synthesizer in the stopped state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: [PendingPulse::EMPTY; MAX_PENDING_PULSES],
            active_left_frames: 0,
            active_right_frames: 0,
            playing: false,
            seen_first_event: false,
            min_clock_ns: i64::MIN,
            tick_counter: 0,
        }
    }

    /// Clear all pending pulses and reset transport/division counters.
    pub fn reset(&mut self) {
        self.pending = [PendingPulse::EMPTY; MAX_PENDING_PULSES];
        self.active_left_frames = 0;
        self.active_right_frames = 0;
        self.playing = false;
        self.seen_first_event = false;
        self.min_clock_ns = i64::MIN;
        self.tick_counter = 0;
    }

    /// Ingest a timing/transport event from `rt-sync`.
    ///
    /// `lead_ns` is a small fixed scheduling lookahead (e.g. `1_000_000` ns) or `0` in unit tests.
    pub fn push_event(&mut self, ev: AudioSyncEvent, cfg: AudioRuntimeConfig, lead_ns: i64) {
        let offset_ns = if cfg.offset_ms.is_finite() {
            (f64::from(cfg.offset_ms.clamp(-50.0, 50.0)) * 1_000_000.0).round() as i64
        } else {
            0
        };
        let render_ns = ev
            .monotonic_ns
            .saturating_add(lead_ns)
            .saturating_add(offset_ns);

        match ev.kind {
            AudioSyncEventKind::Start => {
                self.seen_first_event = true;
                self.playing = true;
                self.tick_counter = 0;
                let reset_ns = if lead_ns >= RESET_PRE_CLOCK_NS {
                    render_ns.saturating_sub(RESET_PRE_CLOCK_NS)
                } else {
                    render_ns
                };
                let frames = fixed_pulse_frames(cfg.sample_rate, RESET_PULSE_MS);
                self.enqueue(Channel::Right, reset_ns, frames, true);
            }
            AudioSyncEventKind::Continue => {
                self.seen_first_event = true;
                self.playing = true;
            }
            AudioSyncEventKind::Stop => {
                self.seen_first_event = true;
                self.playing = false;
                self.tick_counter = 0;
                if cfg.reset_on_stop {
                    let frames = fixed_pulse_frames(cfg.sample_rate, RESET_PULSE_MS);
                    self.enqueue(Channel::Right, render_ns, frames, false);
                }
            }
            AudioSyncEventKind::Clock => {
                // Only latch mid-session playing state on the very first event after enable/reset.
                if !self.seen_first_event {
                    self.seen_first_event = true;
                    if ev.playing {
                        self.playing = true;
                    }
                }
                if !ev.start_stop_sync || self.playing {
                    let divisor = ppqn_divisor(cfg.ppqn);
                    if self.tick_counter.is_multiple_of(divisor) {
                        let frames = clock_pulse_frames(cfg, ev.bpm_centi);
                        self.enqueue(Channel::Left, render_ns, frames, false);
                    }
                    self.tick_counter = self.tick_counter.wrapping_add(1);
                }
            }
        }
    }

    /// Render `out_interleaved.len() / 2` stereo `S16_LE` frames starting at `buf_start_ns`.
    pub fn render_period(
        &mut self,
        buf_start_ns: i64,
        cfg: AudioRuntimeConfig,
        out_interleaved: &mut [i16],
    ) {
        let frames = out_interleaved.len() / 2;
        if frames == 0 {
            return;
        }
        let sample_rate = i64::from(cfg.sample_rate.max(1));
        let buf_dur_ns = ((frames as i64) * 1_000_000_000) / sample_rate;
        let buf_end_ns = buf_start_ns.saturating_add(buf_dur_ns);

        let mut triggers = [FrameTrigger {
            frame_idx: 0,
            channel: Channel::Left,
            duration_frames: 0,
        }; MAX_TRIGGERS_PER_PERIOD];
        let mut trig_count = 0usize;

        for slot in &mut self.pending {
            if !slot.active || slot.channel != Channel::Right || slot.start_ns >= buf_end_ns {
                continue;
            }
            let actual_start_ns = slot.start_ns.max(buf_start_ns);
            if slot.enforce_pre_clock_gap {
                self.min_clock_ns = self
                    .min_clock_ns
                    .max(actual_start_ns.saturating_add(RESET_PRE_CLOCK_NS));
            }
            let frame_idx = if actual_start_ns <= buf_start_ns {
                0
            } else {
                let rel_ns = actual_start_ns - buf_start_ns;
                let idx = ((rel_ns * sample_rate) / 1_000_000_000) as usize;
                idx.min(frames - 1)
            };
            if trig_count < MAX_TRIGGERS_PER_PERIOD {
                triggers[trig_count] = FrameTrigger {
                    frame_idx,
                    channel: slot.channel,
                    duration_frames: slot.duration_frames,
                };
                trig_count += 1;
            }
            slot.active = false;
        }

        for slot in &mut self.pending {
            if !slot.active || slot.channel != Channel::Left {
                continue;
            }
            let effective_ns = slot.start_ns.max(self.min_clock_ns);
            if effective_ns >= buf_end_ns {
                slot.start_ns = effective_ns;
                continue;
            }
            let frame_idx = if effective_ns <= buf_start_ns {
                0
            } else {
                let rel_ns = effective_ns - buf_start_ns;
                let idx = ((rel_ns * sample_rate) / 1_000_000_000) as usize;
                idx.min(frames - 1)
            };
            if trig_count < MAX_TRIGGERS_PER_PERIOD {
                triggers[trig_count] = FrameTrigger {
                    frame_idx,
                    channel: slot.channel,
                    duration_frames: slot.duration_frames,
                };
                trig_count += 1;
            }
            slot.active = false;
        }

        let idle: i16 = if cfg.bipolar { -32_767 } else { 0 };
        let high: i16 = 32_767;

        for frame in 0..frames {
            for trig in &triggers[..trig_count] {
                if trig.frame_idx == frame {
                    match trig.channel {
                        Channel::Left => {
                            self.active_left_frames =
                                self.active_left_frames.max(trig.duration_frames);
                        }
                        Channel::Right => {
                            self.active_right_frames =
                                self.active_right_frames.max(trig.duration_frames);
                        }
                    }
                }
            }

            let l = if self.active_left_frames > 0 {
                self.active_left_frames -= 1;
                high
            } else {
                idle
            };
            let r = if self.active_right_frames > 0 {
                self.active_right_frames -= 1;
                high
            } else {
                idle
            };

            let base = frame * 2;
            out_interleaved[base] = l;
            out_interleaved[base + 1] = r;
        }
    }

    fn enqueue(
        &mut self,
        channel: Channel,
        start_ns: i64,
        duration_frames: u32,
        enforce_pre_clock_gap: bool,
    ) {
        if duration_frames == 0 {
            return;
        }
        for slot in &mut self.pending {
            if !slot.active {
                *slot = PendingPulse {
                    active: true,
                    channel,
                    start_ns,
                    duration_frames,
                    enforce_pre_clock_gap,
                };
                return;
            }
        }
        // Ring full: overwrite oldest slot rather than allocating or blocking.
        let mut oldest_idx = 0usize;
        for (idx, slot) in self.pending.iter().enumerate() {
            if slot.start_ns < self.pending[oldest_idx].start_ns {
                oldest_idx = idx;
            }
        }
        self.pending[oldest_idx] = PendingPulse {
            active: true,
            channel,
            start_ns,
            duration_frames,
            enforce_pre_clock_gap,
        };
    }
}

const fn ppqn_divisor(ppqn: u8) -> u32 {
    match ppqn {
        1 => 24,
        2 => 12,
        4 => 6,
        24 => 1,
        _ => 6,
    }
}

const fn fixed_pulse_frames(sample_rate: u32, pulse_width_ms: u8) -> u32 {
    let sr = if sample_rate == 0 {
        48_000
    } else {
        sample_rate
    };
    let ms = if pulse_width_ms == 0 {
        1
    } else if pulse_width_ms > 20 {
        20
    } else {
        pulse_width_ms
    };
    (sr * (ms as u32)) / 1000
}

fn clock_pulse_frames(cfg: AudioRuntimeConfig, bpm_centi: u32) -> u32 {
    let desired = fixed_pulse_frames(cfg.sample_rate, cfg.pulse_width_ms);
    let bpm = (f64::from(bpm_centi.max(2_000)) / 100.0).clamp(20.0, 999.0);
    let ppqn = match cfg.ppqn {
        1 | 2 | 4 | 24 => f64::from(cfg.ppqn),
        _ => 4.0,
    };
    let period_frames = (60.0 / (bpm * ppqn)) * f64::from(cfg.sample_rate.max(1));
    let max_frames = (period_frames * 0.45).floor().max(2.0) as u32;
    desired.min(max_frames).max(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ev(kind: AudioSyncEventKind, monotonic_ns: i64, playing: bool) -> AudioSyncEvent {
        AudioSyncEvent {
            kind,
            monotonic_ns,
            playing,
            start_stop_sync: true,
            bpm_centi: 12_000,
        }
    }

    #[test]
    fn ppqn_divisors_emit_expected_clock_pulses() {
        for (ppqn, expected_pulses) in [(1u8, 1usize), (2, 2), (4, 4), (24, 24)] {
            let mut synth = AudioSyncSynth::new();
            let cfg = AudioRuntimeConfig {
                ppqn,
                pulse_width_ms: 2,
                ..AudioRuntimeConfig::default()
            };
            synth.push_event(mk_ev(AudioSyncEventKind::Start, 0, true), cfg, 0);

            let mut left_edges = 0usize;
            let mut right_edges = 0usize;
            let mut prev_l = 0i16;
            let mut prev_r = 0i16;
            let mut buf = [0i16; 120 * 2];

            // 24 ticks spaced 20 ms apart (= 480 ms)
            for tick in 0..24 {
                let tick_ns = tick * 20_000_000;
                synth.push_event(mk_ev(AudioSyncEventKind::Clock, tick_ns, true), cfg, 0);
                // Render 20 ms (8 x 2.5 ms buffers)
                for sub in 0..8 {
                    let start_ns = tick_ns + sub * 2_500_000;
                    synth.render_period(start_ns, cfg, &mut buf);
                    for frame in buf.as_chunks::<2>().0 {
                        if prev_l <= 0 && frame[0] > 0 {
                            left_edges += 1;
                        }
                        if prev_r <= 0 && frame[1] > 0 {
                            right_edges += 1;
                        }
                        prev_l = frame[0];
                        prev_r = frame[1];
                    }
                }
            }

            assert_eq!(left_edges, expected_pulses, "ppqn={ppqn}");
            assert_eq!(right_edges, 1, "start should emit 1 reset pulse");
        }
    }

    #[test]
    fn sample_exact_placement_and_polarity() {
        let mut synth = AudioSyncSynth::new();
        let cfg = AudioRuntimeConfig {
            ppqn: 4,
            pulse_width_ms: 1, // 48 frames @ 48 kHz
            bipolar: true,
            ..AudioRuntimeConfig::default()
        };
        // Trigger at 1.25 ms (= frame 60) inside a 10 ms (480-frame) buffer.
        // Right Reset fires at frame 60 (2 ms = 96 frames); Left Clock #0 is held until +3 ms (frame 204, 1 ms = 48 frames).
        synth.push_event(mk_ev(AudioSyncEventKind::Start, 1_250_000, true), cfg, 0);
        synth.push_event(mk_ev(AudioSyncEventKind::Clock, 1_250_000, true), cfg, 0);

        let mut buf = [0i16; 480 * 2];
        synth.render_period(0, cfg, &mut buf);

        assert_eq!(buf[0], -32_767);
        assert_eq!(buf[59 * 2 + 1], -32_767);
        assert_eq!(buf[60 * 2 + 1], 32_767);
        assert_eq!(buf[155 * 2 + 1], 32_767);
        assert_eq!(buf[156 * 2 + 1], -32_767);
        assert_eq!(buf[203 * 2], -32_767);
        assert_eq!(buf[204 * 2], 32_767);
        assert_eq!(buf[251 * 2], 32_767);
        assert_eq!(buf[252 * 2], -32_767);
    }

    #[test]
    fn pulse_width_clamps_under_high_bpm_and_reset_on_stop_works() {
        let mut synth = AudioSyncSynth::new();
        let cfg = AudioRuntimeConfig {
            ppqn: 24,
            pulse_width_ms: 20, // way wider than 240 BPM 24 PPQN period (10.4 ms)
            reset_on_stop: true,
            ..AudioRuntimeConfig::default()
        };
        let frames = clock_pulse_frames(cfg, 24_000); // 240.00 BPM
                                                      // Period at 240 BPM / 24 PPQN is 500 frames; 45% = 225 frames
        assert_eq!(frames, 225);

        synth.push_event(mk_ev(AudioSyncEventKind::Stop, 0, false), cfg, 0);
        let mut buf = [0i16; 120 * 2];
        synth.render_period(0, cfg, &mut buf);
        assert_eq!(buf[0], 0);
        assert_eq!(buf[1], 32_767);
    }

    #[test]
    fn start_reset_finishes_before_clock_zero_with_lookahead() {
        let mut synth = AudioSyncSynth::new();
        let cfg = AudioRuntimeConfig {
            ppqn: 4,
            pulse_width_ms: 10,
            ..AudioRuntimeConfig::default()
        };
        let lead_ns = 22_000_000;
        synth.push_event(mk_ev(AudioSyncEventKind::Start, 0, true), cfg, lead_ns);
        synth.push_event(mk_ev(AudioSyncEventKind::Clock, 0, true), cfg, lead_ns);

        // Render 25 ms (1200 frames @ 48 kHz)
        let mut buf = [0i16; 1200 * 2];
        synth.render_period(0, cfg, &mut buf);

        // 19 ms = 912 frames, 21 ms = 1008 frames (96-frame 2 ms reset), 22 ms = 1056 frames (clock #0)
        assert_eq!(buf[911 * 2 + 1], 0);
        assert_eq!(buf[912 * 2 + 1], 32_767);
        assert_eq!(buf[1007 * 2 + 1], 32_767);
        assert_eq!(buf[1008 * 2 + 1], 0); // 1 ms low gap before Clock #0
        assert_eq!(buf[1055 * 2], 0);
        assert_eq!(buf[1056 * 2], 32_767);
        assert_eq!(buf[1056 * 2 + 1], 0);
    }

    #[test]
    fn negative_offset_clamping_still_preserves_reset_gap_before_clock_zero() {
        let mut synth = AudioSyncSynth::new();
        let cfg = AudioRuntimeConfig {
            ppqn: 4,
            pulse_width_ms: 10,
            offset_ms: -25.0,
            ..AudioRuntimeConfig::default()
        };
        let lead_ns = 22_000_000;
        synth.push_event(mk_ev(AudioSyncEventKind::Start, 0, true), cfg, lead_ns);
        synth.push_event(mk_ev(AudioSyncEventKind::Clock, 0, true), cfg, lead_ns);

        // Both Reset (-6 ms) and Clock #0 (-3 ms) are earlier than buf_start_ns = 10 ms.
        // Right Reset must clamp to frame 0 (0..96) and Left Clock #0 must be pushed to +3 ms (frame 144).
        let mut buf = [0i16; 480 * 2]; // 10 ms @ 48 kHz
        synth.render_period(10_000_000, cfg, &mut buf);

        assert_eq!(buf[0], 0);
        assert_eq!(buf[1], 32_767);
        assert_eq!(buf[95 * 2 + 1], 32_767);
        assert_eq!(buf[96 * 2 + 1], 0);
        assert_eq!(buf[143 * 2], 0);
        assert_eq!(buf[144 * 2], 32_767);
        assert_eq!(buf[144 * 2 + 1], 0);
    }

    #[test]
    fn preroll_clock_does_not_false_start_after_stop() {
        let mut synth = AudioSyncSynth::new();
        let cfg = AudioRuntimeConfig::default();

        // First event is Stop (or Start then Stop); subsequent Clock with playing=false stays silent.
        synth.push_event(mk_ev(AudioSyncEventKind::Stop, 0, false), cfg, 0);
        synth.push_event(mk_ev(AudioSyncEventKind::Clock, 10_000_000, false), cfg, 0);

        let mut buf = [0i16; 480 * 2];
        synth.render_period(0, cfg, &mut buf);
        assert!(buf.iter().all(|&s| s == 0));

        // Even if a subsequent Clock falsely had playing=true without Start, seen_first_event keeps it stopped.
        synth.push_event(mk_ev(AudioSyncEventKind::Clock, 20_000_000, true), cfg, 0);
        synth.render_period(15_000_000, cfg, &mut buf);
        assert!(buf.iter().all(|&s| s == 0));
    }
}
