# AGENTS.md — tac•tus

## 1. Operational & Token-Efficiency Rules

### Scope & File Reading Discipline
- **Search before reading:** Locate symbols/patterns first via `rg -n` or `ast-grep -l rust -p '<pattern>'` (never `sg`) before opening files.
- **Targeted & line-range reads:** Read ONLY files explicitly referenced in the prompt, compiler error, or matching crate. For files > 250 lines, inspect targeted line ranges around target symbols instead of dumping the full file.
- **Plan before editing:** For multi-file changes, output a 3-bullet action plan first. Never reformat or rewrite untouched functions outside the target diff.

### Lazy-Loaded Context & Skills (Progressive Disclosure)
Do NOT preload `SPEC.md`, `ARCHITECTURE.md`, `MILESTONES.md`, or `.agents/skills/*/SKILL.md` at session start. Load a file ONLY when the task touches its trigger:

| File / Skill Path | Load Trigger (Read ONLY when...) |
|---|---|
| `SPEC.md` | Implementing or verifying sync algorithms, APIs, or config schemas. |
| `ARCHITECTURE.md` | Changing threading topology, IPC rings, or boot/service lifecycles. |
| `MILESTONES.md` | Checking or updating milestone completion status. |
| `.agents/skills/rt-midi-engine/SKILL.md` (`/rt-midi-engine`) | Editing RT sync, ALSA RawMIDI/PCM/CTL UAPI, CV/Audio Sync (`rt-audio`), clock bridging, `rtrb`, or Tokio `AsyncFd`. |
| `.agents/skills/ap-networking-systemd/SKILL.md` (`/ap-networking-systemd`) | Editing WiFi AP, `systemd`, `hostapd`, `dnsmasq`, `avahi`, `NetworkManager`, or `status_led.rs`. |
| `.agents/skills/web-ui-pwa/SKILL.md` (`/web-ui-pwa`) | Editing `crates/tactusd/web/`, `crates/tactusd/src/web.rs`, or brand/screenshot assets in `docs/images/`. |
| `.agents/skills/unoq-ops/SKILL.md` (`/unoq-ops`) | Running UNO Q & Raspberry Pi / Debian SBC SSH/ADB ops, provisioning, deploying `tactusd`, or flashing `mcu/tactus-zephyr`. |
| `.agents/skills/crate-release/SKILL.md` (`/crate-release`) | Releasing crates to `crates.io`. |

- **Section-level reads:** When a doc exceeds 150 lines, run `rg -n "^## "` first and read only the matching section.

### Silent Build, Test & Verification Discipline
Use quiet/short commands during inner edit loops; run the full verification suite before finishing:
- **Fast Check:** `cargo check --workspace --message-format=short --quiet`
- **Targeted Test:** `cargo test -p <crate> <test_name> -- --quiet`
- **Log truncation:** Pipe verbose outputs through `| tail -n 30` so compiler warnings or long logs do not flood the context window.
- **Final Verification Loop** (zero warnings required; `cargo zigbuild` is mandatory for Linux-gated changes because macOS `clippy` skips `#[cfg(target_os = "linux")]`):
  ```bash
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace -- --quiet
  cargo zigbuild --workspace --release --target aarch64-unknown-linux-gnu.2.36
  cargo zigbuild --workspace --release --target arm-unknown-linux-gnueabihf.2.36
  # When editing Web UI or system scripts:
  ./system/scripts/check-invariants.sh
  node --check crates/tactusd/web/app.js
  bash -n system/scripts/*.sh system/release/install.sh system/kernel/*.sh && shellcheck system/scripts/*.sh system/release/install.sh system/kernel/*.sh
  ./system/scripts/test-release-scripts.sh
  ```

### Loop & Retry Circuit Breaker
- **Max 2 auto-fix retries:** If `cargo check`, `clippy`, `zigbuild`, or `cargo test` fails after applying a fix, attempt at most **2** corrective iterations.
- **Stop & report:** If the error persists after the 2nd attempt, STOP immediately, output the exact error (max 15 lines), and ask for guidance.

### Communication Style
- Be terse. Skip filler and recaps; report completion with modified files, verification commands run, and pass/fail status.

### Post-Implementation `/learn` & Documentation Hygiene
When executing `/learn` or updating docs at task completion, obey strict token-budget routing:
- **Keep `AGENTS.md` compact (< 150 lines):** Only add cross-cutting invariants or recurring failure traps. Compress or merge with existing bullets instead of appending indefinitely.
- **Route deep details out of `AGENTS.md`:**
  - RT/ALSA/kernel details, systemd/AP configs, Web UI specs, or board ops -> matching `.agents/skills/<domain>/SKILL.md` or `SPEC.md` / `ARCHITECTURE.md`.
  - User-facing setup, legal notices, and CLI/AP usage -> `README.md` or `system/release/INSTALL.md` (never internal test workarounds or widget internals).
- **Delta-only updates:** Inspect `git diff --stat` first and update only the sections affected by the current implementation. Never rewrite unrelated docs.

---

## 2. Project Identity & Stack

- **Appliance:** `tactusd` (`tactus.local`) — standalone Linux SBC USB/BLE-MIDI ↔ Ableton Link bridge over a dedicated WiFi AP (primary reference: Arduino UNO Q on Debian 13 `trixie`; verified on Raspberry Pi 3 Model B `arm64`; compatible with Raspberry Pi Zero W / Zero 2 W / 3B+ / 4 / 5 and generic Debian 12/13 `arm64`/`armhf`/`amd64` SBCs; future Yocto `meta-tactus`).
- **Stack:** Rust 2021 workspace + C++17 `abl_link` FFI (`vendor/ableton-link`), `tokio` async control plane (`axum`, `arduino-router`), lock-free `rtrb` SPSC rings to userspace RT threads (`rt-sync` + optional `rt-audio`).
- **Paths:** Config `/var/lib/tactus/config.toml` (`--config` / `TACTUS_CONFIG`), volatile runtime `/run/tactus/` (`tmpfs`).

---

## 3. Directory Map

- `crates/tactus-sync-core/` — Pure-Rust, zero-alloc, OS-independent sync engine & deterministic simulations.
- `crates/tactus-protocol/` — Shared `EngineCommand`, `Copy` RT messages, `AppState`, `TactusConfig`.
- `crates/tactus-link-sys/` — Offline-safe `build.rs` + C99 FFI wrappers for `vendor/ableton-link`.
- `crates/tactusd/` — Daemon binary (`src/` RT/MIDI/audio-CV/control/web/MCU/LED, `web/` embedded mobile PWA).
- `mcu/tactus-zephyr/` — Optional STM32U585 Zephyr sketch (`Arduino_RouterBridge` LED matrix).
- `system/` — `systemd/`, `hostapd/`, `dnsmasq/`, `avahi/`, `NetworkManager/`, `kernel/`, `scripts/`.
- `vendor/ableton-link/` — Pinned `Ableton/link` submodule (`Link-4.1.1`).

---

## 4. Non-Negotiable Invariants

- **Never** require `PREEMPT_RT` or PipeWire; achieve timing determinism strictly in userspace (`SCHED_FIFO`, `mlockall`, `CLOCK_MONOTONIC`, core affinity).
- **Never** allocate, lock a mutex, block on I/O, or call `tokio` inside `rt-sync`; keep `rt-audio` strictly below `rt-sync` (`SCHED_FIFO 70 < 75`), off Core `3`, and zero-`libasound` (direct ALSA PCM/CTL UAPI).
- **Never** implement a pure-Rust Ableton Link protocol; wrap official `abl_link` C99 API in `crates/tactus-link-sys`.
- **Never** download code or run `git` in `build.rs`; support both vendored C++ and `pkg-config`/`ABL_LINK_LIB_DIR` for Yocto offline builds, and keep `Cargo.toml` deps lean.
- **Always** assume `/` is read-only: write persistent state ONLY to `/var/lib/tactus/config.toml` (atomic temp + `fsync` + `rename`); put logs/sockets in `tmpfs`.
- **Never** remove/disable `NetworkManager`; decouple `tactusd.service` from `tactus-ap.service` (`Wants=` only, no `After=`).
- **Never** route 24 PPQN MIDI Clock over `/var/run/arduino-router.sock`; send only low-rate telemetry (`tactus/downbeat` guarded by `cur_beat == 0`, `tactus/beat`, discrete state) and debounced inputs.
- **Branding & Trademarks:** Use lowercase **`tac•tus`** (`•` U+2022) in user-facing docs, Web UI, PWA manifest, and banners; keep code, crates, CLI, hostnames (`tactus.local`), WiFi SSID (`Tactus`), and systemd units plain ASCII. Refer to `"Ableton Link"` / `"Ableton Live"` (never standalone `"Ableton"` as a noun), use `LINK CLOCK` (not `LINK MASTER`), phrase compatibility nominatively (`"for Ableton Link"`), and preserve the non-affiliation disclaimer & `Ableton®`/`Link™` notices in `README.md`, `system/release/THIRD_PARTY_NOTICES.md`, `system/release/INSTALL.md`, and the Web UI footer.
- **Hardware safety (live board):** Never chain disruptive commands (`reboot`, boot/`loader.conf`, AP restarts) after fallible steps with `;` (use `&&` or separate commands); create a rollback and keep SSH/serial access before editing boot/AP config; ask before rebooting a live session.