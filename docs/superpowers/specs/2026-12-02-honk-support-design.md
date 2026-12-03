# Design: Add `honk` Proxy Core Support to `atpd`

**Target Repository:** `/home/ezhang/atpd` (`https://github.com/atpd-project/atpd`)
**Base Branch:** `main` (`1d8ba61c`), implemented on a new branch `feat/honk-support` (leaving `feat/responsive-status-dashboard` untouched).
**Reference Core:** `https://github.com/atpd-project/honk` (`android` branch, `honk-core` binary).

---

## 1. Intent & Why

Enable `atpd` to launch, supervise, health-check, and display status for `honk` (`honk-core`) alongside existing `sing-box` support, without adding third-party Cargo crates or breaking existing `sing-box` deployments and tests.

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- Support selecting between `sing-box` and `honk` via `CORE_TYPE` (`auto` | `sing-box` | `honk`, default `auto`) in `atp.conf`.
- Launch and supervise `honk-core -c <conf_path>` (respecting `SERVICE_ARGS`, `SERVICE_ENV`, `CORE_USER_GROUP`, log rotation, PID-reuse checks).
- Sync `API_HOST`, `API_PORT`, and `API_SECRET` from `<DATA_DIR>/config.dae` (`experimental.clash_api`) when not overridden in `atp.conf`.
- Integrate `honk`'s Clash HTTP/1.1 REST API (`GET /version`, `GET /configs`, `PATCH /configs`, `GET /connections`) for readiness/health probes, `atpd status` telemetry, and `VPN_AUTO_MODE` mode switching.
- Keep `netlink/leak_guard.rs` safe when `honk` (`.dae`) is active by skipping `config.json` parsing.

### Non-Goals
- Supporting `honk`'s opt-in Native HTTP API (`/api/v1/*`) or WebSocket streaming (`/traffic`, `/memory`).
- Full `.dae` AST/routing parsing (only minimal `experimental.clash_api` extraction).
- Running `honk-core android-check` during every `atpd start` preflight (it loads kernel eBPF programs and ignores config files).
- Modifying `/home/ezhang/atpd-rust` or `atpd-project/honk`.

### Anti-Goals
- Breaking existing `sing-box` defaults, CLI arguments, gRPC-Web API, or unit/smoke tests.
- Failing startup or spamming logs because `leak_guard.rs` tries to parse `config.dae` as JSON, or because `VPN_TARGET_MODE="Google VPN"` is absent from `honk`'s `mode-list`.
- Adding external HTTP/async dependencies (`reqwest`, `tokio`, etc.).

## 3. Constraints

- **Zero new dependencies**: Use `std::net::TcpStream` + `serde_json` + `rustix` + `libc` already in `Cargo.toml`.
- **Android arm64 & safety**: `opt-level = "z"`, `lto = "fat"`, `panic = "abort"`, strict input validation (`SERVICE_ARGS` no shell quoting, IPv4 `API_HOST`, port `1..=65535`).
- **Commit hygiene**: `TZ=Asia/Tokyo`, `type(scope): ...` subjects, no body unless non-obvious invariant.

## 4. Approaches Considered

1. **Approach A (Selected): `CORE_TYPE` Dual-Core Support + Clash HTTP API Adapter**
   - Adds `CORE_TYPE` (`auto` | `sing-box` | `honk`), `.dae` `clash_api` sync, `honk-core` process lifecycle, and a lightweight blocking HTTP/1.1 Clash API client in `src/nativeapi/` with zero new crates.
   - Chosen because it gives full parity for health probes, `atpd status` telemetry, and `VPN_AUTO_MODE` switching while keeping `sing-box` intact.
2. **Approach B (Rejected): Minimal Process Supervision Only**
   - Only spawns `honk-core` and probes TCP/`GET /version`; leaves `atpd status` API fields `N/A` and skips Clash mode switching. Rejected as unnecessarily limited when Clash HTTP endpoints are simple JSON over HTTP/1.1.
3. **Approach C (Rejected): `honk` Native HTTP API (`/api/v1/*`)**
   - Disabled by default in `honk`, absent in `-clash-api` builds, and `/api/v1/x-honk/runtime/mode` is currently gated (`404 capability_not_supported`).

## 5. Detailed Design

### 5.1 Configuration & Core Resolution (`src/config/`)

- **Schema (`validator.rs`, `atp_conf.rs`, `mod.rs`)**:
  - Add `CORE_TYPE` (String, `allow_empty: false`) to `CONFIG_SCHEMA` and `CoreConfig.core_type: CoreType` (`Auto`, `SingBox`, `Honk`; default `Auto`).
  - Accepted values (case-insensitive): `"auto"`, `"sing-box"`, `"honk"`. Any other value fails config parsing/validation.
  - `classify_reload`: changes to `core_type` or resolved core trigger `ReloadChanges::REQUIRES_RESTART` (`"CORE_TYPE"`).
- **Deterministic Core Resolution (`Config::resolved_core(&self) -> ResolvedCore`)**:
  - `CoreType::SingBox` -> `ResolvedCore::SingBox`
  - `CoreType::Honk` -> `ResolvedCore::Honk`
  - `CoreType::Auto`:
    - Inspect `<data_dir>/bin/honk-core`, `<data_dir>/bin/sing-box`, `<data_dir>/config.dae`, `<data_dir>/config.json` (falling back to `.` if `data_dir` is empty).
    - Select `ResolvedCore::Honk` if:
      - `bin/honk-core` exists **and** (`config.dae` exists or `bin/sing-box` does not exist), **or**
      - `config.dae` exists **and** `bin/sing-box` does not exist **and** `config.json` does not exist.
    - Otherwise select `ResolvedCore::SingBox` (preserves 100% compatibility when neither or both exist with `sing-box` present).
- **Default API Port**:
  - Track `ConfigPresence` (`api_port`, `api_host`, `api_secret`).
  - When `ResolvedCore::Honk` is active and neither `atp.conf` nor `config.dae` sets `API_PORT`, set `cfg.api.port = 9090` (matching `honk` defaults); for `SingBox`, keep `9080`.
- **`.dae` Config Sync (`sync_from_honk_dae`)**:
  - Runs when `ResolvedCore::Honk` is selected and `<data_dir>/config.dae` exists.
  - Lightweight brace-depth + string/comment-aware scanner (`#` and `//` line comments; `'...'` and `"..."` literals; no full `.dae` AST).
  - Finds top-level `experimental { ... }` -> nested `clash_api { ... }`, reading `external_controller` and `secret` (`key: value` or `key = value`, optional quotes).
  - Address handling for `external_controller`:
    - `host:port` (e.g. `127.0.0.1:9090`): validate port `1..=65535`; if `!presence.api_port`, set `cfg.api.port`. If `!presence.api_host` and `host` is non-empty and not `0.0.0.0`, validate `< 64` chars and IPv4 and set `cfg.api.host`. (If `host` is `0.0.0.0` or empty as in `:9090`, keep loopback `127.0.0.1` so `atpd` connects to loopback rather than `0.0.0.0`.)
    - Bracketed IPv6 like `[::1]:9090`: current `atpd` `validator::config_validate_values` strictly requires IPv4 `API_HOST`; if `external_controller` is IPv6 without `API_HOST` override, return `ConfigError::Validation` with a clear message (builder leaves IPv4 validation invariant intact).
  - Secret handling: if non-empty and `!presence.api_secret`, validate `< 128` chars and set `cfg.api.secret`.
  - Read/UTF-8 errors on an existing `config.dae` return `ConfigError`; malformed/absent `clash_api` block leaves defaults intact (`config_validate_values` still runs).

### 5.2 Supervisor, Preflight & Process Lifecycle (`src/supervisor/`, `src/main.rs`, `src/app.rs`)

- **Core Paths (`Supervisor::new`)**:
  - `SingBox`: `bin/sing-box`, `config.json`, `sing-box.log`, `<run_dir>/sing-box.pid`.
  - `Honk`: `bin/honk-core`, `config.dae`, `honk.log`, `<run_dir>/honk.pid`.
- **Command-Line Args (`build_service_args`)**:
  - `SingBox`: unchanged (`<bin> run -D <work_dir> -c <conf_path> <SERVICE_ARGS>`).
  - `Honk`: `<bin> -c <conf_path> <SERVICE_ARGS>` (omitting `-c <conf_path>` if `SERVICE_ARGS` already contains `-c` or `--config`, including `--config=...`). No `run` subcommand and no `-D` flag (`honk-core` runs directly with `-c`; `cmd.current_dir(work_dir)` is still set as working directory).
- **Preflight & Config Validation (`service_validate_config`, `preflight_startup`)**:
  - `SingBox`: unchanged (`sing-box check ...`).
  - `Honk`: `honk-core` has no dry-run config validator subcommand. Verify:
    1. `bin_path` exists, is a regular file (or symlink to regular file), and has executable permission (`rustix::fs::access(..., Access::EXEC_OK)` or POSIX `X_OK`).
    2. Resolved config path (custom `-c`/`--config` from `SERVICE_ARGS` if present, else `conf_path`) exists, is a regular file, is non-empty, and is valid UTF-8.
  - Print `"Checking honk configuration..."` / `"honk configuration check: PASS"` (or `FAIL`).
- **Process Identity Check (`validate_process`)**:
  - Check `/proc/<pid>/exe` basename matches `bin_path` basename (`honk-core` or `sing-box`), and `/proc/<pid>/comm` fallback matches the expected binary name (`"honk-core"` or `"sing-box"`).
- **Dynamic Core Labels**:
  - Replace hardcoded `"sing-box"` strings in `app.rs` and `supervisor/{mod,process}.rs` logs with `self.core.display_name()` (`"sing-box"` | `"honk"`).

### 5.3 Clash HTTP/1.1 API Client & `nativeapi` Facade (`src/nativeapi/`)

- Keep existing `client.rs` + `proto.rs` (`sing-box` gRPC-Web) unchanged.
- Add `clash.rs` (`ClashClient`): blocking HTTP/1.1 over `std::net::TcpStream` with connect/read/write timeouts, `Host: <host>:<port>`, optional `Authorization: Bearer <secret>`, `Connection: close`.
  - Response parser handles HTTP status code (`200`/`204` success; `401` or non-2xx mapped to `ClientError`), `Content-Length`, `Transfer-Encoding: chunked`, and EOF framing, bounded to a safe response limit (e.g. 1 MiB) so an unexpected large payload cannot OOM.
  - Methods matching `Client` surface:
    - `health_check()` / `get_version()`: `GET /version` -> extracts JSON `"version"` string (e.g. `"honk 0.x.y"`). Used for `api_ready()` so readiness confirms HTTP response + valid auth secret.
    - `get_status()`: `GET /connections` -> parses JSON:
      - `downloadTotal` -> `downlink_total` (`i64`)
      - `uploadTotal` -> `uplink_total` (`i64`)
      - `connections` array length -> `connections_out` (`i32`, clamped)
      - `memory` -> `memory` (`u64`, optional)
      - `traffic_available = true`, `goroutines = -1` (Rust engine has no Go goroutines).
    - `get_clash_mode_status()`: `GET /configs` -> extracts `"mode"` (`current_mode`) and `"mode-list"` array (defaulting to `["Rule", "Global", "Direct"]` if omitted).
    - `set_clash_mode(mode)`: `PATCH /configs` with `Content-Type: application/json` body `{"mode":"<mode>"}`.
- Wrap `SingBox(Client)` and `Honk(ClashClient)` in a unified `ApiClient` enum used by `ApiHandle` and `ApiProbes`.
- **VPN Auto-Mode Unsupported-Mode Guard**:
  - `honk` supports `Rule`, `Global`, and `Direct` (not `"Google VPN"`). In `worker_loop` / `apply_vpn_mode`, distinguish transient API error (keep `pending_vpn` to retry) from `unsupported_mode` (when `get_clash_mode_status` succeeded, log warning once and clear `pending_vpn` instead of retrying and spamming `atp.log` every 1s).

### 5.4 IPv6 Leak Guard (`src/netlink/leak_guard.rs`, `src/app.rs`)

- When `ResolvedCore::Honk` is active:
  - Skip `apply_ipv6_leak_guard_from_config_file` and `reconcile_ipv6_leak_guard` in `app.rs` (since `config.dae` is not `config.json` and `honk` manages its own eBPF/daens datapath).
  - Keep `cleanup_ipv6_leak_guard()` on shutdown/teardown safe (idempotent no-op if no rules exist) or skip if `Honk`.

### 5.5 Status & UI (`src/status.rs`, `src/ui/dashboard.rs`)

- Keep `StatusSnapshot` / `NativeApiSnapshot` struct layout minimal and compatible with existing tests and IPC.
- In `status.rs`: use core-specific default API port fallback (`9090` for `Honk`, `9080` for `SingBox`) if `cfg.api.port <= 0`.
- In `ui/dashboard.rs`:
  - `Goroutines`: render `"N/A"` when `snapshot.native_api.status.goroutines < 0` (currently `0` is rendered as `"0"` or positive; rendering `< 0` as `"N/A"` cleanly handles `honk` without changing `sing-box`).
  - `API Engine` row: render `"Clash API (Port ...)"` for `Honk` and `"Native API (Port ...)"` for `SingBox` (pass core type or label via `StatusSnapshot`).

## 6. What's Left to the Builder

- Exact struct/enum/module names (`clash.rs` vs `clash_client.rs`, `CoreType`/`ResolvedCore` placement).
- Exact unit test fixtures (fake HTTP Clash server in `nativeapi/tests.rs`, `.dae` parser edge-case tests in `config/tests.rs`, `honk` args/preflight tests in `supervisor/tests.rs`).
- Documentation updates in `README.md` (`CORE_TYPE`, `honk-core`, `config.dae`) if appropriate.
