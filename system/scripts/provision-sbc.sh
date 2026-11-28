#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Host-side Debian Linux SBC (Raspberry Pi / generic arm64, armhf, amd64) provisioner for tac•tus over SSH.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SYSTEM_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${SYSTEM_DIR}/.." && pwd)"

SSH_TARGET=""
SSH_IDENTITY=""
PUBKEY_PATH=""
ZIGBUILD_TARGET="auto"
BINARY_PATH=""
SKIP_BUILD=0
TARGET_HOSTNAME="tactus"
AP_PSK="${TACTUS_AP_PSK:-}"
WIFI_COUNTRY="${TACTUS_WIFI_COUNTRY:-}"
NOPASSWD_SUDO=0
NO_TRIM=0
STAGE_ONLY=0
ROLLBACK_AP=0
FORCE_AP=0
REBOOT_OPT=""
NON_INTERACTIVE=0
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage:
  provision-sbc.sh --ssh USER@HOST [OPTIONS]

Provision a Raspberry Pi (Zero W, Zero 2 W, 3B/3B+/3A+, 4, 5) or generic Debian 12/13
Linux SBC (arm64, armhf, amd64) over SSH.

Options:
  --ssh USER@HOST         SSH destination (required, e.g. pi@tactus-pi-3b.local)
  -i, --identity FILE     SSH private key path
  --pubkey FILE           SSH public key to install into ~/.ssh/authorized_keys
                          (auto-uses ~/.ssh/id_ed25519.pub or id_rsa.pub if present)
  --target TRIPLE         Override cargo zigbuild target (default: auto from remote dpkg arch:
                          arm64 -> aarch64-unknown-linux-gnu.2.36,
                          armhf -> arm-unknown-linux-gnueabihf.2.36,
                          amd64 -> x86_64-unknown-linux-gnu.2.36)
  --binary FILE           Prebuilt tactusd binary to upload directly (skips cargo zigbuild)
  --skip-build            Reuse existing target/<triple>/release/tactusd without rebuilding
  --hostname NAME         Target mDNS hostname (default: tactus)
  --psk PASSPHRASE        WPA2 passphrase for 'Tactus' WiFi AP (8..63 chars)
  --country CC            2-letter uppercase ISO WiFi country code (e.g. IT, US, DE)
  --nopasswd-sudo         Configure passwordless sudo for the SSH user
  --no-trim               Keep GUI/PipeWire/extra services untouched
  --stage-only            Stage configs & tactusd without switching wlan0 to AP mode
  --rollback-ap           Restore wlan0 to NetworkManager and stop tactus-ap.service
  --force-ap              Force immediate live AP cutover even without wired Ethernet
  --reboot                Reboot automatically when WiFi-only AP cutover requires it
  --no-reboot             Do not prompt or reboot after WiFi-only AP cutover
  --yes                   Non-interactive mode (no prompts)
  --dry-run               Print planned actions without building or connecting over SSH
  -h, --help              Show this help message

Environment variables:
  TACTUS_AP_PSK           Optional WPA2 passphrase for 'Tactus' AP
  TACTUS_WIFI_COUNTRY     Optional 2-letter ISO WiFi country code
EOF
}

log() {
  printf '[tactus-sbc] %s\n' "$*"
}

die() {
  printf '[tactus-sbc] ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --ssh)
      SSH_TARGET="${2:?--ssh requires user@host}"
      shift 2
      ;;
    -i|--identity)
      SSH_IDENTITY="${2:?--identity requires a file path}"
      shift 2
      ;;
    --pubkey)
      PUBKEY_PATH="${2:?--pubkey requires a file path}"
      shift 2
      ;;
    --target)
      ZIGBUILD_TARGET="${2:?--target requires a target triple}"
      shift 2
      ;;
    --binary)
      BINARY_PATH="${2:?--binary requires a file path}"
      SKIP_BUILD=1
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --hostname)
      TARGET_HOSTNAME="${2:?--hostname requires a value}"
      shift 2
      ;;
    --psk)
      AP_PSK="${2:?--psk requires a passphrase}"
      shift 2
      ;;
    --country)
      WIFI_COUNTRY="${2:?--country requires a 2-letter code}"
      shift 2
      ;;
    --nopasswd-sudo)
      NOPASSWD_SUDO=1
      shift
      ;;
    --no-trim)
      NO_TRIM=1
      shift
      ;;
    --stage-only)
      STAGE_ONLY=1
      shift
      ;;
    --rollback-ap)
      ROLLBACK_AP=1
      shift
      ;;
    --force-ap)
      FORCE_AP=1
      shift
      ;;
    --reboot)
      REBOOT_OPT="yes"
      shift
      ;;
    --no-reboot)
      REBOOT_OPT="no"
      shift
      ;;
    --yes)
      NON_INTERACTIVE=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1 (run provision-sbc.sh --help)"
      ;;
  esac
done

[[ -n "$SSH_TARGET" ]] || die "--ssh <user@host> is required (run provision-sbc.sh --help)"

if [[ -n "$SSH_IDENTITY" && ! -f "$SSH_IDENTITY" ]]; then
  die "SSH identity file not found: $SSH_IDENTITY"
fi

if [[ -n "$AP_PSK" ]]; then
  psk_len=${#AP_PSK}
  (( psk_len >= 8 && psk_len <= 63 )) || die "AP passphrase must be 8..63 characters"
  [[ ! "$AP_PSK" =~ [[:cntrl:]] ]] || die "AP passphrase cannot contain control characters"
fi

if [[ -n "$WIFI_COUNTRY" ]]; then
  WIFI_COUNTRY="$(printf '%s' "$WIFI_COUNTRY" | tr '[:lower:]' '[:upper:]')"
  [[ "$WIFI_COUNTRY" =~ ^[A-Z]{2}$ ]] || die "country code must be 2 uppercase letters (e.g. IT, US, DE)"
fi

if [[ -z "$PUBKEY_PATH" ]]; then
  if [[ -f "${HOME}/.ssh/id_ed25519.pub" ]]; then
    PUBKEY_PATH="${HOME}/.ssh/id_ed25519.pub"
  elif [[ -f "${HOME}/.ssh/id_rsa.pub" ]]; then
    PUBKEY_PATH="${HOME}/.ssh/id_rsa.pub"
  fi
fi

SSH_USER="${SSH_TARGET%@*}"
if [[ "$SSH_USER" == "$SSH_TARGET" || -z "$SSH_USER" ]]; then
  SSH_USER=""
fi

if [[ "$DRY_RUN" -eq 1 ]]; then
  planned_target="$ZIGBUILD_TARGET"
  planned_bin="$BINARY_PATH"
  if [[ "$ROLLBACK_AP" -eq 1 ]]; then
    planned_bin="<none (--rollback-ap)>"
  elif [[ -z "$planned_bin" ]]; then
    if [[ "$planned_target" == "auto" ]]; then
      planned_bin="target/<auto-detected>/release/tactusd"
    else
      base_triple="${planned_target%%.[0-9]*}"
      planned_bin="${REPO_ROOT}/target/${base_triple}/release/tactusd"
    fi
  fi

  if [[ "$ROLLBACK_AP" -eq 1 ]]; then
    planned_ap="rollback (--rollback-ap)"
  elif [[ "$STAGE_ONLY" -eq 1 ]]; then
    planned_ap="stage-only (--stage-only)"
  elif [[ "$FORCE_AP" -eq 1 ]]; then
    planned_ap="live-ap (--activate-ap --force-ap)"
  else
    planned_ap="auto (live --activate-ap if wired Ethernet + wlan0, --activate-ap-on-reboot if WiFi-only, --stage-only if no wlan0)"
  fi

  log "Plan:"
  log "  ssh_target : ${SSH_TARGET}"
  log "  target     : ${planned_target}"
  log "  binary     : ${planned_bin}"
  log "  hostname   : ${TARGET_HOSTNAME}"
  log "  ap_mode    : ${planned_ap}"
  exit 0
fi

command -v ssh >/dev/null 2>&1 || die "'ssh' not found on PATH"

SSH_BASE=(ssh -4 -o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new)
[[ -n "$SSH_IDENTITY" ]] && SSH_BASE+=(-i "$SSH_IDENTITY" -o IdentitiesOnly=yes)

if [[ -n "$PUBKEY_PATH" && -f "$PUBKEY_PATH" ]] && ! "${SSH_BASE[@]}" -o BatchMode=yes "$SSH_TARGET" true >/dev/null 2>&1; then
  if command -v ssh-copy-id >/dev/null 2>&1; then
    log "Installing SSH public key via ssh-copy-id..."
    ssh-copy-id -4 -f -i "$PUBKEY_PATH" "$SSH_TARGET"
  fi
fi

log "Probing target board (${SSH_TARGET})..."
PROBE_OUT="$("${SSH_BASE[@]}" "$SSH_TARGET" bash -s <<'PROBE_EOF'
set -euo pipefail
arch="$(dpkg --print-architecture)"
remote_user="$(id -un)"
model=""
if [[ -r /proc/device-tree/model ]]; then
  model="$(tr -d '\0' </proc/device-tree/model 2>/dev/null || true)"
fi
has_wlan0=0
if [[ -d /sys/class/net/wlan0 ]]; then
  has_wlan0=1
fi
has_wired=0
wired_ip=""
for path in /sys/class/net/*; do
  iface="$(basename "$path")"
  case "$iface" in
    en*|eth*|usb*)
      if [[ "$(cat "${path}/operstate" 2>/dev/null || true)" == "up" ]]; then
        wired_ip="$(ip -4 -o addr show dev "$iface" 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n 1 || true)"
        if [[ -n "$wired_ip" ]]; then
          has_wired=1
          break
        fi
      fi
      ;;
  esac
done
ssh_on_wlan=0
if [[ -n "${SSH_CONNECTION:-}" ]]; then
  ssh_server_ip="$(awk '{print $3}' <<<"$SSH_CONNECTION")"
  wlan_ips="$(ip -4 -o addr show dev wlan0 2>/dev/null | awk '{print $4}' | cut -d/ -f1 || true)"
  if [[ -n "$ssh_server_ip" ]] && grep -Fxq "$ssh_server_ip" <<<"$wlan_ips"; then
    ssh_on_wlan=1
  fi
fi
printf 'ARCH=%s\nREMOTE_USER=%s\nMODEL=%s\nHAS_WLAN0=%s\nHAS_WIRED=%s\nWIRED_IP=%s\nSSH_ON_WLAN=%s\n' \
  "$arch" "$remote_user" "$model" "$has_wlan0" "$has_wired" "$wired_ip" "$ssh_on_wlan"
PROBE_EOF
)"

REMOTE_ARCH=""
REMOTE_USER=""
REMOTE_MODEL=""
HAS_WLAN0=0
HAS_WIRED=0
WIRED_IP=""
SSH_ON_WLAN=0
while IFS='=' read -r k v; do
  case "$k" in
    ARCH) REMOTE_ARCH="$v" ;;
    REMOTE_USER) REMOTE_USER="$v" ;;
    MODEL) REMOTE_MODEL="$v" ;;
    HAS_WLAN0) HAS_WLAN0="$v" ;;
    HAS_WIRED) HAS_WIRED="$v" ;;
    WIRED_IP) WIRED_IP="$v" ;;
    SSH_ON_WLAN) SSH_ON_WLAN="$v" ;;
  esac
done <<<"$PROBE_OUT"

log "Detected board: arch=${REMOTE_ARCH:-unknown}, wlan0=${HAS_WLAN0}, wired=${HAS_WIRED}, model=${REMOTE_MODEL:-unknown}"

if [[ "$SSH_ON_WLAN" -eq 1 && "$HAS_WIRED" -eq 1 && -n "$WIRED_IP" && "$STAGE_ONLY" -eq 0 && "$ROLLBACK_AP" -eq 0 ]]; then
  log "SSH resolved to wlan0 while Ethernet (${WIRED_IP}) is up; pinning SSH HostName to ${WIRED_IP} for safe AP cutover."
  SSH_BASE+=(-o "HostName=${WIRED_IP}")
fi

if [[ "$ZIGBUILD_TARGET" == "auto" ]]; then
  case "$REMOTE_ARCH" in
    arm64) ZIGBUILD_TARGET="aarch64-unknown-linux-gnu.2.36" ;;
    armhf) ZIGBUILD_TARGET="arm-unknown-linux-gnueabihf.2.36" ;;
    amd64) ZIGBUILD_TARGET="x86_64-unknown-linux-gnu.2.36" ;;
    *)
      die "unsupported remote Debian architecture '${REMOTE_ARCH}' (expected arm64, armhf, or amd64; pass --target or --binary)"
      ;;
  esac
fi

BASE_TRIPLE="${ZIGBUILD_TARGET%%.[0-9]*}"

if [[ "$ROLLBACK_AP" -eq 0 ]]; then
  if [[ "$SKIP_BUILD" -eq 0 ]]; then
    command -v cargo >/dev/null 2>&1 || die "'cargo' not found on PATH"
    cargo zigbuild --help >/dev/null 2>&1 || die "'cargo-zigbuild' not found (install with: cargo install cargo-zigbuild)"
    if command -v rustup >/dev/null 2>&1; then
      if ! rustup target list --installed | grep -Fxq "$BASE_TRIPLE"; then
        die "Rust target '${BASE_TRIPLE}' is not installed (run: rustup target add ${BASE_TRIPLE})"
      fi
    fi
    log "Cross-compiling tactusd (${ZIGBUILD_TARGET})..."
    (cd "$REPO_ROOT" && cargo zigbuild -p tactusd --release --target "$ZIGBUILD_TARGET")
  fi

  if [[ -z "$BINARY_PATH" ]]; then
    BINARY_PATH="${REPO_ROOT}/target/${BASE_TRIPLE}/release/tactusd"
  fi
  [[ -f "$BINARY_PATH" ]] || die "tactusd binary not found: $BINARY_PATH"
fi

REMOTE_STAGE="/tmp/tactus-sbc-provision"
ssh_cleanup() {
  "${SSH_BASE[@]}" "$SSH_TARGET" "rm -rf ${REMOTE_STAGE}" >/dev/null 2>&1 || true
}
trap ssh_cleanup EXIT

TAR_ARGS=()
if tar --version 2>&1 | grep -qi bsdtar; then
  TAR_ARGS+=(--no-xattrs --no-mac-metadata)
elif tar --help 2>&1 | grep -q -- '--no-xattrs'; then
  TAR_ARGS+=(--no-xattrs)
fi

log "Uploading system/ scripts and binary to ${SSH_TARGET}:${REMOTE_STAGE}..."
"${SSH_BASE[@]}" "$SSH_TARGET" "rm -rf ${REMOTE_STAGE} && mkdir -p ${REMOTE_STAGE}"
COPYFILE_DISABLE=1 tar "${TAR_ARGS[@]}" -C "$REPO_ROOT" -cf - Cargo.toml system | \
  "${SSH_BASE[@]}" "$SSH_TARGET" "tar -C ${REMOTE_STAGE} -xf - && chmod +x ${REMOTE_STAGE}/system/scripts/*.sh"

if [[ "$ROLLBACK_AP" -eq 0 ]]; then
  "${SSH_BASE[@]}" "$SSH_TARGET" "cat > ${REMOTE_STAGE}/tactusd && chmod 0755 ${REMOTE_STAGE}/tactusd" < "$BINARY_PATH"
fi

prov_args=()
REBOOT_NEEDED=0

if [[ "$ROLLBACK_AP" -eq 1 ]]; then
  prov_args+=(--rollback-ap)
else
  prov_args+=(--factory --hostname "$TARGET_HOSTNAME" --binary "${REMOTE_STAGE}/tactusd")
  [[ "$NO_TRIM" -eq 1 ]] && prov_args+=(--no-trim)
  if [[ "$NOPASSWD_SUDO" -eq 1 ]]; then
    prov_args+=(--nopasswd-sudo)
    sudo_user="${SSH_USER:-$REMOTE_USER}"
    if [[ -n "$sudo_user" && "$sudo_user" != "root" ]]; then
      prov_args+=(--sudo-user "$sudo_user")
    fi
  fi

  if [[ "$STAGE_ONLY" -eq 1 ]]; then
    prov_args+=(--stage-only)
  elif [[ "$HAS_WLAN0" -eq 0 ]]; then
    log "No wlan0 interface detected; staging Ethernet/LAN-only mode (--stage-only)."
    prov_args+=(--stage-only)
  elif [[ "$HAS_WIRED" -eq 1 || "$FORCE_AP" -eq 1 ]]; then
    prov_args+=(--activate-ap)
    [[ "$FORCE_AP" -eq 1 ]] && prov_args+=(--force-ap)
  else
    log "No wired Ethernet uplink detected (WiFi-only SSH); arming AP mode for reboot."
    prov_args+=(--activate-ap-on-reboot)
    REBOOT_NEEDED=1
  fi
fi

PROV_ARGS_QUOTED="$(printf '%q ' "${prov_args[@]}")"
ENV_PAYLOAD=""
if [[ -n "$AP_PSK" ]]; then
  ENV_PAYLOAD+="$(printf 'TACTUS_AP_PSK=%q\n' "$AP_PSK")"
fi
if [[ -n "$WIFI_COUNTRY" ]]; then
  ENV_PAYLOAD+="$(printf 'TACTUS_WIFI_COUNTRY=%q\n' "$WIFI_COUNTRY")"
fi
if [[ -n "$ENV_PAYLOAD" ]]; then
  printf '%s' "$ENV_PAYLOAD" | "${SSH_BASE[@]}" "$SSH_TARGET" "umask 077 && cat > ${REMOTE_STAGE}/.env"
fi

HOST_EPOCH="$(date -u +%s)"
REMOTE_CMD="if [ \"\$(timedatectl show -p NTPSynchronized --value 2>/dev/null || echo no)\" != 'yes' ]; then date -u -s '@${HOST_EPOCH}' >/dev/null 2>&1 || true; fi; if [ -f ${REMOTE_STAGE}/.env ]; then set -a; . ${REMOTE_STAGE}/.env; set +a; fi; ${REMOTE_STAGE}/system/scripts/provision-debian.sh ${PROV_ARGS_QUOTED}"

log "Running provision-debian.sh on ${SSH_TARGET}..."
if "${SSH_BASE[@]}" "$SSH_TARGET" 'sudo -n true' >/dev/null 2>&1; then
  "${SSH_BASE[@]}" "$SSH_TARGET" "sudo -n bash -c $(printf '%q' "$REMOTE_CMD")"
else
  "${SSH_BASE[@]}" -tt "$SSH_TARGET" "sudo bash -c $(printf '%q' "$REMOTE_CMD")"
fi

ssh_cleanup
trap - EXIT

if [[ "$REBOOT_NEEDED" -eq 1 ]]; then
  do_reboot="no"
  if [[ "$REBOOT_OPT" == "yes" ]]; then
    do_reboot="yes"
  elif [[ "$REBOOT_OPT" == "no" || "$NON_INTERACTIVE" -eq 1 ]]; then
    do_reboot="no"
  else
    printf 'Reboot the board now to activate the Tactus WiFi AP? [Y/n]: '
    read -r ans_reboot
    if [[ ! "$ans_reboot" =~ ^[Nn]$ ]]; then
      do_reboot="yes"
    fi
  fi

  if [[ "$do_reboot" == "yes" ]]; then
    log "Rebooting board..."
    reboot_rc=0
    if "${SSH_BASE[@]}" "$SSH_TARGET" 'sudo -n true' >/dev/null 2>&1; then
      "${SSH_BASE[@]}" "$SSH_TARGET" 'sudo -n systemctl reboot' || reboot_rc=$?
    else
      "${SSH_BASE[@]}" -tt "$SSH_TARGET" 'sudo systemctl reboot' || reboot_rc=$?
    fi
    if [[ "$reboot_rc" -eq 0 || "$reboot_rc" -eq 255 ]]; then
      log "Board is rebooting. Connect to WiFi SSID 'Tactus' and open http://${TARGET_HOSTNAME}.local or http://10.42.0.1"
    else
      die "reboot command failed (exit $reboot_rc); run 'sudo reboot' on the board manually"
    fi
  else
    log "Skipping reboot. Run 'sudo reboot' on the board to switch wlan0 to the 'Tactus' AP."
  fi
elif [[ "$ROLLBACK_AP" -eq 0 && "$STAGE_ONLY" -eq 0 && "$HAS_WLAN0" -eq 1 ]]; then
  log "Provisioning complete! Web UI: http://${TARGET_HOSTNAME}.local or http://10.42.0.1 (SSID: Tactus)"
elif [[ "$ROLLBACK_AP" -eq 0 ]]; then
  log "Provisioning complete! Web UI: http://${TARGET_HOSTNAME}.local"
else
  log "Done."
fi
