//! sing-box Native API client, telemetry dispatcher, and supervisor probe integration.
//!
//! Mirrors `src/singbox_api.c`, `include/singbox_api.h`, `src/api.c`, and `include/api.h`.

pub mod clash;
pub mod client;
pub mod honk_native;
pub mod proto;
pub mod status;

#[cfg(test)]
mod tests;

pub use clash::ClashClient;
pub use client::{Client, ClientError};
pub use honk_native::HonkNativeClient;
pub use status::{ApiSnapshot, SingboxClashModeStatus, SingboxStatus};

use crate::config::{Config, HonkApiKind, ResolvedCore};
use crate::context::{VpnChange, VpnState};
use crate::reactor::Waker;
use std::io;
use std::time::Duration;

pub const API_REFRESH_INTERVAL_MS: u64 = 1000;
pub const API_REFRESH_RPC_COUNT: u64 = 3;
pub const API_VPN_RPC_COUNT: u64 = 2;
pub const API_REFRESH_RPC_BUDGET_MS: u64 = 2000;
pub const API_SNAPSHOT_STALE_MARGIN_MS: u64 = 1000;

pub const API_SNAPSHOT_STALE_MS: u64 = API_REFRESH_INTERVAL_MS
    + (API_REFRESH_RPC_COUNT + API_VPN_RPC_COUNT) * API_REFRESH_RPC_BUDGET_MS
    + API_SNAPSHOT_STALE_MARGIN_MS;

#[derive(Debug, Clone, Default)]
struct ApiSnapshotCandidate {
    valid: bool,
    version_valid: bool,
    clash_mode_valid: bool,
    status: SingboxStatus,
    version: String,
    clash_mode: String,
    clash_modes: Vec<String>,
    default_mode: Option<String>,
}

#[derive(Debug, Clone)]
enum WorkerRequest {
    Vpn(VpnRequest),
    Shutdown,
}

#[derive(Debug, Clone)]
struct VpnRequest {
    state: VpnState,
    target_mode: String,
    fallback_mode: String,
}

#[derive(Debug, Clone)]
pub enum ApiClient {
    SingBox(Client),
    Honk(ClashClient),
    HonkNative(HonkNativeClient),
}

impl ApiClient {
    pub fn from_config_with_timeout(cfg: &Config, timeout: Duration) -> Result<Self, ClientError> {
        let port = if cfg.api.port > 0 {
            cfg.api.port as u16
        } else {
            match cfg.resolved_core() {
                ResolvedCore::SingBox => ResolvedCore::SingBox.default_api_port() as u16,
                ResolvedCore::Honk => cfg.honk_api_kind().default_port() as u16,
            }
        };
        match cfg.resolved_core() {
            ResolvedCore::SingBox => Ok(Self::SingBox(Client::new(
                &cfg.api.host,
                port,
                &cfg.api.secret,
                timeout,
            )?)),
            ResolvedCore::Honk => match cfg.honk_api_kind() {
                HonkApiKind::Native => Ok(Self::HonkNative(HonkNativeClient::new(
                    &cfg.api.host,
                    port,
                    &cfg.api.secret,
                    timeout,
                )?)),
                HonkApiKind::Clash => Ok(Self::Honk(ClashClient::new(
                    &cfg.api.host,
                    port,
                    &cfg.api.secret,
                    timeout,
                )?)),
            },
        }
    }

    pub fn from_config(cfg: &Config) -> Result<Self, ClientError> {
        Self::from_config_with_timeout(cfg, Duration::from_secs(client::DEFAULT_API_TIMEOUT_SEC))
    }

    pub fn api_ready(&self) -> bool {
        match self {
            ApiClient::SingBox(c) => c.get_status().is_ok(),
            ApiClient::Honk(c) => c.health_check().is_ok(),
            ApiClient::HonkNative(c) => c.health_check().is_ok(),
        }
    }

    pub fn get_status(&self) -> Result<SingboxStatus, ClientError> {
        match self {
            ApiClient::SingBox(c) => c.get_status(),
            ApiClient::Honk(c) => c.get_status(),
            ApiClient::HonkNative(c) => c.get_status(),
        }
    }

    pub fn get_version(&self) -> Result<String, ClientError> {
        match self {
            ApiClient::SingBox(c) => c.get_version(),
            ApiClient::Honk(c) => c.get_version(),
            ApiClient::HonkNative(c) => c.get_version(),
        }
    }

    pub fn get_clash_mode_status(&self) -> Result<SingboxClashModeStatus, ClientError> {
        match self {
            ApiClient::SingBox(c) => c.get_clash_mode_status(),
            ApiClient::Honk(c) => c.get_clash_mode_status(),
            ApiClient::HonkNative(c) => c.get_clash_mode_status(),
        }
    }

    pub fn set_clash_mode(&self, mode: &str) -> Result<(), ClientError> {
        match self {
            ApiClient::SingBox(c) => c.set_clash_mode(mode),
            ApiClient::Honk(c) => c.set_clash_mode(mode),
            ApiClient::HonkNative(c) => c.set_clash_mode(mode),
        }
    }
}

/// Dispatcher and controller handle owned by the reactor thread.
/// Mirrors `api_ctx_t` from `src/api.c`.
pub struct ApiHandle {
    rx: std::sync::mpsc::Receiver<ApiSnapshotCandidate>,
    tx: std::sync::mpsc::Sender<WorkerRequest>,
    config: Config,
    snapshot: ApiSnapshot,
    default_mode: Option<String>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl ApiHandle {
    /// Initialize API controller and spawn the dedicated network refresh worker thread.
    /// Signals are blocked around the spawn so the worker does not intercept reactor signals.
    pub fn new(config: &Config, waker: Waker) -> io::Result<Self> {
        let client = ApiClient::from_config(config)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        Self::new_with_api_client(config, client, waker)
    }

    /// Initialize API controller with an explicit sing-box `Client` instance.
    #[allow(dead_code)]
    pub fn new_with_client(config: &Config, client: Client, waker: Waker) -> io::Result<Self> {
        Self::new_with_api_client(config, ApiClient::SingBox(client), waker)
    }

    /// Initialize API controller with an explicit `ApiClient` instance.
    pub fn new_with_api_client(
        config: &Config,
        client: ApiClient,
        waker: Waker,
    ) -> io::Result<Self> {
        let (tx_candidate, rx_candidate) = std::sync::mpsc::channel();
        let (tx_request, rx_request) = std::sync::mpsc::channel();

        let worker_handle = spawn_worker(rx_request, tx_candidate, waker.clone(), client)?;

        Ok(Self {
            rx: rx_candidate,
            tx: tx_request,
            config: config.clone(),
            snapshot: ApiSnapshot::default(),
            default_mode: None,
            worker: Some(worker_handle),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Drain incoming telemetry candidates delivered by the refresh worker.
    /// Called on the reactor thread when `Event::Wakeup` is received.
    /// Mirrors `api_result_cb` from `src/api.c`.
    pub fn on_wakeup(&mut self) {
        let mut latest = None;
        while let Ok(candidate) = self.rx.try_recv() {
            latest = Some(candidate);
        }

        if let Some(candidate) = latest {
            self.snapshot.generation = self.snapshot.generation.wrapping_add(1);
            self.snapshot.updated_at_ms = crate::reactor::now_ms();
            self.snapshot.valid = candidate.valid;
            self.snapshot.version_valid = candidate.version_valid;
            self.snapshot.clash_mode_valid = candidate.clash_mode_valid;
            self.snapshot.status = candidate.status;
            self.snapshot.version = candidate.version;
            self.snapshot.clash_mode = candidate.clash_mode;
            self.snapshot.clash_modes = candidate.clash_modes;
            self.default_mode = candidate.default_mode;
        }
    }

    /// Copy-out of the latest telemetry snapshot with bounded staleness check.
    /// No locking is performed on the read path.
    /// Mirrors `api_get_snapshot` from `src/api.c`.
    pub fn snapshot(&self) -> ApiSnapshot {
        let mut out = self.snapshot.clone();
        let now = crate::reactor::now_ms();
        if out.valid
            && (now < out.updated_at_ms
                || now.saturating_sub(out.updated_at_ms) > API_SNAPSHOT_STALE_MS)
        {
            out.valid = false;
            out.version_valid = false;
            out.clash_mode_valid = false;
        }
        out
    }

    /// Receive VPN state transitions from ATPD context and dispatch mode updates.
    /// Mirrors `api_vpn_mode_callback` from `src/api.c`.
    pub fn on_vpn_change(&mut self, change: VpnChange) {
        if !self.config.interface.vpn_auto_mode {
            return;
        }

        let target_state = if change.state == VpnState::Ready {
            VpnState::Ready
        } else if change.state == VpnState::Idle
            || change.state == VpnState::Teardown
            || change.teardown
        {
            VpnState::Idle
        } else {
            return;
        };

        let target_mode = if !self.config.interface.vpn_target_mode.is_empty() {
            self.config.interface.vpn_target_mode.clone()
        } else {
            "Google VPN".to_string()
        };

        let fallback_mode = if !self.config.interface.vpn_fallback_mode.is_empty() {
            self.config.interface.vpn_fallback_mode.clone()
        } else {
            "Rule".to_string()
        };

        let req = VpnRequest {
            state: target_state,
            target_mode,
            fallback_mode,
        };

        let _ = self.tx.send(WorkerRequest::Vpn(req));
    }

    /// Shutdown the refresh worker thread.
    /// Mirrors `api_cleanup` from `src/api.c`.
    pub fn shutdown(&mut self) {
        if let Some(handle) = self.worker.take() {
            let _ = self.tx.send(WorkerRequest::Shutdown);

            // Plain join like api_cleanup: the worker's HTTP calls are bounded by their own timeouts.
            if handle.join().is_err() {
                crate::log_warn!("API worker thread panicked");
            }
        }
    }

    #[cfg(test)]
    pub fn set_snapshot_for_test(&mut self, snap: ApiSnapshot) {
        self.snapshot = snap;
    }
}

impl Drop for ApiHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Small probes struct implementing `crate::supervisor::Probes`.
/// - `api_ready`: runs a status/version probe against the proxy core with 1s timeout.
/// - `api_healthy`: checks snapshot validity and freshness.
pub struct ApiProbes<'a> {
    client: ApiClient,
    api: &'a ApiHandle,
}

impl<'a> ApiProbes<'a> {
    pub fn new(api: &'a ApiHandle) -> Result<Self, ClientError> {
        let client = ApiClient::from_config_with_timeout(api.config(), Duration::from_secs(1))?;
        Ok(Self { client, api })
    }
}

impl<'a> crate::supervisor::Probes for ApiProbes<'a> {
    /// Probe API readiness with 1s timeout.
    fn api_ready(&mut self) -> bool {
        self.client.api_ready()
    }

    /// Check service health against latest published snapshot.
    /// Mirrors `api_get_snapshot` check in `src/service.c`.
    fn api_healthy(&mut self) -> bool {
        self.api.snapshot().valid
    }
}

/// Case-insensitive match against Clash mode list.
/// Mirrors `match_clash_mode` in `src/api.c`.
pub fn match_clash_mode<'a>(status: &'a SingboxClashModeStatus, mode: &str) -> Option<&'a str> {
    if mode.is_empty() {
        return None;
    }
    for m in &status.modes {
        if m.eq_ignore_ascii_case(mode) {
            return Some(m.as_str());
        }
    }
    None
}

/// Check if a Clash mode is supported.
/// Mirrors `is_clash_mode_supported` in `src/api.c`.
pub fn is_clash_mode_supported(status: &SingboxClashModeStatus, mode: &str) -> bool {
    match_clash_mode(status, mode).is_some()
}

fn spawn_worker(
    rx: std::sync::mpsc::Receiver<WorkerRequest>,
    tx: std::sync::mpsc::Sender<ApiSnapshotCandidate>,
    waker: Waker,
    client: ApiClient,
) -> io::Result<std::thread::JoinHandle<()>> {
    let mut all_signals = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: sigfillset fills all_signals to block all signals in worker thread.
    let ret = unsafe { libc::sigfillset(all_signals.as_mut_ptr()) };
    if ret != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: all_signals is initialized by sigfillset.
    let all_signals = unsafe { all_signals.assume_init() };

    let mut prev_signals = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: pthread_sigmask sets thread mask to block all signals and captures previous mask.
    let ret = unsafe {
        libc::pthread_sigmask(libc::SIG_SETMASK, &all_signals, prev_signals.as_mut_ptr())
    };
    if ret != 0 {
        return Err(io::Error::from_raw_os_error(ret));
    }
    // SAFETY: prev_signals is initialized by pthread_sigmask.
    let prev_signals = unsafe { prev_signals.assume_init() };

    let spawn_res = std::thread::Builder::new()
        .name("atpd-api-worker".to_string())
        .spawn(move || {
            worker_loop(rx, tx, waker, client);
        });

    // SAFETY: restoring previous signal mask in current thread immediately after spawn.
    let restore_ret =
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &prev_signals, std::ptr::null_mut()) };

    match spawn_res {
        Ok(handle) => {
            if restore_ret != 0 {
                crate::log_warn!(
                    "Failed to restore reactor thread signal mask after worker spawn: {}",
                    restore_ret
                );
            }
            Ok(handle)
        }
        Err(e) => {
            if restore_ret != 0 {
                crate::log_warn!(
                    "Failed to restore reactor thread signal mask on spawn failure: {}",
                    restore_ret
                );
            }
            Err(e)
        }
    }
}

fn worker_loop(
    rx: std::sync::mpsc::Receiver<WorkerRequest>,
    tx: std::sync::mpsc::Sender<ApiSnapshotCandidate>,
    waker: Waker,
    client: ApiClient,
) {
    let mut default_mode: Option<String> = None;
    let mut pending_vpn: Option<VpnRequest> = None;
    let mut last_err = String::new();

    loop {
        // Drain incoming requests, keeping the latest VPN request
        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerRequest::Shutdown => return,
                WorkerRequest::Vpn(req) => pending_vpn = Some(req),
            }
        }

        // Apply VPN request if pending. Retry only on transient errors, not unsupported modes.
        if let Some(req) = pending_vpn.as_ref() {
            match apply_vpn_mode(&client, &mut default_mode, req) {
                VpnSyncOutcome::Applied | VpnSyncOutcome::UnsupportedMode => {
                    pending_vpn = None;
                }
                VpnSyncOutcome::RetryLater => {}
            }
        }

        // Refresh telemetry candidate
        let mut err = String::new();
        let mut candidate = refresh_candidate(&client, &mut err);
        // Log each distinct failure once so a broken API shows up in atp.log without spam.
        if err != last_err {
            if !err.is_empty() {
                crate::log_warn!("Native API: refresh failed: {}", err);
            }
            last_err = err;
        }
        candidate.default_mode = default_mode.clone();

        // Send candidate to reactor and wake epoll loop
        if tx.send(candidate).is_err() {
            return;
        }
        let _ = waker.wake();

        // Sleep between refreshes with API_REFRESH_INTERVAL_MS, wake immediately on request
        match rx.recv_timeout(Duration::from_millis(API_REFRESH_INTERVAL_MS)) {
            Ok(WorkerRequest::Shutdown) => return,
            Ok(WorkerRequest::Vpn(req)) => pending_vpn = Some(req),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn refresh_candidate(client: &ApiClient, err: &mut String) -> ApiSnapshotCandidate {
    let mut next = ApiSnapshotCandidate::default();
    match client.get_status() {
        Ok(status) => {
            next.valid = true;
            next.status = status;
        }
        Err(e) => {
            *err = format!("SubscribeStatus: {}", e);
            return next;
        }
    }

    match client.get_version() {
        Ok(ver) if !ver.is_empty() => {
            next.version_valid = true;
            next.version = ver;
        }
        Ok(_) => *err = "GetVersion: empty version".to_string(),
        Err(e) => *err = format!("GetVersion: {}", e),
    }

    match client.get_clash_mode_status() {
        Ok(mode_status) if !mode_status.current_mode.is_empty() => {
            next.clash_mode_valid = true;
            next.clash_mode = mode_status.current_mode;
            next.clash_modes = mode_status.modes;
        }
        Ok(_) => *err = "GetClashModeStatus: empty current mode".to_string(),
        Err(e) => *err = format!("GetClashModeStatus: {}", e),
    }
    next
}

enum VpnSyncOutcome {
    Applied,
    RetryLater,
    UnsupportedMode,
}

fn apply_vpn_mode(
    client: &ApiClient,
    default_mode: &mut Option<String>,
    request: &VpnRequest,
) -> VpnSyncOutcome {
    let status = match client.get_clash_mode_status() {
        Ok(s) => s,
        Err(_) => {
            crate::log_warn!("Native API: Clash mode service unavailable during VPN sync");
            return VpnSyncOutcome::RetryLater;
        }
    };

    if request.state == VpnState::Idle {
        let saved = match default_mode.as_ref() {
            Some(m) if !m.is_empty() => m.clone(),
            _ => return VpnSyncOutcome::Applied,
        };

        let mut restore_mode = saved.as_str();
        if !is_clash_mode_supported(&status, restore_mode) {
            if !is_clash_mode_supported(&status, &request.fallback_mode) {
                crate::log_warn!(
                    "Native API: neither saved Clash mode '{}' nor fallback '{}' is available",
                    restore_mode,
                    request.fallback_mode
                );
                *default_mode = None;
                return VpnSyncOutcome::UnsupportedMode;
            }
            restore_mode = &request.fallback_mode;
        }

        if let Some(matched) = match_clash_mode(&status, restore_mode) {
            restore_mode = matched;
        }

        if status.current_mode != restore_mode {
            if let Err(e) = client.set_clash_mode(restore_mode) {
                crate::log_warn!(
                    "Native API: failed to restore Clash mode to {}: {:?}",
                    restore_mode,
                    e
                );
                return VpnSyncOutcome::RetryLater;
            }
        }

        crate::log_info!(
            "Native API: VPN state IDLE restored Clash mode {}",
            restore_mode
        );
        *default_mode = None;
        return VpnSyncOutcome::Applied;
    }

    // State is Ready
    if !is_clash_mode_supported(&status, &request.target_mode) {
        crate::log_warn!(
            "Native API: Target Clash mode '{}' is not present in core mode list",
            request.target_mode
        );
        return VpnSyncOutcome::UnsupportedMode;
    }

    let target_match =
        match_clash_mode(&status, &request.target_mode).unwrap_or(&request.target_mode);

    if default_mode.is_none() {
        if status.current_mode != target_match {
            *default_mode = Some(status.current_mode.clone());
        } else {
            *default_mode = Some(request.fallback_mode.clone());
        }
    }

    if status.current_mode == target_match {
        return VpnSyncOutcome::Applied;
    }

    if let Err(e) = client.set_clash_mode(target_match) {
        crate::log_warn!(
            "Native API: failed to switch Clash mode to {}: {:?}",
            target_match,
            e
        );
        return VpnSyncOutcome::RetryLater;
    }

    crate::log_info!(
        "Native API: VPN state READY selected Clash mode '{}' (restore={})",
        target_match,
        default_mode.as_deref().unwrap_or(&request.fallback_mode)
    );
    VpnSyncOutcome::Applied
}
