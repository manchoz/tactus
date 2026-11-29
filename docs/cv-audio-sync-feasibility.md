# Eurorack CV Clock & Reset over UNO Media Carrier Audio — Phase 1 Feasibility Report

> **Status:** Complete (empirically verified on live Arduino UNO Q + UNO Media Carrier `ASX00083`, kernel `7.2.11-arduino1-tactus+`)
> **Verdict:** **Feasible** as an optional low-voltage (**~+1.8 V peak / ~3.6 Vpp**) stereo **Audio Sync / CV Clock + Reset** output from jack **A2 (Headphones Out)** using a standard 3.5 mm TRS-to-dual-TS splitter.

---

## 1. Goal & Constraints

- **Target signals:** Configurable Eurorack **Clock** pulses (`1`, `2`, `4`, `24` PPQN; default `4` PPQN / 16th notes) + **Reset/Start** trigger pulse (with optional Reset on Stop). Short pulses were chosen over a sustained DC Run gate so operation does not depend on holding indefinite DC.
- **Hardware constraint:** Strictly **cable-only** from the UNO Media Carrier's 3.5 mm audio jacks — no external op-amp/transistor boosters and no JMISC GPIO wiring.
- **Bench targets:** Live Arduino UNO Q (`ABX00162`) + UNO Media Carrier (`ASX00083`) running `tactusd` (`7.2.11-arduino1-tactus+`), measured with **ZeroScope** (2.5 V/div) and patched into **Instruo Tàgh** and **Moog Labyrinth**.

---

## 2. Schematic Analysis

Sources inspected:
- UNO Q host schematics: `docs/refs/ABX00162/ABX00162-schematics.pdf` (pp. 25, 44)
- UNO Media Carrier schematics: `docs/refs/ASX00083/ASX00083-schematics.pdf` (pp. 10–12)

### Codec Output Stage (`PM4125-CDC`)
- The Qualcomm `PM4125-3` audio codec (`ABX00162` p. 25) powers its headphone/earpiece output stage from bipolar rails:
  - `PA_VPOS` = `VREG_S4A_2P04V` (**+2.04 V**)
  - `PA_VNEG` = `CDC_PA_VNEG` (**-2.04 V**, inverting charge pump)
- This sets a hard physical output ceiling of **±2.04 V** (~4.0 Vpp theoretical max, ~±1.8 V / ~3.6 Vpp measured).

### Jack Comparison

| Jack | Connector / Signals | Coupling | Wiring & Suitability |
| :--- | :--- | :--- | :--- |
| **A2 — Headphones / Mic Out** (`J6`, `SJ-43615TS-SMT-TR`) | CTIA TRRS: `HPH_L` (Tip), `HPH_R` (Ring 1), `GND` + `HPH_REF` (Ring 2), `MIC2_INP` (Sleeve) | **Physically DC-coupled** (0 Ω `R2634`/`R2635`, 680 pF shunt RF caps, 3.3 V ESD varistors `D5`/`D6`) | **Recommended.** Ground-referenced stereo. A standard 3.5 mm TRS-to-dual-TS splitter yields **2 independent channels** (`L = Clock`, `R = Reset/Start`) and safely grounds unused `MIC2_INP` when mic bias is off. |
| **A3 — Ear Out** (`J5`, `SJ-43615TS-SMT-TR`) | Differential: `EAR_P` (Tip), `EAR_M` (Ring 2), **no GND pin** | Physically DC-coupled (0 Ω `R2670`/`R2671`) | **Avoid with TS cables.** A mono TS plug connects Eurorack GND directly to actively driven `EAR_M` with 0 Ω series resistance. |
| **A1 — Line Out** (`J7`, `SJ-43615TS-SMT-TR`) | Differential mono: `LINEOUT_P` (Tip), `LINEOUT_M` (Ring 1), `GND` (Ring 2) | **AC-coupled** (`C513`/`C514` = `100 nF` → ~10 ms RC decay into 100 kΩ) | Inferior: mono only and AC-coupled. |

> **Hardware safety warning:** `HPH_L` and `HPH_R` have **0 Ω series resistance** and **3.3 V ESD varistors** (`CG0402MLC-3.3LG`). Patch **A2** strictly into Eurorack **inputs** (~100 kΩ); **never** patch a Eurorack output into A2.

---

## 3. Live Hardware, ALSA & ZeroScope Measurements

### ADSP & ALSA Bring-up (Zero Reboot)
- On trimmed `tac•tus` UNO Q images, `remoteproc_audio_fixup.service` is disabled and `qcom/qcm2290/adsp.mbn` is not available during initramfs, leaving `remoteproc1` (`adsp`) `offline` at boot.
- Booting `remoteproc1` live brought up `ArduinoImolaHPH` (`Arduino-Imola-HPH-LOUT`) immediately without rebooting or disturbing `tactusd.service` or `tactus-ap.service`:
  ```bash
  sudo sh -c 'echo -n qcom/qcm2290/adsp.mbn > /sys/class/remoteproc/remoteproc1/firmware && echo start > /sys/class/remoteproc/remoteproc1/state'
  ```
- Because USB-MIDI devices (e.g., `WIDI Bud Pro`) can occupy ALSA `card 0`, `ArduinoImolaHPH` registered as **`card 1`**. Always address the codec by card name (`ArduinoImolaHPH`), never hardcoded `card 0`.
- Direct hardware PCM (`hw:CARD=ArduinoImolaHPH,DEV=0`) capabilities verified via `aplay --dump-hw-params`:
  - Access: `MMAP_INTERLEAVED`, `RW_INTERLEAVED`
  - Format: `S16_LE`, `S24_LE`
  - Channels: `1..8`, Sample rate: `8000..192000 Hz`
  - Period time: **`2500 µs` (`120` frames @ 48 kHz)** to `4.08 s`, Periods: `2..8`

### ZeroScope Waveform Measurements (2.5 V/div, 2 Hz Square Wave)
1. **Unity digital gain (`RX_RX0/1 = 84` / `0 dB`, `ULP` or `LOHIFI`, companders off):**
   - Output swing: **~±1.3–1.4 V (~2.7–2.8 Vpp)**, matching Qualcomm's `1.0 Vrms` (`±1.414 Vpeak`) calibration.
   - Razor-sharp rising edges, zero overshoot/ringing.
   - ~20% exponential droop over 250 ms from an internal **~1 Hz codec HPF** (<1% droop over a 10 ms pulse).
2. **Headroom mode (`RX_HPH PWR Mode = LOHIFI`, `RX_RX0/1 = 90` / `+6 dB`, `HPHL/R Volume = 20`, companders off):**
   - Output swing: **~±1.75–1.85 V (~3.5–3.7 Vpp)** — right against the `PM4125` ±2.04 V rails.
   - **Completely flat-topped (zero droop over 250 ms)** because the ~1 Hz HPF sits *before* the digital gain/saturation stage, clamping the plateau solidly to the full rail.
3. **Stream-close transient:**
   - Closing the ALSA PCM stream powers down the headphone PA and produces a small transient glitch on ZeroScope. Production code must keep the PCM stream continuously open (streaming `0` when stopped) to prevent false triggers.

---

## 4. Real Eurorack Bench Results

Tested at 120 BPM (`LOHIFI`, `RX_RX0/1 = 90` / `+6 dB`, `L = Clock`, `R = Reset every bar`) with unipolar (`0 → +1.8 V`) and bipolar (`-1.8 V → +1.8 V`) 4 PPQN (10 ms pulse) and 24 PPQN (4 ms pulse) waveforms:

| Module | Cable-Only Result (A2, ~+1.8 V / 3.6 Vpp) | Notes |
| :--- | :--- | :--- |
| **Instruo Tàgh** | **Pass (Unipolar & Bipolar)** | Reacts cleanly to clock pulses directly from A2 with no external amplification. |
| **Moog Labyrinth** | **Below threshold cable-only; Pass with rack gain** | Normalled `CLOCK IN` switching jack breaks internal clock on plug-in; DC-coupled trigger threshold exceeds `+1.8 V`. Triggers reliably when amplified through a Eurorack multiplier/attenuverter utility (or clocked via MIDI). |

---

## 5. Lessons Learned & Phase 2 Design Requirements

1. **UNO Q factory L/R volume imbalance (`RX_RX1 = 101` vs. `RX_RX0 = 84`):**
   - Stock UNO Q ALSA state / volume changes can leave Right boosted by `+17 dB` relative to Left.
   - `tactusd` must **explicitly program the full `ArduinoImolaHPH` mixer state on startup/open** rather than relying on `alsactl` defaults.
2. **Always open ALSA by card name (`ArduinoImolaHPH`):**
   - Never assume `card 0`; USB-MIDI dongles frequently enumerate before `remoteproc1` finishes booting.
3. **Keep the PCM stream continuously open:**
   - Stream silence (`0`) when transport is stopped so the `PM4125` PA stays biased and never emits power-up/power-down clicks into Eurorack clock/reset inputs.
4. **Pure-Rust ALSA PCM UAPI + isolated `rt-audio` thread:**
   - Talk directly to `/dev/snd/pcmC{card}D0p` and `/dev/snd/controlC{card}` via `libc::ioctl` (matching `crates/tactusd/src/midi/rawmidi_uapi.rs`) with zero `libasound` C dependencies.
   - Run `rt-audio` at `SCHED_FIFO 70` off Core `3`, fed by a non-blocking `rtrb` SPSC event ring from `rt-sync` (`SCHED_FIFO 75`, Core `3`), using `SNDRV_PCM_IOCTL_DELAY` for sample-accurate (~21 µs) phase alignment with MIDI Clock and Ableton Link.
5. **Document voltage envelope clearly:**
   - State **~+1.8 V peak / ~3.6 Vpp (A2 Headphone Out)** in docs and Web UI so users know low-threshold modules (e.g., Instruo Tàgh, Korg Volca, Teenage Engineering PO) work cable-only while ≥2.5 V inputs (e.g., Moog Labyrinth) need a rack gain/attenuverter stage.

---

## 6. Reproducible Bench Setup & Test Commands

The live bench test WAVs (`test1_dc_voltage.wav`, `test1b_headroom.wav`, `test2_4ppqn_unipolar.wav`, `test2b_4ppqn_bipolar.wav`, `test3_24ppqn_unipolar.wav`) and `play.sh` live in `/tmp/tactus-cv-test/` on `tactus.local` (note: `/tmp` is `tmpfs` and clears on reboot).

### Mixer Initialization (`ArduinoImolaHPH` A2 Headphone Out)
```bash
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_CODEC_DMA_RX_0 Audio Mixer MultiMedia1' 1
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_MACRO RX0 MUX' 'AIF1_PB'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_MACRO RX1 MUX' 'AIF1_PB'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX INT0_1 MIX1 INP0' 'RX0'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX INT1_1 MIX1 INP0' 'RX1'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX INT0 DEM MUX' 'CLSH_DSM_OUT'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX INT1 DEM MUX' 'CLSH_DSM_OUT'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_HPH PWR Mode' 'LOHIFI'
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_COMP1 Switch' 0
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_COMP2 Switch' 0
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHL_COMP Switch' 0
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHR_COMP Switch' 0
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHL_RDAC Switch' 1
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHR_RDAC Switch' 1
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHL Switch' 1
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHR Switch' 1
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHL Volume' 20
amixer -c ArduinoImolaHPH cset iface=MIXER,name='HPHR Volume' 20
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_RX0 Digital Volume' 90
amixer -c ArduinoImolaHPH cset iface=MIXER,name='RX_RX1 Digital Volume' 90
amixer -c ArduinoImolaHPH cset iface=MIXER,name='ADC2_MIXER Switch' 0
amixer -c ArduinoImolaHPH cset iface=MIXER,name='ADC2 Switch' 0
```

### Playback Commands
```bash
/tmp/tactus-cv-test/play.sh test1_dc_voltage.wav       # 2 Hz square: L bipolar, R unipolar (20 s)
/tmp/tactus-cv-test/play.sh test1b_headroom.wav        # 2 Hz bipolar square on L & R (25 s)
/tmp/tactus-cv-test/play.sh test2_4ppqn_unipolar.wav   # 120 BPM 4 PPQN (10 ms) + bar Reset, unipolar (30 s)
/tmp/tactus-cv-test/play.sh test2b_4ppqn_bipolar.wav   # 120 BPM 4 PPQN (10 ms) + bar Reset, bipolar (30 s)
/tmp/tactus-cv-test/play.sh test3_24ppqn_unipolar.wav  # 120 BPM 24 PPQN (4 ms) + bar Reset, unipolar (30 s)
```
