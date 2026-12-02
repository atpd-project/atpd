# Honk Core Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable `atpd` to configure, launch, supervise, health-check, and render status for `honk` (`honk-core` + `config.dae`) alongside existing `sing-box` support.

**Architecture:** Add `CORE_TYPE` (`auto` | `sing-box` | `honk`) and a lightweight `.dae` `experimental.clash_api` extractor to `src/config/`, branch `Supervisor` process arguments/preflight/PID validation by `ResolvedCore`, add a zero-dependency blocking HTTP/1.1 `ClashClient` behind a unified `ApiClient` in `src/nativeapi/`, and guard `leak_guard` and `status`/`ui` for `honk`.

**Tech Stack:** Rust (2021 edition), `std::net::TcpStream`, `serde_json`, `rustix`, `libc` (zero new Cargo dependencies).

**Spec:** `docs/superpowers/specs/2026-12-02-honk-support-design.md`

## Global Constraints

- Zero new crates in `Cargo.toml`; release profile stays `opt-level = "z"`, `lto = "fat"`, `panic = "abort"`.
- Never use `print!`/`println!`/`eprintln!` in `src/reactor`, `src/netlink`, or `src/supervisor` (non-test files); never call `bpf(2)`.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and `sh -n scripts/*.sh` / `bash -n .github/scripts/*.sh` must pass.
- Existing `sing-box` defaults, CLI arguments, gRPC-Web API, and tests must remain 100% compatible.
- Commits use `TZ=Asia/Tokyo` (`+0900`) and `type(scope): short imperative line` without AI trailers.

## Review Focus

- `.dae` files with `#` or `//` comments and quoted `'...'`/`"..."` strings containing braces or fake `clash_api` text must not confuse `sync_from_honk_dae`. (Pinned in Task 1)
- `external_controller: ':9090'` or `'0.0.0.0:9090'` in `config.dae` must map client host to `127.0.0.1` instead of `0.0.0.0`, while IPv6 literals without `API_HOST` override must fail validation cleanly. (Pinned in Task 1)
- `SERVICE_ARGS` containing `--config /alt.dae` or `--config=/alt.dae` for `honk` must suppress the default `-c <conf_path>` and validate `/alt.dae` during preflight. (Pinned in Task 2)
- `ClashClient` must reject HTTP `401`/5xx responses, parse `Transfer-Encoding: chunked` cleanly, and enforce a 1 MiB response ceiling without panicking. (Pinned in Task 3)
- `VPN_AUTO_MODE=1` with an unsupported `VPN_TARGET_MODE` (e.g. `"Google VPN"`) on `honk` must log once and clear `pending_vpn` instead of retrying every second, and `leak_guard` must skip `config.dae` without error. (Pinned in Task 3 & Task 4)

---

### Task 1: Configuration `CORE_TYPE`, Auto-Detection, and `.dae` `clash_api` Sync

**Files:**
- Modify: `src/config/mod.rs`
- Modify: `src/config/validator.rs`
- Modify: `src/config/atp_conf.rs`
- Test: `src/config/tests.rs`

**Interfaces:**
- Produces:
  - `pub enum CoreType { Auto, SingBox, Honk }` (in `crate::config`)
  - `pub enum ResolvedCore { SingBox, Honk }` with `pub fn display_name(&self) -> &'static str`, `pub fn bin_name(&self) -> &'static str`, `pub fn default_api_port(&self) -> i32`
  - `CoreConfig.core_type: CoreType`
  - `Config::resolved_core(&self) -> ResolvedCore`
  - `pub const DEFAULT_HONK_API_PORT: i32 = 9090;`

- [ ] **Step 1: Write failing config tests in `src/config/tests.rs`**

Add unit tests covering:
1. `test_core_type_parsing_and_reload`: `CORE_TYPE=honk`, `CORE_TYPE=sing-box`, `CORE_TYPE=AUTO` (case-insensitive) parse cleanly; `CORE_TYPE=invalid` and `CORE_TYPE=` fail; `classify_reload` marks `core_type` change as `REQUIRES_RESTART` with `"CORE_TYPE"`.
2. `test_core_auto_detection`: with `CORE_TYPE=auto`, empty dir -> `SingBox`; `bin/honk-core` + `config.dae` -> `Honk`; `bin/honk-core` + `bin/sing-box` + `config.json` -> `SingBox`; `config.dae` alone (no `sing-box`/`config.json`) -> `Honk`; explicit `CORE_TYPE=honk` overrides even if `bin/sing-box` exists.
3. `test_honk_dae_sync_and_comments`: `config.dae` with `# comment` and `// comment { clash_api { external_controller: '1.2.3.4:9999' } }`, quoted strings containing `}`, and real `experimental { clash_api { external_controller: '127.0.0.1:9190' secret: "honk-sec" } }` populates `api.host = "127.0.0.1"`, `api.port = 9190`, `api.secret = "honk-sec"`, and `atp.conf` overrides win.
4. `test_honk_dae_wildcard_and_ipv6`: `external_controller: ':9095'` and `'0.0.0.0:9095'` keep `cfg.api.host == "127.0.0.1"` and set `cfg.api.port == 9095`; `external_controller: '[::1]:9090'` without `API_HOST` returns `Err`; `config.dae` without `clash_api` defaults `cfg.api.port == 9090`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib config::tests`
Expected: FAIL (compile error: `CoreType`, `ResolvedCore`, `resolved_core` not defined).

- [ ] **Step 3: Implement `CoreType`, `ResolvedCore`, `CORE_TYPE` schema/parser, and `sync_from_honk_dae`**

- In `src/config/mod.rs`:
  - Define `CoreType` (`Default` -> `Auto`) and `ResolvedCore` (`SingBox`, `Honk`) with `display_name()`, `bin_name()`, `default_api_port()`.
  - Add `pub core_type: CoreType` to `CoreConfig` (default `CoreType::Auto`).
  - Implement `Config::resolved_core(&self) -> ResolvedCore` matching the spec's exact precedence (`bin/honk-core` + (`config.dae` || `!bin/sing-box`), or `config.dae` && `!bin/sing-box` && `!config.json`).
  - Update `Config::load` and `Config::prepare_reload`: resolve core after `apply_run_dir_defaults`; if `ResolvedCore::Honk`, set `cfg.api.port = DEFAULT_HONK_API_PORT` when `!presence.api_port` before running `sync_from_honk_dae(&mut cfg, &presence)?;`, else run `sync_from_singbox_json(&mut cfg, &presence)?`.
  - Implement `sync_from_honk_dae`: read `<data_dir>/config.dae` if present; scan tokens handling `'...'`/`"..."` strings (with `\` escapes in double quotes) and `#`/`//` line comments; find top-level `experimental { ... }` -> nested `clash_api { ... }`, extract `external_controller` and `secret` (`:` or `=`), validate port `1..=65535`, map `""`/`0.0.0.0` host to keep `127.0.0.1`, reject `[::1]` unless `presence.api_host`.
  - Update `classify_reload` to emit `REQUIRES_RESTART` `"CORE_TYPE"` when `current.core.core_type != candidate.core.core_type`.
- In `src/config/validator.rs`: add `CORE_TYPE` (`ConfigValueType::String`, `allow_empty: false`) to `CONFIG_SCHEMA`.
- In `src/config/atp_conf.rs`: parse `"CORE_TYPE"` (`"auto"`, `"sing-box"`, `"honk"`, ASCII case-insensitive).

- [ ] **Step 4: Run config tests to verify pass**

Run: `cargo test --lib config::tests`
Expected: PASS (all existing and new config tests pass).

- [ ] **Step 5: Commit**

```bash
TZ=Asia/Tokyo git add src/config/mod.rs src/config/validator.rs src/config/atp_conf.rs src/config/tests.rs
TZ=Asia/Tokyo git commit -m "feat(config): add CORE_TYPE selection and honk config.dae clash_api sync"
```

---

### Task 2: Supervisor `honk-core` Launch, Preflight Validation, and Process Identity

**Files:**
- Modify: `src/supervisor/mod.rs`
- Modify: `src/supervisor/process.rs`
- Modify: `src/main.rs`
- Test: `src/supervisor/tests.rs`

**Interfaces:**
- Consumes: `crate::config::{Config, ResolvedCore}` from Task 1
- Produces:
  - `Supervisor.core: ResolvedCore`
  - `process::build_service_args_for_core(core: ResolvedCore, bin_path: &str, work_dir: &str, conf_path: &str, service_args: &str) -> Result<Vec<String>, SupervisorError>`
  - `process::service_validate_config_for_core(core: ResolvedCore, bin_path: &str, work_dir: &str, conf_path: &str, service_args: &str) -> Result<(), SupervisorError>`
  - `process::service_spawn_for_core(...)` (or `Supervisor` passing `self.core`)
  - Keep `build_service_args` / `service_validate_config` / `service_spawn` delegating to `ResolvedCore::SingBox` so existing callers/tests stay untouched.

- [ ] **Step 1: Write failing supervisor tests in `src/supervisor/tests.rs`**

Add unit tests covering:
1. `test_supervisor_new_honk_paths`: with `CORE_TYPE=honk`, `Supervisor::new` sets `core == ResolvedCore::Honk`, `bin_path == "<data_dir>/bin/honk-core"`, `conf_path == "<data_dir>/config.dae"`, `log_path == "<data_dir>/honk.log"`, `pid_path == "<data_dir>/run/honk.pid"`.
2. `test_honk_service_args`: `build_service_args_for_core(ResolvedCore::Honk, "/bin/honk-core", "/work", "/work/config.dae", "")` produces `["/bin/honk-core", "-c", "/work/config.dae"]` (no `run`, no `-D`); with `SERVICE_ARGS="--disable-timestamp --config /alt.dae"` produces `["/bin/honk-core", "--disable-timestamp", "--config", "/alt.dae"]`; with `SERVICE_ARGS="--config=/alt.dae"` omits default `-c /work/config.dae`.
3. `test_honk_validate_config_preflight`: executable fake `bin/honk-core` + valid `config.dae` -> `Ok(())`; non-executable `bin/honk-core` -> `Err`; missing/empty/invalid-UTF-8 `config.dae` -> `Err`; custom `--config=/custom.dae` in `SERVICE_ARGS` validates `/custom.dae` instead of missing `config.dae`.
4. `test_honk_spawn_and_validate_process`: spawn fake executable `honk-core` script, verify `validate_process` succeeds and PID file `<run_dir>/honk.pid` is written and cleaned on stop.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib supervisor::tests`
Expected: FAIL (missing `core` field and `*_for_core` functions).

- [ ] **Step 3: Implement `ResolvedCore` support in `supervisor` and `main.rs`**

- In `src/supervisor/process.rs`:
  - Add `service_args_custom_config_path(value: &str) -> Result<Option<String>, SupervisorError>` recognizing `-c <path>`, `-C <path>`, `--config <path>`, and `--config=<path>` (still rejecting `'`, `"`, `\` shell quoting).
  - Add `build_service_args_for_core`: `SingBox` delegates to existing args (`run -D ... -c ...`); `Honk` emits `[bin_path]`, optional `-c conf_path` if no custom config flag in `service_args`, then tokens from `service_args` (capped at 28 args).
  - Add `service_validate_config_for_core`: `SingBox` runs `<bin> check ...`; `Honk` checks `bin_path` is a file & executable (`rustix::fs::access(bin_path, rustix::fs::Access::EXEC_OK)`), resolves effective config path (custom from `service_args` or `conf_path`), and checks it is a regular file, non-empty, and valid UTF-8.
  - Add `service_spawn_for_core` using `build_service_args_for_core` and `core.display_name()` in log messages.
  - Update `validate_process`: check `/proc/<pid>/comm` against `bin_name` (truncated to 15 bytes if longer) or `"sing-box"` alongside `/proc/<pid>/exe`.
- In `src/supervisor/mod.rs`:
  - Add `pub core: ResolvedCore` to `Supervisor`.
  - In `Supervisor::new(cfg)`: select `bin/honk-core`, `config.dae`, `honk.log`, `honk.pid` when `cfg.resolved_core() == ResolvedCore::Honk`.
  - Route `validate_config` and `spawn_process` to `*_for_core(self.core, ...)` and use `self.core.display_name()` in log lines (`"Service: stopping {} (PID: {})"`, etc.).
- In `src/main.rs`:
  - Update `preflight_startup` messages to print `supervisor.core.display_name()` (`"Checking honk configuration..."` / `"honk configuration check: PASS"`).

- [ ] **Step 4: Run supervisor tests to verify pass**

Run: `cargo test --lib supervisor::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
TZ=Asia/Tokyo git add src/supervisor/mod.rs src/supervisor/process.rs src/supervisor/tests.rs src/main.rs
TZ=Asia/Tokyo git commit -m "feat(supervisor): launch, validate, and supervise honk-core processes"
```

---

### Task 3: Clash HTTP/1.1 API Client and Unified `ApiClient` Facade

**Files:**
- Create: `src/nativeapi/clash.rs`
- Modify: `src/nativeapi/mod.rs`
- Test: `src/nativeapi/tests.rs`

**Interfaces:**
- Consumes: `crate::config::{Config, ResolvedCore}` from Task 1; `crate::nativeapi::client::{Client, ClientError, DEFAULT_API_HOST, DEFAULT_API_TIMEOUT_SEC}` and `crate::nativeapi::status::{SingboxClashModeStatus, SingboxStatus}`
- Produces:
  - `pub struct ClashClient` in `crate::nativeapi::clash` with `new`, `from_config`, `health_check`, `get_status`, `get_version`, `get_clash_mode_status`, `get_clash_mode`, `set_clash_mode`
  - `pub enum ApiClient { SingBox(Client), Honk(ClashClient) }` in `crate::nativeapi` with `from_config(cfg: &Config) -> Result<Self, ClientError>`
  - `ApiHandle::new` and `ApiProbes::new` use `ApiClient::from_config(api.config())`

- [ ] **Step 1: Write failing `ClashClient` & `ApiClient` tests in `src/nativeapi/tests.rs`**

Add unit tests with an in-process fake HTTP/1.1 `TcpListener` server (`FakeClashServer`) covering:
1. `test_clash_client_version_status_and_auth`:
   - `GET /version` returns `{"version":"honk 0.2.0","premium":true,"meta":true}` -> `get_version()` returns `"honk 0.2.0"`; verifies `Authorization: Bearer <secret>` header is sent when `secret` is non-empty.
   - `GET /connections` returns `{"downloadTotal":1234,"uploadTotal":567,"connections":[{},{}],"memory":4096}` -> `get_status()` sets `downlink_total == 1234`, `uplink_total == 567`, `connections_out == 2`, `memory == 4096`, `traffic_available == true`, `goroutines == -1`.
   - `GET /configs` returns `{"mode":"Rule","mode-list":["Rule","Global","Direct"]}` -> `get_clash_mode_status()` parses `current_mode == "Rule"` and 3 modes.
   - `PATCH /configs` receives `{"mode":"Direct"}` with `204 No Content` -> `set_clash_mode("Direct")` returns `Ok(())`.
2. `test_clash_client_error_and_chunked_bounds`:
   - `401 Unauthorized` returns `Err`.
   - `Transfer-Encoding: chunked` body on `GET /version` decodes properly.
   - Response exceeding 1 MiB ceiling returns `Err` cleanly.
3. `test_honk_vpn_unsupported_mode_does_not_retry_forever`:
   - Configure `CORE_TYPE=honk`, `VPN_AUTO_MODE=1`, `VPN_TARGET_MODE="Google VPN"`, fake Clash server returning `mode-list: ["Rule","Global","Direct"]`. Trigger `VpnState::Ready`, verify `GET /configs` is called once (not repeated every 1s) and `PATCH /configs` is NOT called.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib nativeapi::tests`
Expected: FAIL (`clash` module / `ClashClient` / `ApiClient` not defined).

- [ ] **Step 3: Implement `src/nativeapi/clash.rs` and update `src/nativeapi/mod.rs`**

- Create `src/nativeapi/clash.rs`:
  - `ClashClient` storing `host: String`, `port: u16`, `secret: String`, `timeout: Duration` (validating IPv4 via `Ipv4Addr::parse`, port fallback `9090`).
  - Blocking HTTP/1.1 request helper (`request(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), ClientError>`):
    - Sends `Host`, `User-Agent: ATPd-Clash/1.0`, `Accept: application/json`, optional `Authorization: Bearer <secret>`, optional `Content-Type: application/json` + `Content-Length`, `Connection: close`.
    - Reads response bounded to `MAX_CLASH_RESPONSE_BYTES = 1024 * 1024`; parses status line, headers (`Content-Length`, `Transfer-Encoding: chunked`), and decodes chunked body if needed.
    - Non-2xx status returns `Err(ClientError::Io(Error::other(...)))` or `ClientError::Proto(...)`.
  - Implement `health_check()` (calls `get_version().map(|_| ())`), `get_version()`, `get_status()`, `get_clash_mode_status()`, `get_clash_mode()`, `set_clash_mode(mode)`.
- Update `src/nativeapi/mod.rs`:
  - Add `pub mod clash;` and `pub use clash::ClashClient;`.
  - Add `pub enum ApiClient { SingBox(Client), Honk(ClashClient) }` delegating `from_config(cfg)`, `get_status`, `get_version`, `get_clash_mode_status`, `set_clash_mode`.
  - Update `ApiHandle::new`, `spawn_worker`, `worker_loop`, `refresh_candidate`, `apply_vpn_mode`, and `ApiProbes` to use `ApiClient` (keep `new_with_client(config, client: Client, waker)` and `from_client(client: Client, ...)` intact or add `*_with_api_client` so existing `sing-box` tests keep compiling unchanged).
  - In `apply_vpn_mode`, return an enum (`VpnSyncResult::{Applied, RetryLater, UnsupportedMode}`) so `UnsupportedMode` logs once and clears `pending_vpn` instead of retrying every 1s.
  - Note in `ApiProbes::api_ready`: for `Honk`, call `get_version().is_ok()` (or `get_status().is_ok()`; `GET /version` is lightweight and verifies auth).

- [ ] **Step 4: Run nativeapi tests to verify pass**

Run: `cargo test --lib nativeapi::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
TZ=Asia/Tokyo git add src/nativeapi/clash.rs src/nativeapi/mod.rs src/nativeapi/tests.rs
TZ=Asia/Tokyo git commit -m "feat(nativeapi): add Clash HTTP/1.1 client for honk telemetry and mode control"
```

---

### Task 4: IPv6 Leak Guard Guardrail, App Wiring, Status/UI & Docs

**Files:**
- Modify: `src/app.rs`
- Modify: `src/netlink/leak_guard.rs`
- Modify: `src/status.rs`
- Modify: `src/ui/dashboard.rs`
- Modify: `README.md`
- Test: `src/netlink/tests.rs` (or `src/netlink/leak_guard.rs` tests), `src/status.rs`, `src/ui/mod.rs` / `src/ui/dashboard.rs`

**Interfaces:**
- Consumes: `Config::resolved_core()`, `ResolvedCore` from Task 1; `Supervisor.core` from Task 2
- Produces:
  - `StatusSnapshot.core_type: ResolvedCore` (or `is_honk: bool` — use `ResolvedCore` with `Default::default() == SingBox` so existing `StatusSnapshot::default()` tests stay unchanged)

- [ ] **Step 1: Write failing tests for `leak_guard`, `status`, and `ui/dashboard`**

1. In `src/netlink/leak_guard.rs` tests: verify `apply_ipv6_leak_guard_for_core(ResolvedCore::Honk, "/nonexistent/config.dae")` and `reconcile_ipv6_leak_guard_for_core(ResolvedCore::Honk, "/nonexistent/config.dae")` return `Ok(())` without trying to parse JSON.
2. In `src/status.rs` tests: verify `collect` with `CORE_TYPE=honk` sets `snapshot.core_type == ResolvedCore::Honk` and `snapshot.api_port == 9090`.
3. In `src/ui/dashboard.rs` tests: verify `status_render_to_string` for `ResolvedCore::Honk` with `goroutines == -1` renders `"Clash API (Port 9090)"` and `"N/A"` for `Goroutines` (while `SingBox` keeps `"Native API (Port 9080)"`).

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --lib netlink::leak_guard::tests status::tests ui::`
Expected: FAIL (`apply_ipv6_leak_guard_for_core` / `core_type` field not defined).

- [ ] **Step 3: Wire `leak_guard`, `app.rs`, `status.rs`, `ui/dashboard.rs`, and `README.md`**

- In `src/netlink/leak_guard.rs`: add `apply_ipv6_leak_guard_for_core(core: ResolvedCore, conf_path: &str) -> io::Result<()>` and `reconcile_ipv6_leak_guard_for_core(core: ResolvedCore, conf_path: &str) -> io::Result<()>`, returning `Ok(())` immediately for `ResolvedCore::Honk` and delegating `SingBox` to the existing JSON functions.
- In `src/app.rs`:
  - Replace direct `apply_ipv6_leak_guard_from_config_file` / `reconcile_ipv6_leak_guard` calls with `*_for_core(self.supervisor.core, &self.supervisor.conf_path)` (and skip `cleanup_ipv6_leak_guard` in `teardown` when `self.supervisor.core == ResolvedCore::Honk`).
  - Update log strings `"sing-box failed to reach READY"` and `"ATPD control plane active; sing-box owns the ebpf-in datapath"` to reflect `self.supervisor.core.display_name()`.
- In `src/status.rs`:
  - Add `pub core_type: crate::config::ResolvedCore` to `StatusSnapshot` (with `Default` -> `ResolvedCore::SingBox`).
  - Populate `out.core_type = cfg.resolved_core()` and use `out.core_type.default_api_port()` as fallback when `cfg.api.port <= 0`.
- In `src/ui/dashboard.rs`:
  - Render `Goroutines` as `"N/A"` when `!snapshot.native_api.valid || snapshot.native_api.status.goroutines < 0`.
  - Render `API Engine` as `"Clash API (Port ...)"` when `snapshot.core_type == ResolvedCore::Honk`, else `"Native API (Port ...)"`.
- In `README.md`: briefly document `CORE_TYPE` (`auto` | `sing-box` | `honk`), `bin/honk-core`, and `config.dae` in the Configuration Reference section.

- [ ] **Step 4: Run targeted tests to verify pass**

Run: `cargo test --lib netlink::leak_guard::tests status::tests ui::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
TZ=Asia/Tokyo git add src/app.rs src/netlink/leak_guard.rs src/status.rs src/ui/dashboard.rs README.md
TZ=Asia/Tokyo git commit -m "feat(core): wire honk core into app lifecycle, leak guard, status UI, and docs"
```

---

### Task 5: Full Verification, Formatting, Clippy, and Android Cross-Compile Check

**Files:**
- Verify entire repository (`/home/ezhang/atpd`)

- [ ] **Step 1: Run formatting and CI architecture invariants**

Run:
```bash
cargo fmt --check
! grep -rnE '\be?print(ln)?!' src/reactor src/netlink src/supervisor --include='*.rs' --exclude='tests.rs'
! grep -rnE 'SYS_bpf|libc::bpf\b' src
sh -n scripts/*.sh && bash -n .github/scripts/*.sh
```
Expected: All exit 0.

- [ ] **Step 2: Run clippy and full test suite**

Run:
```bash
cargo clippy --all-targets -- -D warnings
cargo test
```
Expected: 0 warnings, all tests PASS.

- [ ] **Step 3: Verify Android arm64 target build (if toolchain installed)**

Run:
```bash
rustup target list --installed | grep -q aarch64-linux-android && cargo check --target aarch64-linux-android || cargo build --release
```
Expected: Clean build/check with 0 errors.

- [ ] **Step 4: Review git log and working tree**

Run:
```bash
git log main..HEAD --format="%h %ai %s"
git status --short
```
Expected: All commits carry `+0900` dates, `type(scope): ...` subjects, no stray trailers or uncommitted source changes.
