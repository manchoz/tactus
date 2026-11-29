---
name: rt-midi-engine
description: >-
  Real-time audio/MIDI engine invariants for tactusd and tactus-sync-core:
  ALSA RawMIDI exclusive-open lifecycle, ALSA PCM/CTL UAPI & CV audio sync (rt-audio),
  multi-output fan-out, clock domain bridging, CPU core pinning order, rtrb FdReturn safety,
  and Tokio AsyncFd registration.
  Use when editing crates/tactusd/src/{rt,midi,audio,control,clock}.rs or crates/tactus-sync-core/.
---

# Real-Time MIDI & Link Engine Rules

## 1. ALSA RawMIDI I/O (`/dev/snd/midiC*D*`)
- Target ALSA RawMIDI directly on stock Debian kernels (which may lack `CONFIG_SND_SEQUENCER` / `/dev/snd/seq`; keep `/dev/snd/seq` optional for Yocto `meta-tactus`).
- RawMIDI subdevice opens are exclusive (`EBUSY`): before reopening/switching ports, the async control plane MUST detach and close prior FDs in strict order:
  1. Send `AttachMidi(EMPTY)` to RT.
  2. Await `FdReturn::Replaced`.
  3. Call `close_fd_set`.
  4. Call `open_ports()`.
- Publish `selected_midi_input` / `selected_midi_outputs` strictly from actually opened FDs.
- Multi-output fan-out (`MAX_MIDI_OUTPUTS = 8`) MUST stay strictly `Copy` / zero-alloc in RT with per-output fault isolation.
- `MidiToLink` RT Clock Thru MUST skip `out_fd == in_fd` to prevent clock feedback loops.

## 2. Clock Domains
- `abl_link` on Linux uses `CLOCK_MONOTONIC_RAW`; `clock_nanosleep(TIMER_ABSTIME)` uses `CLOCK_MONOTONIC`. Bridge both domains explicitly in `crates/tactusd/src/clock.rs`.

## 3. Thread Pinning, RT Hardening & Ring Buffers
- Call `rt_os::recommended_async_workers(rt_os::online_cpu_count())` (`1..=3` workers: `3` on 4-core UNO Q / Pi 3B, `1` on single-core Pi Zero W) and `pin_non_rt_threads()` to pin `main`, `tokio`, and `abl_link` Asio off `RT_PREFERRED_CORE` **before** spawning `rt-sync` or `tokio`. On 1-core CPUs, `pin_non_rt_threads()` no-ops and `harden_current_thread()` clamps RT affinity to Core `0`.
- Harden `rt-sync` onto Core `3` (`SCHED_FIFO` 75, `mlockall`) **only after** `AblLinkDriver::new()`.
- **ZERO** heap allocations, mutexes, blocking I/O, or `tokio` calls inside the RT loop.
- Communicate RT ↔ Async strictly via `rtrb` SPSC ring buffers (`Copy` items) or atomics.
- Never drop `FdReturn`: keep a `256`-slot ring + stack `pending_fd_return` retry slot, and drain `fd_ret_rx` before `Shutdown` without spin-waiting.
- On Linux `tokio 1.54+`, register raw descriptors inside Tokio via `unsafe { AsyncFd::register_with_interest(...) }` (never deprecated `with_interest`) and call `guard.clear_ready()` after draining `eventfd` to `WouldBlock`.

## 4. ALSA PCM/CTL UAPI & CV Audio Sync (`rt-audio`)
- **Pure-Rust UAPI & cross-arch struct layouts:** Open `/dev/snd/pcmC*D0p` and `/dev/snd/controlC*` directly via `libc` ioctls (zero `libasound`), sharing `pub(crate)` `io_none`/`ior`/`iow`/`iowr` from `rawmidi_uapi.rs`. Whenever changing ALSA UAPI structs/ioctls, verify both `aarch64-linux-gnu` (64-bit) and `arm-linux-gnueabihf` (32-bit) sizes/offsets against Zig's `<sound/asound.h>` (`zig cc -target ... -S`; avoid `-o -` leaving a stray `./-` file) — e.g., `SndPcmHwParams` is `608` B (64-bit) vs `604` B (32-bit); `SndCtlElemValue` is `1224` B vs `712` B with `_pad: u32` placing `value` at offset `72` on both.
- **Card matching & period pinning:** Match playback devices by ALSA card name (`card_match`, default `ArduinoImolaHPH`) via `/dev/snd/controlC*` — never hardcode `card 0` (USB-MIDI adapters such as `WIDI Bud Pro` often enumerate as `card 0`). Pin `SNDRV_PCM_HW_PARAM_PERIODS` to `(2, 2)` first (fallback `(2, 4)`): passing `[2, 4]` lets `ArduinoImolaHPH` pick `4` periods (`1920` frames = `40 ms`) instead of `2` (`960` frames = `20 ms`).
- **Continuous idle streaming & `EPIPE` recovery:** Keep PCM open continuously while enabled (streaming `0` unipolar or `-32767` bipolar when idle) so the codec PA never powers down and clicks into Eurorack inputs. On `EPIPE` underrun, call `pcm.prepare()` and re-prime `1` idle period before resuming normal writes.
- **Priority, affinity & lookahead:** Run `rt-audio` at `SCHED_FIFO 70` (strictly `< rt-sync` `75`), inheriting non-Core-`3` affinity. Place pulses via `SNDRV_PCM_IOCTL_DELAY` and `lead_ns = 2 * period_ns + 2 ms` (`22 ms` at `10 ms` period) so pulses land sample-accurately (`±21 µs`) instead of quantizing to period edges.
- **Eurorack Reset-before-Clock invariant:** On `Start`, fire a `2 ms` Right Reset pulse `3 ms` ahead of Left `Clock #0` (`1 ms` low gap) so modular sequencers finish resetting before beat 1. Track `min_clock_ns` on clamped pulses so negative `offset_ms` never collapses Reset onto `Clock #0`.
- **RT event routing & transport gating:** Gate incoming MIDI-to-audio forwarding on `direction == MidiToLink` (never leak MIDI input into `rt-audio` during `LinkToMidi`). Drive `AudioSyncEvent.playing` from `engine.is_midi_transport_playing()` (never raw `snap.is_playing`, which is `true` during `LinkToMidi` `ArmedForStart` pre-roll and Link-only playback), latch `seen_first_event` in `AudioSyncSynth`, and emit `AudioSyncEventKind::Stop` on every `was_cv_playing -> !now_cv_playing` transition (direction switch, `Start/Stop Sync` off, `500 ms` MIDI timeout, shutdown) even when `clock_thru == false`.
