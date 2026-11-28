---
name: ap-networking-systemd
description: >-
  WiFi Access Point, NetworkManager coexistence, systemd unit supervision, Avahi mDNS,
  and Linux LED1 status/fault handling for Tactus Debian SBCs.
  Use when editing system/{systemd,hostapd,dnsmasq,avahi,NetworkManager,kernel}/ or status_led.rs.
---

# WiFi AP, Systemd & Linux LED1 Rules

## 1. NetworkManager Coexistence
- Never remove or disable `NetworkManager`.
- Exclude `wlan0` and `p2p-dev-wlan0` via `/etc/NetworkManager/conf.d/99-tactus-unmanaged.conf`.

## 2. WiFi AP (`tactus-ap.service`) & DHCP (`tactus-dhcp.service`)
- Default AP: 5 GHz non-DFS ch `36` (`20 MHz` VHT; requires custom UNO Q kernel from `system/kernel/tactus-5ghz.config` so `NO-IR` is cleared).
- Automatic fallback: `tactus-ap.service` `ExecStartPre` checks `iw list` for `5180.0 MHz` — 2.4 GHz-only SBCs (Raspberry Pi Zero W / Zero 2 W / 3B) skip the 3-second poll loop immediately and select `tactus-ap-2g.conf` (2.4 GHz ch `11`, `20 MHz`, clear of BLE advertising), while dual-band radios (`CYW43455` on Pi 3B+/4/5 with stock RPi OS, or custom-kernel UNO Q) select 5 GHz `tactus-ap.conf` unless ch `36` reports `no IR`. Note that Raspberry Pi `brcmfmac` logs `nl80211: multicast to unicast not supported on interface wlan0` (benign; mDNS goes out as DTIM multicast).
- AP activation gate (`ConditionPathExists=`): `tactus-ap.service` MUST declare `ConditionPathExists=/etc/NetworkManager/conf.d/99-tactus-unmanaged.conf` so `tactusd.service`'s `Wants=tactus-ap.service` skips AP startup cleanly (without triggering `OnFailure=tactus-led-fault`) in `--stage-only`, `--rollback-ap`, `--activate-ap-on-reboot` (before reboot), and Ethernet-only SBCs with no `wlan0`.
- WiFi-only & Ethernet-only cutover safety (`provision-debian.sh` / `provision-sbc.sh`): remove stale `99-tactus-unmanaged.conf` before `install_binary` when `MODE=activate-on-reboot`, install `tactusd` **before** AP cutover using `systemctl enable` + `systemctl restart` (never `enable --now` + `restart`, which double-starts `tactusd`), use `systemctl reenable` in both `activate_ap` and `stage_ap_for_reboot` so `[Install]` device symlinks refresh on upgrades, auto-select `--stage-only` when `/sys/class/net/wlan0` is absent, and never stop `wpa_supplicant.service` in `trim_services()` before cutover — disable `--now` inside `activate_ap()`, disable without `--now` inside `stage_ap_for_reboot()`, and leave untouched in `--stage-only`.
- `tactus-ap.service` MUST bind to `sys-subsystem-net-devices-wlan0.device`, order `After=systemd-rfkill.service`, and supervise DHCP via `Upholds=tactus-dhcp.service` — **never** `Wants=` alongside `BindsTo=` (causes a restart storm).
- `tactus-dhcp.service` runs foreground `dnsmasq` with `BindsTo=tactus-ap.service`, omitting DHCP options `3` (gateway) and `6` (DNS).
- `tactusd.service` MUST stay decoupled from `tactus-ap.service` (`Wants=` only, **no `After=`**) so MIDI/Link sync starts immediately at boot.

## 3. Zeroconf (`avahi-daemon`)
- Configure IPv4-only (`use-ipv6=no` in `/etc/avahi/avahi-daemon.conf`), announcing `tactus.local` (or configured hostname), `_tactus._tcp` (auto-detecting `board=` such as `unoq`, `rpi-3b`, `rpi-zero-w` via sysfs/device-tree or `--board`/`TACTUS_BOARD`, and reading `serial_number` from `/sys/devices/soc0/serial_number` or `/proc/device-tree/serial-number`), and `_http._tcp`.
- Disable stock `arduino.service` when trimming boards.

## 4. Linux `LED1` Status (`status_led.rs`)
- Drive `/sys/class/leds/unoq:user-{red,green,blue}1` exclusively on the async `tokio` control plane.
- Yield whenever any per-service `/run/tactus/fault.<unit>.service` sentinel exists (written by `OnFailure=tactus-led-fault@%n.service`) and clear stale `[timer]` triggers after transient faults.
