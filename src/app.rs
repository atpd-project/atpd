//! ATPD Application Coordinator and Reactor Event Loop.
//!
//! Mirrors `src/atpd_init.c` and daemon event loop from `src/main.c`.

use std::fs;
use std::io;
use std::os::fd::{AsRawFd, IntoRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::cli::{CliOptions, Verbosity};
use crate::config::{Config, ReloadChanges, ResolvedCore};
use crate::context::{AtpdContext, RuntimeState, VpnState};
use crate::ipc::{IpcRequest, IpcServer};
use crate::logger::{self, LogLevel};
use crate::nativeapi::{ApiHandle, ApiProbes};
use crate::netlink::NetlinkWatcher;
use crate::reactor::{Event, Reactor};
use crate::status::StatusSnapshot;
use crate::supervisor::{ServiceState, Supervisor};

pub const TOKEN_ROUTE: u64 = 1;
pub const TOKEN_XFRM: u64 = 2;
pub const TOKEN_IPC_LISTEN: u64 = 3;
pub const TOKEN_IPC_TCP_LISTEN: u64 = 4;
pub const TOKEN_IPC_CLIENT_BASE: u64 = 100;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct StartupNotifyMsg {
    pub status: u8,
    pub pid: libc::pid_t,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PidIdentity {
    pub pid: i32,
    pub starttime: u64,
}

const DEFAULT_KSU_MODULE_PROP: &str = "/data/adb/modules/atp-core-switcher/module.prop";
const KSU_MEM_SYNC_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
struct KsuStateKey {
    core: ResolvedCore,
    state: ServiceState,
    healthy: bool,
    clash_mode: String,
    vpn_iface: String,
}

struct KsuPropSync {
    path: PathBuf,
    last_key: Option<KsuStateKey>,
    last_desc: String,
    last_write: Option<Instant>,
}

impl KsuPropSync {
    fn new() -> Self {
        let path = std::env::var_os("ATPD_KSU_MODULE_PROP")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_KSU_MODULE_PROP));
        Self::with_path(path)
    }

    fn with_path(path: PathBuf) -> Self {
        Self {
            path,
            last_key: None,
            last_desc: String::new(),
            last_write: None,
        }
    }

    fn is_present(&self) -> bool {
        self.path.is_file()
    }

    fn sync_snapshot(&mut self, snap: &StatusSnapshot, now: Instant, force: bool) {
        if !self.is_present() {
            return;
        }
        let clash_mode = if snap.native_api.clash_mode_valid {
            sanitize_prop_field(snap.native_api.clash_mode_str())
        } else {
            String::new()
        };
        let vpn_iface = if snap.vpn.state == VpnState::Ready {
            sanitize_prop_field(snap.vpn.iface_str())
        } else {
            String::new()
        };
        let key = KsuStateKey {
            core: snap.core_type,
            state: snap.singbox_state,
            healthy: snap.singbox_healthy,
            clash_mode,
            vpn_iface,
        };
        let state_changed = self.last_key.as_ref() != Some(&key);
        if !force
            && !state_changed
            && self
                .last_write
                .is_some_and(|t| now.saturating_duration_since(t) < KSU_MEM_SYNC_INTERVAL)
        {
            return;
        }
        let desc = format_ksu_description(snap);
        if desc == self.last_desc && !force {
            self.last_key = Some(key);
            return;
        }
        if write_module_prop_description(&self.path, &desc).is_ok() {
            self.last_key = Some(key);
            self.last_desc = desc;
            self.last_write = Some(now);
        }
    }

    fn sync_stopped(&mut self, core: ResolvedCore) {
        if !self.is_present() {
            return;
        }
        let desc = format!("🔴 STOPPED | {}", core.display_name());
        if write_module_prop_description(&self.path, &desc).is_ok() {
            self.last_key = None;
            self.last_desc = desc;
            self.last_write = Some(Instant::now());
        }
    }
}

fn sanitize_prop_field(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\r' && c != '\n')
        .collect::<String>()
        .trim()
        .to_string()
}

fn format_ksu_description(snap: &StatusSnapshot) -> String {
    let core = snap.core_type.display_name();
    let health = if snap.singbox_healthy {
        "healthy"
    } else {
        match snap.singbox_state {
            ServiceState::Running => "degraded",
            ServiceState::Starting => "starting",
            ServiceState::Stopping => "stopping",
            ServiceState::Stopped => "stopped",
            ServiceState::Failed => "failed",
        }
    };
    let dot = if snap.singbox_healthy {
        "🟢"
    } else if snap.singbox_state == ServiceState::Stopped {
        "🔴"
    } else {
        "🟡"
    };
    let mut parts = vec![format!("{} {} ({})", dot, core, health)];

    if snap.singbox_rss_kb > 0 {
        let mib = (snap.singbox_rss_kb + 512) / 1024;
        parts.push(format!("{} MB", mib));
    }

    let mode = if snap.native_api.clash_mode_valid {
        sanitize_prop_field(snap.native_api.clash_mode_str())
    } else {
        String::new()
    };
    let vpn_iface = if snap.vpn.state == VpnState::Ready {
        sanitize_prop_field(snap.vpn.iface_str())
    } else {
        String::new()
    };

    match (mode.is_empty(), vpn_iface.is_empty()) {
        (false, false) => parts.push(format!("{} ({})", mode, vpn_iface)),
        (false, true) => parts.push(mode),
        (true, false) => parts.push(format!("VPN ({})", vpn_iface)),
        (true, true) => {}
    }

    parts.join(" | ")
}

fn write_module_prop_description(path: &Path, desc: &str) -> io::Result<()> {
    let existing = fs::read_to_string(path)?;
    let mut out = String::with_capacity(existing.len() + desc.len() + 16);
    let mut replaced = false;
    for line in existing.lines() {
        if line.starts_with("description=") {
            out.push_str("description=");
            out.push_str(desc);
            out.push('\n');
            replaced = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !replaced {
        out.push_str("description=");
        out.push_str(desc);
        out.push('\n');
    }
    let tmp = path.with_extension("prop.tmp");
    fs::write(&tmp, out)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub struct App {
    pub config: Config,
    pub config_path: PathBuf,
    pub reactor: Reactor,
    pub context: AtpdContext,
    pub supervisor: Supervisor,
    pub netlink: NetlinkWatcher,
    pub api: ApiHandle,
    pub ipc: IpcServer,
    pub pid_file: PathBuf,
    pub pid_fd: Option<OwnedFd>,
    pub startup_notify_fd: Option<OwnedFd>,
    pub shutdown_requested: bool,
    ksu_prop: KsuPropSync,
}

impl App {
    /// Initialize all daemon components in the exact order required by `atpd_init.c` and `main.c`.
    /// `atp_timezone_init` and all `reactor.watch_signal` calls occur before `ApiHandle::new`
    /// spawns the API worker thread.
    pub fn new(
        opts: &CliOptions,
        config: Config,
        config_path: PathBuf,
        pid_file: PathBuf,
        pid_fd: OwnedFd,
        startup_notify_fd: Option<OwnedFd>,
    ) -> Result<Self, io::Error> {
        // 1. Context initialization & state transition
        let mut context = AtpdContext::new();
        if context.init().is_err() {
            return Err(io::Error::other("Failed to initialize ATPD context"));
        }
        if context
            .runtime_state_transition(RuntimeState::Initializing)
            .is_err()
        {
            return Err(io::Error::other(
                "Failed to transition context to INITIALIZING",
            ));
        }

        // 2. Logger setup
        logger::log_init();
        if !config.core.log_file.is_empty() {
            let log_path = if config.core.log_file.starts_with('/') {
                PathBuf::from(&config.core.log_file)
            } else {
                let data_dir = if !config.core.data_dir.is_empty() {
                    &config.core.data_dir
                } else {
                    "."
                };
                PathBuf::from(data_dir).join(&config.core.log_file)
            };
            if let Some(parent) = log_path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            logger::log_set_file(&log_path);
        }
        let level = match opts.verbosity {
            Verbosity::Verbose => LogLevel::Debug,
            Verbosity::Quiet => LogLevel::Error,
            Verbosity::Default => LogLevel::Info,
        };
        logger::log_set_level(level);
        if opts.no_color {
            logger::log_set_color(false);
        }

        // 3. Reactor creation & signal watchers BEFORE any thread is spawned
        let mut reactor = Reactor::new()?;
        let watched_signals = [
            libc::SIGTERM,
            libc::SIGINT,
            libc::SIGHUP,
            libc::SIGUSR1,
            libc::SIGCHLD,
        ];
        for sig in watched_signals {
            reactor.watch_signal(sig)?;
        }

        // 4. Netlink watcher initialization
        let netlink = NetlinkWatcher::new(&mut reactor, TOKEN_ROUTE, TOKEN_XFRM)?;

        // 5. Supervisor initialization
        let supervisor = Supervisor::new(&config)
            .map_err(|e| io::Error::other(format!("Failed to initialize supervisor: {}", e)))?;

        // 6. Native API handle initialization (spawns background worker thread)
        let api = ApiHandle::new(&config, reactor.waker())?;

        // 7. IPC command socket server initialization
        let socket_path = resolve_socket_path(&config);
        if let Some(parent) = socket_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let allowed_uid = config
            .core
            .ipc_allowed_uid
            .unwrap_or_else(|| rustix::process::geteuid().as_raw());
        let mut ipc = IpcServer::new(
            &socket_path,
            allowed_uid,
            TOKEN_IPC_LISTEN,
            TOKEN_IPC_CLIENT_BASE,
            &mut reactor,
        )?;
        if config.core.ipc_tcp_port > 0 && !config.core.ipc_secret.is_empty() {
            match ipc.enable_tcp(
                config.core.ipc_tcp_port,
                &config.core.ipc_secret,
                TOKEN_IPC_TCP_LISTEN,
                &mut reactor,
            ) {
                Ok(port) => {
                    crate::log_info!("IPC loopback TCP control listening on 127.0.0.1:{}", port);
                }
                Err(e) => {
                    crate::log_warn!(
                        "IPC loopback TCP control on 127.0.0.1:{} unavailable (using UDS only): {}",
                        config.core.ipc_tcp_port,
                        e
                    );
                }
            }
        }

        Ok(Self {
            config,
            config_path,
            reactor,
            context,
            supervisor,
            netlink,
            api,
            ipc,
            pid_file,
            pid_fd: Some(pid_fd),
            startup_notify_fd,
            shutdown_requested: false,
            ksu_prop: KsuPropSync::new(),
        })
    }

    /// Notify daemonizing parent of startup outcome over the notification pipe.
    pub fn notify_startup(&mut self, result: i32) {
        if let Some(fd) = self.startup_notify_fd.take() {
            let my_pid = rustix::process::getpid().as_raw_nonzero().get();
            let msg = StartupNotifyMsg {
                status: if result == 0 { 0 } else { 1 },
                pid: my_pid,
            };
            // SAFETY: StartupNotifyMsg is POD and has valid byte representation for pipe transfer.
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    &msg as *const _ as *const u8,
                    std::mem::size_of::<StartupNotifyMsg>(),
                )
            };
            let mut written = 0;
            while written < bytes.len() {
                match rustix::io::write(&fd, &bytes[written..]) {
                    Ok(n) if n > 0 => {
                        written += n;
                    }
                    Err(rustix::io::Errno::INTR) => continue,
                    _ => break,
                }
            }
        }
    }

    fn sync_active_vpn(&mut self) {
        let vpn = self.context.vpn_snapshot();
        if vpn.state == crate::context::VpnState::Ready {
            let iface = vpn.iface_str();
            self.api.on_vpn_change(crate::context::VpnChange {
                state: crate::context::VpnState::Ready,
                iface: (!iface.is_empty()).then(|| iface.to_string()),
                teardown: false,
            });
        }
    }

    fn switch_core(&mut self, candidate: &Config) -> Result<(), String> {
        let next_supervisor =
            Supervisor::new(candidate).map_err(|e| format!("init supervisor: {}", e))?;
        next_supervisor.validate_config().map_err(|e| {
            format!(
                "{} configuration validation failed: {}",
                next_supervisor.core.display_name(),
                e
            )
        })?;
        crate::nativeapi::ApiClient::from_config(candidate)
            .map_err(|e| format!("invalid API config: {}", e))?;

        let prev_core = self.supervisor.core;
        let next_core = next_supervisor.core;
        crate::log_info!(
            "Switching proxy core: {} -> {}",
            prev_core.display_name(),
            next_core.display_name()
        );

        let _ = self.supervisor.stop(&mut self.reactor);
        self.api.shutdown();
        if prev_core == ResolvedCore::SingBox && next_core != ResolvedCore::SingBox {
            let _ = crate::netlink::leak_guard::cleanup_ipv6_leak_guard();
        }

        self.supervisor = next_supervisor;
        match ApiHandle::new(candidate, self.reactor.waker())
            .map_err(|e| format!("init API handle: {}", e))
            .and_then(|next_api| {
                self.api = next_api;
                start_and_wait_core(&mut self.reactor, &mut self.supervisor, &self.api)
            }) {
            Ok(()) => {
                self.sync_active_vpn();
                crate::log_info!(
                    "Proxy core active: {} ({})",
                    self.supervisor.core.display_name(),
                    self.supervisor.core.spec().datapath_desc
                );
                Ok(())
            }
            Err(err) => {
                crate::log_error!(
                    "Core switch to {} failed ({}); rolling back to {}",
                    next_core.display_name(),
                    err,
                    prev_core.display_name()
                );
                let _ = self.supervisor.stop(&mut self.reactor);
                self.api.shutdown();
                if next_core == ResolvedCore::SingBox && prev_core != ResolvedCore::SingBox {
                    let _ = crate::netlink::leak_guard::cleanup_ipv6_leak_guard();
                }

                let prev_cfg = self.config.clone();
                if let (Ok(mut rollback_sup), Ok(rollback_api)) = (
                    Supervisor::new(&prev_cfg),
                    ApiHandle::new(&prev_cfg, self.reactor.waker()),
                ) {
                    if let Err(rb_err) =
                        start_and_wait_core(&mut self.reactor, &mut rollback_sup, &rollback_api)
                    {
                        let _ = rollback_sup.stop(&mut self.reactor);
                        drop(rollback_api);
                        crate::log_error!(
                            "Rollback to {} failed: {}; shutting down",
                            prev_core.display_name(),
                            rb_err
                        );
                        self.shutdown_requested = true;
                        let _ = self
                            .context
                            .runtime_state_transition(RuntimeState::Stopping);
                    } else {
                        self.supervisor = rollback_sup;
                        self.api = rollback_api;
                        if let Err(e) = crate::netlink::leak_guard::apply_ipv6_leak_guard_for_core(
                            self.supervisor.core,
                            &self.supervisor.conf_path,
                        ) {
                            crate::log_error!("IPv6 leak guard rollback apply failed: {}", e);
                        }
                        self.sync_active_vpn();
                    }
                } else {
                    crate::log_error!("Rollback initialization failed; shutting down");
                    self.shutdown_requested = true;
                    let _ = self
                        .context
                        .runtime_state_transition(RuntimeState::Stopping);
                }
                Err(err)
            }
        }
    }

    /// Start supervisor, wait for readiness, refresh netlink state, and enter RUNNING state.
    pub fn start(&mut self) -> Result<(), io::Error> {
        if let Err(e) = start_and_wait_core(&mut self.reactor, &mut self.supervisor, &self.api) {
            crate::log_error!("{}", e);
            self.notify_startup(1);
            let _ = self.context.runtime_state_transition(RuntimeState::Failed);
            self.teardown();
            return Err(io::Error::other(e));
        }

        // Reconcile an already-present VPN after core has reached READY.
        self.netlink.refresh_state(&mut self.reactor);

        if let Err(e) = crate::netlink::leak_guard::apply_ipv6_leak_guard_for_core(
            self.supervisor.core,
            &self.supervisor.conf_path,
        ) {
            crate::log_error!("IPv6 leak guard apply failed: {}", e);
        }

        if let Err(e) = crate::utils::tcp::apply_tcp_congestion(&self.config.core.tcp_congestion) {
            crate::log_warn!("Failed to set TCP congestion control: {}", e);
        }

        if self
            .context
            .runtime_state_transition(RuntimeState::Running)
            .is_err()
        {
            crate::log_error!("Failed to transition runtime state to RUNNING");
            self.notify_startup(1);
            self.teardown();
            return Err(io::Error::other("Failed to publish RUNNING state"));
        }

        crate::log_info!(
            "ATPD control plane active; {}",
            self.supervisor.core.spec().datapath_desc
        );
        crate::log_info!("ATPD control-plane Reactor running, entering event loop");
        self.sync_ksu_prop(true);
        self.notify_startup(0);
        Ok(())
    }

    fn sync_ksu_prop(&mut self, force: bool) {
        if !self.config.core.ksu_prop_sync || !self.ksu_prop.is_present() {
            return;
        }
        let snap = crate::status::collect(
            &self.config,
            &self.supervisor.snapshot(),
            &self.api.snapshot(),
            &self.context.vpn_snapshot(),
        );
        self.ksu_prop.sync_snapshot(&snap, Instant::now(), force);
    }

    /// Main Reactor event loop matching `run_event_loop` in `src/main.c`.
    pub fn run(&mut self) -> i32 {
        let mut events = Vec::new();
        let mut exit_code = 0;

        while !self.shutdown_requested {
            events.clear();
            if let Err(e) = self.reactor.wait(&mut events) {
                if e.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                crate::log_error!("Reactor wait failed: {}", e);
                exit_code = 1;
                break;
            }

            for ev in events.drain(..) {
                match ev {
                    Event::Io { token, events: _ } => {
                        if token == TOKEN_ROUTE || token == TOKEN_XFRM {
                            let changes = self.netlink.handle_io(
                                &mut self.reactor,
                                &mut self.context,
                                &self.config,
                                token,
                            );
                            for change in changes {
                                self.api.on_vpn_change(change);
                            }
                        } else if self.ipc.handles_token(token) {
                            let requests = self.ipc.handle_io(&mut self.reactor, token, &|| {
                                crate::status::collect(
                                    &self.config,
                                    &self.supervisor.snapshot(),
                                    &self.api.snapshot(),
                                    &self.context.vpn_snapshot(),
                                )
                            });
                            for req in requests {
                                match req {
                                    IpcRequest::Shutdown => {
                                        self.shutdown_requested = true;
                                        let _ = self
                                            .context
                                            .runtime_state_transition(RuntimeState::Stopping);
                                    }
                                    IpcRequest::Reload => {
                                        self.process_config_reload();
                                    }
                                }
                            }
                        }
                    }
                    Event::Timer(id) => {
                        let mut handled = false;
                        if let Some(changes) = self.netlink.on_timer(
                            &mut self.reactor,
                            &mut self.context,
                            &self.config,
                            id,
                        ) {
                            for change in changes {
                                self.api.on_vpn_change(change);
                            }
                            if let Err(e) =
                                crate::netlink::leak_guard::reconcile_ipv6_leak_guard_for_core(
                                    self.supervisor.core,
                                    &self.supervisor.conf_path,
                                )
                            {
                                crate::log_warn!("IPv6 leak guard reconcile failed: {}", e);
                            }
                            handled = true;
                        }

                        if !handled {
                            if let Ok(mut probes) = ApiProbes::new(&self.api) {
                                if self.supervisor.on_timer(&mut self.reactor, id, &mut probes) {
                                    handled = true;
                                }
                            }
                        }

                        if !handled {
                            let _ = self.ipc.handle_timer(&mut self.reactor, id);
                        }
                    }
                    Event::Signal(sig) => match sig {
                        libc::SIGTERM | libc::SIGINT => {
                            self.shutdown_requested = true;
                            let _ = self
                                .context
                                .runtime_state_transition(RuntimeState::Stopping);
                        }
                        libc::SIGHUP => {
                            self.process_config_reload();
                        }
                        libc::SIGCHLD => {
                            self.supervisor.on_sigchld(&mut self.reactor);
                        }
                        libc::SIGUSR1 => {
                            let snap = crate::status::collect(
                                &self.config,
                                &self.supervisor.snapshot(),
                                &self.api.snapshot(),
                                &self.context.vpn_snapshot(),
                            );
                            let text =
                                crate::ui::dashboard::status_render_to_string(&snap, 0, false);
                            print!("{}", text);
                        }
                        _ => {}
                    },
                    Event::Wakeup => {
                        self.api.on_wakeup();
                    }
                }
            }
            if !self.shutdown_requested {
                self.sync_ksu_prop(false);
            }
        }

        self.teardown();
        exit_code
    }

    /// Transactional config reload matching `process_config_reload` in `src/main.c`.
    pub fn process_config_reload(&mut self) {
        if self.shutdown_requested {
            return;
        }
        if !self.context.can_reload() {
            return;
        }
        if self
            .context
            .runtime_state_transition(RuntimeState::Reloading)
            .is_err()
        {
            return;
        }

        crate::log_info!("Processing config reload...");
        let candidate = match crate::config::prepare_reload(&self.config_path) {
            Ok(c) => c,
            Err(_) => {
                crate::log_error!(
                    "Config reload result: INVALID_CANDIDATE; previous configuration retained"
                );
                self.reload_return_to_running_or_shutdown();
                return;
            }
        };

        let classification = crate::config::classify_reload(&self.config, &candidate);
        if classification
            .changes
            .contains(ReloadChanges::REQUIRES_RESTART)
        {
            let fields = if classification.changed_fields.is_empty() {
                "unclassified field"
            } else {
                &classification.changed_fields
            };
            crate::log_warn!(
                "Config reload result: REQUIRES_RESTART ({}); previous configuration retained",
                fields
            );
            self.reload_return_to_running_or_shutdown();
            return;
        }

        if classification.changes.contains(ReloadChanges::CORE_RESTART) {
            if let Err(e) = self.switch_core(&candidate) {
                crate::log_error!(
                    "Config reload result: CORE_SWITCH_FAILED ({}); previous configuration retained",
                    e
                );
                if !self.shutdown_requested {
                    self.reload_return_to_running_or_shutdown();
                }
                return;
            }
        } else {
            self.supervisor.apply_config(&mut self.reactor, &candidate);
        }
        self.netlink.apply_vpn_bypass_config(&candidate);
        crate::utils::time::atp_timezone_init();
        if let Err(e) = crate::netlink::leak_guard::apply_ipv6_leak_guard_for_core(
            self.supervisor.core,
            &self.supervisor.conf_path,
        ) {
            crate::log_error!("IPv6 leak guard apply failed: {}", e);
        }

        if self.config.core.tcp_congestion != candidate.core.tcp_congestion {
            let req = candidate.core.tcp_congestion.trim();
            if ["off", "none", "disabled"]
                .iter()
                .any(|o| req.eq_ignore_ascii_case(o))
            {
                crate::log_info!(
                    "TCP congestion control set to '{}': current kernel algorithm left unchanged (not reverted)",
                    req
                );
            } else if let Err(e) = crate::utils::tcp::apply_tcp_congestion(req) {
                crate::log_warn!("Failed to set TCP congestion control: {}", e);
            }
        }
        self.config = candidate;
        crate::log_info!("Config reload completed successfully");
        self.reload_return_to_running_or_shutdown();
    }

    fn reload_return_to_running_or_shutdown(&mut self) {
        if self
            .context
            .runtime_state_transition(RuntimeState::Running)
            .is_ok()
        {
            return;
        }
        crate::log_error!("Config reload could not restore RUNNING state; shutting down");
        self.shutdown_requested = true;
    }

    /// Teardown components in exact reverse order matching `src/main.c` lines 523-543.
    pub fn teardown(&mut self) {
        crate::log_info!("Reactor exited, cleaning up...");
        let _ = self.supervisor.stop(&mut self.reactor);
        let _ = crate::netlink::leak_guard::cleanup_ipv6_leak_guard();
        self.api.shutdown();
        self.netlink.close(&mut self.reactor);
        self.ipc.cleanup(&mut self.reactor);

        let _ = self.context.runtime_state_transition(RuntimeState::Stopped);
        // Also reset when sync was hot-disabled after writing, so the prop never shows a dead daemon as running.
        if self.config.core.ksu_prop_sync || self.ksu_prop.last_write.is_some() {
            self.ksu_prop.sync_stopped(self.supervisor.core);
        }

        if let Some(fd) = self.pid_fd.take() {
            drop(fd);
            let _ = fs::remove_file(&self.pid_file);
        }
        self.notify_startup(1);
    }
}

fn start_and_wait_core(
    reactor: &mut Reactor,
    supervisor: &mut Supervisor,
    api: &ApiHandle,
) -> Result<(), String> {
    supervisor
        .start(reactor)
        .map_err(|e| format!("Failed to start {}: {}", supervisor.core.display_name(), e))?;
    let mut probes =
        ApiProbes::new(api).map_err(|e| format!("Failed to initialize API probes: {}", e))?;
    supervisor.wait_ready(reactor, &mut probes).map_err(|e| {
        format!(
            "{} failed to reach READY: {}",
            supervisor.core.display_name(),
            e
        )
    })
}

/// Double-fork daemonization protocol matching `daemonize` in `src/main.c`.
pub fn daemonize(config: &Config) -> io::Result<i32> {
    let (read_pipe, write_pipe) = match rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) {
        Ok(pair) => pair,
        Err(_) => {
            eprintln!("Error: Failed to daemonize");
            return Ok(1);
        }
    };

    // SAFETY: fork creates a child process.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        eprintln!("Error: Failed to daemonize");
        return Ok(1);
    }

    if pid > 0 {
        // Parent process: wait for notification from daemon child
        drop(write_pipe);

        let mut msg = StartupNotifyMsg { status: 1, pid: 0 };
        let mut read_bytes = 0;
        // SAFETY: creating slice to receive exactly sizeof(StartupNotifyMsg).
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                &mut msg as *mut _ as *mut u8,
                std::mem::size_of::<StartupNotifyMsg>(),
            )
        };

        while read_bytes < bytes.len() {
            match rustix::io::read(&read_pipe, &mut bytes[read_bytes..]) {
                Ok(0) => break,
                Ok(n) => {
                    read_bytes += n;
                }
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            }
        }
        drop(read_pipe);

        if read_bytes == std::mem::size_of::<StartupNotifyMsg>() && msg.status == 0 && msg.pid > 0 {
            let is_alive = rustix::process::Pid::from_raw(msg.pid)
                .and_then(|p| rustix::process::test_kill_process(p).ok())
                .is_some();
            if is_alive && process_is_atpd(msg.pid) {
                println!("Daemon started successfully (PID: {})", msg.pid);
                let socket_path = resolve_socket_path(config);
                if let Ok(resp) = crate::ipc::query_daemon(&socket_path, "status-summary\n") {
                    print!("{}", resp);
                }
                return Ok(0);
            }
            eprintln!(
                "Error: Daemon process {} is not running after startup",
                msg.pid
            );
            return Ok(1);
        }

        eprintln!("Error: Daemon failed to start");
        return Ok(1);
    }

    // Intermediate child process
    drop(read_pipe);

    if rustix::process::setsid().is_err() {
        notify_startup_fd(&write_pipe, 1);
        // SAFETY: _exit terminates immediate process without running atexit handlers.
        unsafe { libc::_exit(1) };
    }

    // SAFETY: second fork detaches from controlling terminal.
    let pid2 = unsafe { libc::fork() };
    if pid2 < 0 {
        notify_startup_fd(&write_pipe, 1);
        // SAFETY: _exit terminates on fork failure.
        unsafe { libc::_exit(1) };
    }
    if pid2 > 0 {
        // Intermediate process exits cleanly
        // SAFETY: _exit terminates parent of second fork.
        unsafe { libc::_exit(0) };
    }

    // Grandchild daemon process
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o027));

    if let Ok(dev_null) = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")
    {
        let _ = rustix::stdio::dup2_stdin(&dev_null);
        let _ = rustix::stdio::dup2_stdout(&dev_null);
        let _ = rustix::stdio::dup2_stderr(&dev_null);
        // If a std fd was closed at launch, /dev/null landed on 0..=2: keep it open there.
        if dev_null.as_raw_fd() <= 2 {
            let _ = dev_null.into_raw_fd();
        }
    }

    // Return the notification descriptor so the daemon child can notify the parent upon readiness
    Ok(write_pipe.into_raw_fd())
}

fn notify_startup_fd(fd: &OwnedFd, result: i32) {
    let my_pid = rustix::process::getpid().as_raw_nonzero().get();
    let msg = StartupNotifyMsg {
        status: if result == 0 { 0 } else { 1 },
        pid: my_pid,
    };
    // SAFETY: StartupNotifyMsg is POD and has no padding issues for byte representation.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            &msg as *const _ as *const u8,
            std::mem::size_of::<StartupNotifyMsg>(),
        )
    };
    let _ = rustix::io::write(fd, bytes);
}

/// Read PID and starttime identity from PID file.
/// Rejects legacy PID-only files or malformed content.
pub fn read_pid_identity(pid_file: &Path) -> io::Result<PidIdentity> {
    let fd = rustix::fs::openat(
        rustix::fs::CWD,
        pid_file,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )?;

    let mut buf = [0u8; 128];
    let max_len = buf.len() - 1;
    let mut used = 0;
    while used < max_len {
        match rustix::io::read(&fd, &mut buf[used..max_len]) {
            Ok(0) => break,
            Ok(n) => {
                used += n;
            }
            Err(rustix::io::Errno::INTR) => continue,
            Err(err) => return Err(io::Error::from(err)),
        }
    }

    if used == 0 {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }

    let s = std::str::from_utf8(&buf[..used])
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let tokens: Vec<&str> = s.split_whitespace().collect();
    if tokens.len() != 2 {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }

    let pid = tokens[0]
        .parse::<i32>()
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let starttime = tokens[1]
        .parse::<u64>()
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;

    if pid <= 0 || starttime == 0 {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }

    Ok(PidIdentity { pid, starttime })
}

/// Verify that `/proc/<pid>/exe` points to `atpd` or `atpd (deleted)`.
/// Strictly rejects prefix matches like `atpd-helper`.
pub fn process_is_atpd(pid: i32) -> bool {
    let path = format!("/proc/{}/exe", pid);
    let target = match fs::read_link(&path) {
        Ok(t) => t,
        Err(_) => return false,
    };
    let base = match target.file_name().and_then(|n| n.to_str()) {
        Some(b) => b,
        None => return false,
    };

    base == "atpd" || base == "atpd (deleted)"
}

/// Match running process against stored identity with TOCTOU starttime sandwich check.
pub fn process_matches_identity(identity: &PidIdentity) -> bool {
    if identity.pid <= 0 || identity.starttime == 0 {
        return false;
    }

    let starttime_before = match crate::utils::proc::process_starttime(identity.pid) {
        Ok(st) => st,
        Err(_) => return false,
    };
    if starttime_before != identity.starttime {
        return false;
    }

    if !process_is_atpd(identity.pid) {
        return false;
    }

    let starttime_after = match crate::utils::proc::process_starttime(identity.pid) {
        Ok(st) => st,
        Err(_) => return false,
    };

    starttime_after == identity.starttime
}

/// Atomically write process identity and take advisory write lock on PID file.
pub fn write_pid_file(pid_file: &Path) -> io::Result<OwnedFd> {
    let pid = rustix::process::getpid().as_raw_nonzero().get();
    let starttime = crate::utils::proc::process_starttime(pid)?;
    if starttime == 0 {
        eprintln!("Error: Failed to read daemon process identity");
        return Err(io::Error::other("Failed to read daemon process identity"));
    }

    if let Some(parent) = pid_file.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let fd = rustix::fs::openat(
        rustix::fs::CWD,
        pid_file,
        rustix::fs::OFlags::RDWR
            | rustix::fs::OFlags::CREATE
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::from_raw_mode(0o644),
    )
    .map_err(|err| {
        let io_err = io::Error::from(err);
        eprintln!("Error: Failed to open PID file: {}", io_err);
        io_err
    })?;

    // SAFETY: zeroed flock struct for fcntl write lock.
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK as libc::c_short;
    fl.l_whence = libc::SEEK_SET as libc::c_short;
    fl.l_start = 0;
    fl.l_len = 0;

    // SAFETY: fcntl F_SETLK requests non-blocking write lock.
    let lock_ret = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETLK, &fl) };
    if lock_ret < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EACCES) || err.raw_os_error() == Some(libc::EAGAIN) {
            eprintln!("Daemon is already running (PID file locked by another instance)");
        } else {
            eprintln!("Error: Failed to lock PID file: {}", err);
        }
        return Err(err);
    }

    let content = format!("{}\n{}\n", pid, starttime);
    let bytes = content.as_bytes();

    // A short write is a failure too, as in the C.
    match rustix::io::pwrite(&fd, bytes, 0) {
        Ok(n) if n == bytes.len() => {}
        res => {
            let _ = fs::remove_file(pid_file);
            eprintln!("Error: Failed to write process identity to PID file");
            return Err(match res {
                Err(err) => io::Error::from(err),
                Ok(_) => io::Error::from(io::ErrorKind::WriteZero),
            });
        }
    }

    if let Err(err) = rustix::fs::ftruncate(&fd, bytes.len() as u64) {
        let _ = fs::remove_file(pid_file);
        eprintln!("Error: Failed to write process identity to PID file");
        return Err(io::Error::from(err));
    }

    if let Err(err) = rustix::fs::fsync(&fd) {
        let _ = fs::remove_file(pid_file);
        eprintln!("Error: Failed to write process identity to PID file");
        return Err(io::Error::from(err));
    }

    Ok(fd)
}

pub fn resolve_pid_path(opts: &CliOptions, config: &Config) -> PathBuf {
    if !opts.pid_file.is_empty() {
        PathBuf::from(&opts.pid_file)
    } else {
        let configured = if !config.core.pid_file.is_empty() {
            &config.core.pid_file
        } else {
            crate::config::ATP_PID_FILE
        };
        if configured.starts_with('/') {
            PathBuf::from(configured)
        } else {
            let data_dir = if !config.core.data_dir.is_empty() {
                &config.core.data_dir
            } else {
                "."
            };
            PathBuf::from(data_dir).join(configured)
        }
    }
}

pub fn resolve_socket_path(config: &Config) -> PathBuf {
    let run_dir = if !config.core.run_dir.is_empty() {
        &config.core.run_dir
    } else {
        crate::config::ATP_RUN_DIR
    };
    if run_dir.starts_with('/') {
        PathBuf::from(run_dir).join("atpd.sock")
    } else {
        let data_dir = if !config.core.data_dir.is_empty() {
            &config.core.data_dir
        } else {
            "."
        };
        PathBuf::from(data_dir).join(run_dir).join("atpd.sock")
    }
}

pub fn resolve_config_path(opts: &CliOptions, config: &Config) -> PathBuf {
    let path = if !opts.config_file.is_empty() {
        PathBuf::from(&opts.config_file)
    } else {
        let data_dir = if !config.core.data_dir.is_empty() {
            &config.core.data_dir
        } else {
            "."
        };
        PathBuf::from(data_dir).join("atp.conf")
    };
    if path.is_absolute() {
        path
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_pid_identity_formats() {
        let dir = tempfile_dir("test_pid_identity");
        let pid_file = dir.join("atpd.pid");

        // 1. Valid format
        fs::write(&pid_file, "12345\n67890\n").expect("write pid");
        let id = read_pid_identity(&pid_file).expect("read identity");
        assert_eq!(id.pid, 12345);
        assert_eq!(id.starttime, 67890);

        // 2. Legacy single line (must fail safe)
        fs::write(&pid_file, "12345\n").expect("write legacy");
        assert!(read_pid_identity(&pid_file).is_err());

        // 3. Extra tokens (must fail)
        fs::write(&pid_file, "12345 67890 extra\n").expect("write extra");
        assert!(read_pid_identity(&pid_file).is_err());

        // 4. Invalid numbers (must fail)
        fs::write(&pid_file, "abc def\n").expect("write invalid");
        assert!(read_pid_identity(&pid_file).is_err());

        // 5. Zero starttime (must fail)
        fs::write(&pid_file, "12345 0\n").expect("write zero");
        assert!(read_pid_identity(&pid_file).is_err());

        // 6. Negative PID (must fail)
        fs::write(&pid_file, "-5 67890\n").expect("write negative");
        assert!(read_pid_identity(&pid_file).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_process_matches_identity_logic() {
        let self_pid = rustix::process::getpid().as_raw_nonzero().get();
        let self_starttime = crate::utils::proc::process_starttime(self_pid).expect("starttime");

        let id = PidIdentity {
            pid: self_pid,
            starttime: self_starttime,
        };
        // In test binary, exe name is not atpd, so process_is_atpd is false
        assert!(!process_matches_identity(&id));

        // Starttime mismatch
        let id_mismatch = PidIdentity {
            pid: self_pid,
            starttime: self_starttime + 1,
        };
        assert!(!process_matches_identity(&id_mismatch));

        // Nonexistent PID
        let id_nonexistent = PidIdentity {
            pid: 999999,
            starttime: 100,
        };
        assert!(!process_matches_identity(&id_nonexistent));
    }

    #[test]
    fn test_reload_decision() {
        let base_cfg = Config::default();
        let mut candidate = base_cfg.clone();

        // Hot change
        candidate.core.ui_emoji_enabled = !base_cfg.core.ui_emoji_enabled;
        let classification = crate::config::classify_reload(&base_cfg, &candidate);
        assert!(!classification
            .changes
            .contains(ReloadChanges::REQUIRES_RESTART));

        // Core-restart change (live core switch on reload)
        candidate.api.port = base_cfg.api.port + 1;
        let classification = crate::config::classify_reload(&base_cfg, &candidate);
        assert!(classification.changes.contains(ReloadChanges::CORE_RESTART));
        assert!(!classification
            .changes
            .contains(ReloadChanges::REQUIRES_RESTART));
        assert!(classification.changed_fields.contains("API_PORT"));

        // Daemon-restart change
        candidate.core.data_dir = "/other/data".to_string();
        let classification = crate::config::classify_reload(&base_cfg, &candidate);
        assert!(classification
            .changes
            .contains(ReloadChanges::REQUIRES_RESTART));
        assert!(classification.changed_fields.contains("DATA_DIR"));
    }

    #[test]
    fn test_switch_core_prevalidation_keeps_running_core() {
        let dir = tempfile_dir("test_switch_core_preval");
        let cfg_path = dir.join("atp.conf");
        let mut cfg = Config::default();
        cfg.core.data_dir = dir.to_string_lossy().into_owned();
        cfg.core.run_dir = "run".to_string();
        cfg.core.pid_file = "run/atpd.pid".to_string();
        cfg.core.log_file = "run/atp.log".to_string();
        cfg.core.core_type = crate::config::CoreType::SingBox;

        let pid_path = dir.join("run/atpd.pid");
        fs::create_dir_all(pid_path.parent().unwrap()).expect("mkdir run");
        let pid_fd = write_pid_file(&pid_path).expect("write pid");
        let opts = CliOptions::default();

        let mut app = App::new(
            &opts,
            cfg.clone(),
            cfg_path.clone(),
            pid_path.clone(),
            pid_fd,
            None,
        )
        .expect("app new");
        app.context
            .runtime_state_transition(RuntimeState::Running)
            .expect("running");

        // Switch to honk-box when bin/honk-box and honk.json are missing -> prevalidation must fail
        // cleanly without changing active config or supervisor core.
        fs::write(
            &cfg_path,
            format!("DATA_DIR={}\nCORE_TYPE=honk-box\n", dir.display()),
        )
        .expect("write conf");
        app.process_config_reload();
        assert_eq!(app.config.resolved_core(), ResolvedCore::SingBox);
        assert_eq!(app.supervisor.core, ResolvedCore::SingBox);
        assert!(app.context.can_reload());

        let _ = fs::remove_dir_all(&dir);
    }

    fn spawn_mock_api_server(
        body: &'static [u8],
        content_type: &'static str,
    ) -> (
        u16,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock api");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("addr").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                content_type,
                body.len()
            );
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ =
                            stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(body);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        (port, stop, handle)
    }

    #[test]
    fn test_live_core_switch_and_rollback() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::Ordering;

        let dir = tempfile_dir("test_live_core_switch");
        let bin_dir = dir.join("bin");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::create_dir_all(dir.join("run")).expect("mkdir run");

        let sb_bin = bin_dir.join("sing-box");
        fs::write(
            &sb_bin,
            "#!/bin/sh\nif [ \"$1\" = \"check\" ]; then\n  [ -f \"$FAIL_SB_CHECK\" ] && exit 1\n  exit 0\nfi\n[ -f \"$FAIL_SB_RUN\" ] && exit 1\nwhile true; do sleep 1; done\n",
        )
        .expect("write mock sing-box");
        fs::set_permissions(&sb_bin, fs::Permissions::from_mode(0o755)).expect("chmod sb");

        let honk_bin = bin_dir.join("honk-box");
        fs::write(
            &honk_bin,
            "#!/bin/sh\nif [ \"$1\" = \"check\" ]; then exit 0; fi\nwhile true; do sleep 1; done\n",
        )
        .expect("write mock honk-box");
        fs::set_permissions(&honk_bin, fs::Permissions::from_mode(0o755)).expect("chmod honk");

        let (sb_port, sb_stop, sb_srv) =
            spawn_mock_api_server(&[0x00, 0, 0, 0, 0], "application/grpc-web+proto");
        let (honk_port, honk_stop, honk_srv) =
            spawn_mock_api_server(br#"{"version":"honk 0.1.0"}"#, "application/json");

        // Per-core config files, shared body + own fragment: sing-box.json
        // carries services[api] (listen + listen_port), honk.json carries
        // experimental.clash_api.
        fs::write(
            dir.join("sing-box.json"),
            format!(
                "{{\"services\":[{{\"type\":\"api\",\"listen\":\"127.0.0.1\",\"listen_port\":{}}}] }}\n",
                sb_port
            ),
        )
        .expect("write sing-box.json");
        fs::write(
            dir.join("honk.json"),
            format!(
                "{{\"experimental\":{{\"clash_api\":{{\"external_controller\":\"127.0.0.1:{}\"}}}}}}\n",
                honk_port
            ),
        )
        .expect("write honk.json");

        let fail_sb_run = dir.join("fail_sb_run");
        let cfg_path = dir.join("atp.conf");
        let write_conf = |core: &str, sb_env: &str| {
            fs::write(
                &cfg_path,
                format!(
                    "DATA_DIR={}\nRUN_DIR=run\nPID_FILE=run/atpd.pid\nLOG_FILE=run/atp.log\nCORE_TYPE={}\nSERVICE_START_TIMEOUT=2\nSERVICE_STOP_TIMEOUT=1\nSINGBOX_ENV=\"{}\"\nHONK_ENV=\"HONK_RUNTIME_DIR=run/honk_rt\"\n",
                    dir.display(),
                    core,
                    sb_env
                ),
            )
            .expect("write atp.conf");
        };

        write_conf("sing-box", "");
        let cfg = crate::config::load(&cfg_path).expect("load initial sing-box");
        let pid_path = dir.join("run/atpd.pid");
        let pid_fd = write_pid_file(&pid_path).expect("write pid");
        let mut app = App::new(
            &CliOptions::default(),
            cfg,
            cfg_path.clone(),
            pid_path.clone(),
            pid_fd,
            None,
        )
        .expect("app new");
        app.start().expect("start sing-box");
        assert_eq!(app.supervisor.core, ResolvedCore::SingBox);
        assert!(dir.join("run/sing-box.pid").exists());

        // 1. Live switch SingBox -> Honk
        write_conf("honk-box", "");
        app.process_config_reload();
        assert_eq!(app.supervisor.core, ResolvedCore::Honk);
        assert_eq!(app.config.api.port, honk_port as i32);
        assert!(dir.join("run/honk-box.pid").exists());
        assert!(!dir.join("run/sing-box.pid").exists());

        // 2. Failed switch Honk -> SingBox (runtime exit) rolls back to Honk
        fs::write(&fail_sb_run, "1").expect("mark fail");
        write_conf(
            "sing-box",
            &format!("FAIL_SB_RUN={}", fail_sb_run.display()),
        );
        app.process_config_reload();
        assert_eq!(app.supervisor.core, ResolvedCore::Honk);
        assert_eq!(app.config.resolved_core(), ResolvedCore::Honk);
        assert!(dir.join("run/honk-box.pid").exists());

        // 3. Live switch Honk -> SingBox succeeds once sing-box starts cleanly
        let _ = fs::remove_file(&fail_sb_run);
        write_conf("sing-box", "");
        app.process_config_reload();
        assert_eq!(app.supervisor.core, ResolvedCore::SingBox);
        assert_eq!(app.config.api.port, sb_port as i32);
        assert!(dir.join("run/sing-box.pid").exists());
        assert!(!dir.join("run/honk-box.pid").exists());

        app.teardown();
        sb_stop.store(true, Ordering::Relaxed);
        honk_stop.store(true, Ordering::Relaxed);
        let _ = sb_srv.join();
        let _ = honk_srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_format_ksu_description() {
        let mut snap = StatusSnapshot {
            core_type: ResolvedCore::Honk,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            singbox_rss_kb: 41_600,
            ..Default::default()
        };
        snap.native_api.clash_mode_valid = true;
        snap.native_api.clash_mode[..10].copy_from_slice(b"Google VPN");
        snap.vpn.state = VpnState::Ready;
        snap.vpn.iface[..7].copy_from_slice(b"ipsec41");
        assert_eq!(
            format_ksu_description(&snap),
            "🟢 honk-box (healthy) | 41 MB | Google VPN (ipsec41)"
        );

        snap.core_type = ResolvedCore::SingBox;
        snap.singbox_healthy = false;
        snap.vpn.state = VpnState::Idle;
        snap.native_api.clash_mode = [0; 64];
        snap.native_api.clash_mode[..4].copy_from_slice(b"Rule");
        assert_eq!(
            format_ksu_description(&snap),
            "🟡 sing-box (degraded) | 41 MB | Rule"
        );
    }

    #[test]
    fn test_ksu_prop_sync_updates_and_throttles() {
        let dir = tempfile_dir("atpd_ksu_prop");
        let prop = dir.join("module.prop");
        fs::write(
            &prop,
            "id=atp-core-switcher\nname=ATP Proxy\ndescription=initial\n",
        )
        .unwrap();

        let mut sync = KsuPropSync::with_path(prop.clone());
        let mut snap = StatusSnapshot {
            core_type: ResolvedCore::Honk,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            singbox_rss_kb: 40_960,
            ..Default::default()
        };

        let t0 = Instant::now();
        sync.sync_snapshot(&snap, t0, true);
        let body = fs::read_to_string(&prop).unwrap();
        assert!(body.contains("id=atp-core-switcher\n"));
        assert!(body.contains("description=🟢 honk-box (healthy) | 40 MB\n"));

        // Memory-only change within throttle window should not rewrite immediately.
        snap.singbox_rss_kb = 45_056;
        sync.sync_snapshot(&snap, t0 + Duration::from_secs(10), false);
        assert!(fs::read_to_string(&prop)
            .unwrap()
            .contains("description=🟢 honk-box (healthy) | 40 MB\n"));

        // Memory-only change after throttle interval updates description.
        sync.sync_snapshot(&snap, t0 + KSU_MEM_SYNC_INTERVAL, false);
        assert!(fs::read_to_string(&prop)
            .unwrap()
            .contains("description=🟢 honk-box (healthy) | 44 MB\n"));

        // Core switch writes immediately even inside throttle window.
        snap.core_type = ResolvedCore::SingBox;
        sync.sync_snapshot(
            &snap,
            t0 + KSU_MEM_SYNC_INTERVAL + Duration::from_secs(2),
            false,
        );
        assert!(fs::read_to_string(&prop)
            .unwrap()
            .contains("description=🟢 sing-box (healthy) | 44 MB\n"));

        // Stopped writes clean stopped marker.
        sync.sync_stopped(ResolvedCore::SingBox);
        assert!(fs::read_to_string(&prop)
            .unwrap()
            .contains("description=🔴 STOPPED | sing-box\n"));

        let _ = fs::remove_dir_all(&dir);
    }

    fn tempfile_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{}_{}", prefix, std::process::id()));
        let _ = fs::create_dir_all(&dir);
        dir
    }
}
