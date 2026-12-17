# ATP -- Advanced Transparent Proxy

Ultra-lightweight, zero-firewall transparent proxy daemon for rooted Android devices (GKI 5.10+, Pixel). `atpd` supervises sing-box's **In-Kernel eBPF Socket Interception**, reads its **Native API**, answers CLI queries over **Fast-Path UDS IPC**, and senses **secondary VPN tunnels** (WARP `tun0`, WireGuard, Tailscale, Google VPN `ipsec0`) from a single-threaded Rust epoll reactor.

---

[![CI](https://github.com/atpd-project/atpd/actions/workflows/rust-ci.yml/badge.svg)](https://github.com/atpd-project/atpd/actions/workflows/rust-ci.yml)
[![Release](https://img.shields.io/github/v/release/atpd-project/atpd?include_prereleases)](https://github.com/atpd-project/atpd/releases)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](https://www.gnu.org/licenses/gpl-3.0)
[![Platform: Android arm64](https://img.shields.io/badge/Platform-Android%20arm64-green.svg)](https://www.android.com/)
[![Rust](https://img.shields.io/badge/Rust-stable-orange.svg)](https://www.rust-lang.org/)

---

## ⚡ Key Highlights

| Feature | Description |
|---|---|
| **Zero Firewall Rules (0 iptables)** | No `iptables`, `ip6tables`, `ipset`, or policy routing tables. Zero Netfilter overhead and zero `netd` conflict. |
| **In-Kernel eBPF Interception** | Traffic is captured in-kernel by sing-box's eBPF inbound (`ebpf-in`). sing-box owns the eBPF programs and maps; `atpd` never calls `bpf()`. |
| **Native API & Runtime Telemetry** | Uses sing-box `services: [{"type": "api"}]` for health checks and the `SubscribeStatus` gRPC-Web stream for memory, goroutines, connections and traffic. |
| **Fast-Path UDS IPC** | UNIX domain socket (`run/atpd.sock`, mode 0600, peer UID checked) for near-instant `atpd status`. |
| **Multi-VPN Tunnel Sensing** | Netlink route/XFRM events detect **Cloudflare WARP (`tun0` / `warp0`)**, **WireGuard (`wg0`)**, **Tailscale (`tailscale0`)** and **Google VPN (`ipsec0` / `xfrm0`)**, and switch the Clash mode while a VPN is up. |
| **Ultra-Lean Footprint** | ~0.6 MB stripped binary, ~2.4 MB RSS, 2 threads, 3 dependencies (`rustix`, `libc`, `serde_json`), no async runtime, no busy polling. |
| **TCP Congestion Control (BBRv3 / BBR)** | Automatic kernel capability sensing (prioritizing BBRv3 over BBRv1), auto-configuration of `fq` queue discipline, hot-reloadable via `atpd reload`, and live status reporting in `atpd status`. |
| **Resilient Core Lifecycle** | sing-box supervisor with exponential backoff, circuit breaker with cooldown retry, health checks, PID-reuse protection and log rotation. |

---

## 🏗️ Architecture Overview

```text
┌─────────────────────────────────────────────────────────────┐
│                    ATPD (Control Plane)                     │
├─────────────────────────────────────────────────────────────┤
│  1. Core Supervisor & Reactor                               │
│     • Single-threaded epoll reactor (signalfd, timers)      │
│     • sing-box child lifecycle, backoff & circuit breaker   │
│                                                             │
│  2. Network & Tunnel Sensing                                │
│     • Netlink XFRM SA & route event listener                │
│     • WARP / WireGuard / Tailscale / IPsec detection        │
│                                                             │
│  3. Native API & Runtime Telemetry                          │
│     • Auto-detects services: [type: api] in config.json     │
│     • SubscribeStatus + Clash mode RPCs on a worker thread  │
│                                                             │
│  4. Fast-Path UDS IPC                                       │
│     • In-memory status snapshot served over run/atpd.sock   │
└─────────────────────────────────────────────────────────────┘
                               ▲
                               │ Lifecycle & Supervision / API
                               ▼
┌─────────────────────────────────────────────────────────────┐
│                sing-box (eBPF-In Inbound)                   │
├─────────────────────────────────────────────────────────────┤
│  • services: [{"type": "api", "listen_port": 9080}]         │
│  • cgroup socket capture, include/exclude_package policies  │
└─────────────────────────────────────────────────────────────┘
                               ▲
                               │ In-Kernel Socket Capture
                               ▼
┌─────────────────────────────────────────────────────────────┐
│                     Android Kernel (GKI)                    │
└─────────────────────────────────────────────────────────────┘
```

---

## 📱 Supported Devices & Requirements

- **Target**: Android arm64 (bionic, minimum API 24, 16 KB page aligned), e.g. Google Pixel
- **Kernel**: Android GKI 5.10+, 5.15+, 6.1+, 6.6+, 6.12+
- **Root**: KernelSU, APatch, or Magisk
- **Kernel eBPF features** (used by sing-box): `cgroup_sock_addr`, `sched_cls`, `lpm_trie`, `hash`, `array`, `lru_hash`

---

## 📁 Directory Layout

`atpd` derives its root from its own binary path (`/proc/self/exe`); the standard Android root is `/data/adb/atp`:

```text
/data/adb/atp/
├── atpd                 ── ATP daemon
├── atp.conf             ── ATP settings (optional)
├── bin/
│   ├── sing-box         ── Proxy core binary (sing-box)
│   └── honk-box         ── Proxy core binary (honk-box, alternative core)
├── config.json          ── Shared core configuration (sing-box and honk-box read the same file)
├── sing-box.log         ── sing-box log (rotated at 10 MB, 3 copies kept)
├── honk-box.log         ── honk-box log (rotated at 10 MB, 3 copies kept)
└── run/                 ── Runtime directory (auto-created)
    ├── atpd.pid         ── atpd PID
    ├── atpd.sock        ── UDS command socket (0600)
    ├── atp.log          ── atpd log
    ├── sing-box.pid     ── sing-box PID (when sing-box is the active core)
    └── honk-box.pid     ── honk-box PID (when honk-box is the active core)
```

---

## 🚀 Quick Start

### 1. Installation

Download `atpd-<version>-android-arm64.tar.gz` from [Releases](https://github.com/atpd-project/atpd/releases) and verify it against `sha256sums.txt`. Then, as root:

```bash
mkdir -p /data/adb/atp/bin /data/adb/atp/run
tar -xzf atpd-*-android-arm64.tar.gz -C /data/adb/atp ./atpd
cp /path/to/sing-box /data/adb/atp/bin/sing-box
# Alternative core (same shared config.json): cp /path/to/honk-box /data/adb/atp/bin/honk-box
cp /path/to/config.json /data/adb/atp/config.json
chmod 755 /data/adb/atp/atpd /data/adb/atp/bin/sing-box
```

### 2. CLI Commands

```bash
/data/adb/atp/atpd start     # Start daemon and sing-box (daemonizes)
/data/adb/atp/atpd status    # Show daemon, VPN tunnel, and traffic status
/data/adb/atp/atpd restart   # Restart daemon and sing-box
/data/adb/atp/atpd reload    # Reload configuration without restart (SIGHUP)
/data/adb/atp/atpd stop      # Stop daemon and sing-box
/data/adb/atp/atpd check     # Validate configuration and exit
```

Options: `-c FILE` config, `-p FILE` PID file, `-f` foreground, `-V` verbose, `-q` quiet, `-n` no color, `-v` version.

### 3. Boot Service

The boot script from the C version works unchanged with the Rust binary. Copy [`service.d/atpd_service.sh`](https://github.com/atpd-project/atpd/blob/archive/c-main/service.d/atpd_service.sh) to `/data/adb/service.d/` and `chmod 755` it.

---

## ⚙️ Configuration Reference

### `atp.conf` (optional)

```ini
# Proxy core: auto (default), sing-box, or honk-box (legacy value "honk" is still accepted;
# switchable via atpd reload or restart). Both cores read the same config.json.
# CORE_TYPE="auto"
# Optional per-core overrides (paths can be relative to DATA_DIR; fall back to SERVICE_ARGS / SERVICE_ENV;
# legacy HONK_ARGS / HONK_ENV are still accepted as aliases of HONKBOX_ARGS / HONKBOX_ENV)
# SINGBOX_ARGS="-c config.json -c ebpf-inbound.json"
# HONKBOX_ARGS="-c config.json"

# Core user and group
CORE_USER_GROUP="root:net_admin"

LOG_TIMESTAMP=1

# API connection (auto-detected from the shared config.json: services[type=api] and/or experimental.clash_api)
# API_HOST="127.0.0.1"
# API_PORT=9080
# API_SECRET=""

# Supervisor
SERVICE_START_TIMEOUT=30
SERVICE_STOP_TIMEOUT=10
SERVICE_MAX_FAILURES=5
SERVICE_CIRCUIT_THRESHOLD=5
SERVICE_CIRCUIT_COOLDOWN=60
SERVICE_HEALTH_CHECK_INTERVAL=5000

# Switch Clash mode while a VPN is up
VPN_AUTO_MODE=1
VPN_TARGET_MODE="Google VPN"
VPN_FALLBACK_MODE="Rule"
# VPN_BYPASS_ROUTES="100.64.0.0/10 fd7a:115c:a1e0::/48 192.168.88.0/24"
# VPN_BYPASS_PREF=12400

# TCP Congestion Control
# auto (default): detects bbr3, falls back to bbr, and automatically configures default_qdisc to fq
# Options: "auto", "bbr3", "bbr", "cubic", "reno", or "off" (keep system default)
TCP_CONGESTION="auto"
```

Older key names (`WORK_DIR`, `CLASH_SECRET`, `VPN_AUTO_CLASH_MODE`, `VPN_CLASH_MODE`, `VPN_DEFAULT_MODE`) are still accepted.

### `config.json` (shared by sing-box and honk-box)

```json
{
  "log": { "level": "info", "timestamp": true },
  "services": [
    { "type": "api", "tag": "api-service", "listen": "127.0.0.1", "listen_port": 9080 }
  ],
  "experimental": {
    "clash_api": { "external_controller": "127.0.0.1:9090", "secret": "" }
  },
  "inbounds": [
    {
      "type": "ebpf",
      "tag": "ebpf-in",
      "cgroup_enabled": true,
      "cgroup_path": "/sys/fs/cgroup",
      "network": ["tcp", "udp"]
    }
  ],
  "route": { "auto_detect_interface": true }
}
```

Both cores read this one file — there is no separate honk-box configuration. `atpd` launches the active core the same way for either binary (`<core> run -D <data_dir> -c <data_dir>/config.json`) and validates it with `<core> check -c <data_dir>/config.json` before starting or switching. Place the honk-box binary at `bin/honk-box` (from [atpd-project/honk-box](https://github.com/atpd-project/honk-box)) and/or sing-box at `bin/sing-box`; with `CORE_TYPE="auto"` the installed binary decides, or set `CORE_TYPE="honk-box"` / `CORE_TYPE="sing-box"` explicitly. Switching cores does not swap configuration files.

`services[].type: "api"` exposes the Native API that `atpd` uses for health checks, status and Clash mode control with sing-box. `experimental.clash_api` is the endpoint `atpd` uses with honk-box (default port `9090`) for health checks, status metrics, and Clash mode switching (`Rule` / `Global` / `Direct`), and enables sing-box's mode engine. Keep the shared file to fields both cores understand; core-specific extras (for example each core's own eBPF inbound options) belong in a per-core fragment appended via `SINGBOX_ARGS` / `HONKBOX_ARGS` with an extra `-c`. On Android, `include_package` / `exclude_package` can be added to the sing-box eBPF inbound. Verify a shared file against both cores before deploying it:

```bash
sing-box check -c /data/adb/atp/config.json
honk-box check -c /data/adb/atp/config.json
```

When a supported VPN interface (`ipsecN`, `tunN`, `wgN`, `warpN`, `tailscaleN`) comes up, `atpd` checks that `VPN_TARGET_MODE` is one of the active core's modes, saves the current mode and switches to the target. When the VPN goes down, it restores the saved mode (or `VPN_FALLBACK_MODE`).

### Migrating from honk-core + `config.dae`

honk was renamed to [honk-box](https://github.com/atpd-project/honk-box) and aligned with sing-box: the binary is now `honk-box`, the configuration is sing-box-style JSON, and the CLI is `run` / `check` / `version`. To migrate an existing honk deployment:

1. Wait for a honk-box release that ships the JSON configuration and `run`/`check` CLI, and install it as `bin/honk-box`. Note that `v0.1.0-beta.19` still ships the old form (asset `honk-android-arm64.tar.gz` containing `honk-core`, dae-syntax config) — renaming that binary alone is not a migration.
2. Convert `config.dae` to JSON and merge it into the shared `config.json` (nodes/groups/routing become `outbounds`/`route`; `experimental.clash_api` keeps its name). There is no automatic converter; keep `config.dae` and `bin/honk-core` in place until the new core is verified, so rollback stays possible.
3. Update `atp.conf` if needed: `CORE_TYPE="honk-box"` (the legacy `CORE_TYPE="honk"` and `HONK_ARGS` / `HONK_ENV` keys are still accepted), then `atpd check` and `atpd reload` (or restart) to switch.

---

## 🛠️ Building & Testing

```bash
# Android release binary (needs the Android NDK linker)
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=/path/to/ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang
cargo build --release --target aarch64-linux-android

# Host checks
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI also runs the tests under ASan and TSan, and runs the C version's integration and benchmark harnesses (from [`archive/c-dev`](https://github.com/atpd-project/atpd/tree/archive/c-dev/tests)) against the Rust binary. Device testing: [`docs/agy-pixel-test.md`](docs/agy-pixel-test.md).

The C implementation is archived on the [`archive/c-main`](https://github.com/atpd-project/atpd/tree/archive/c-main) and [`archive/c-dev`](https://github.com/atpd-project/atpd/tree/archive/c-dev) branches.

---

## 📜 License

GPL-3.0 License.

## 🙏 Acknowledgments

- **[sing-box]** by [SagerNet](https://github.com/SagerNet) — The universal proxy core providing native eBPF inbound and Native API capabilities.
- **[honk-box](https://github.com/atpd-project/honk-box)** — The alternative eBPF proxy core, sharing the same `config.json`.
- **[AndroidTProxyShell]** by [CHIZI-0618](https://github.com/CHIZI-0618) — Transparent proxying patterns on Android.
- **[atp4pixel]** by [yapixel](https://github.com/yapixel/atp4pixel) — Pure eBPF architecture reference for Android GKI kernels.
