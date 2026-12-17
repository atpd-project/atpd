pub mod atp_conf;
pub mod validator;

#[cfg(test)]
mod tests;

use std::path::Path;

pub const ATP_MAX_VPN_BYPASS_ROUTES: usize = 16;
pub const AF_INET: i32 = 2;
pub const AF_INET6: i32 = 10;
pub const DEFAULT_API_PORT: i32 = 9080;
pub const DEFAULT_HONK_API_PORT: i32 = 9090;
pub const DEFAULT_HONK_NATIVE_API_PORT: i32 = 9080;
pub const DEFAULT_API_HOST: &str = "127.0.0.1";
pub const ATP_RUN_DIR: &str = "run";
pub const ATP_PID_FILE: &str = "run/atpd.pid";
pub const ATP_LOG_FILE: &str = "run/atp.log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VpnBypassRoute {
    pub family: i32,
    pub addr: [u8; 16],
    pub prefix_len: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoreType {
    #[default]
    Auto,
    SingBox,
    Honk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResolvedCore {
    #[default]
    SingBox,
    Honk,
}

/// Per-core config files in the data dir: `honk.json` for honk-box and
/// `sing-box.json` for sing-box (not `honk-box.json`, and no longer one
/// shared `config.json`). Logically the two files share one body
/// (nodes/groups/rules/DNS) kept identical in both; physically each file
/// also carries its own core's fragment (API endpoint form, eBPF inbound
/// dialect, core-only fields), so switching cores swaps the config file
/// along with the binary.
///
/// Migration compat (chosen policy, mirrored by the KSU scripts):
/// - Legacy shared `config.json` is still read as a fallback when the
///   active core's own file is absent, always with a visible migration
///   warning. atpd never renames, rewrites, or deletes it.
/// - Legacy honk `config.dae` cannot be compat-read (honk-box only reads
///   JSON and atpd no longer parses dae syntax), so it fails preflight
///   with explicit migration steps instead. It is likewise never deleted.
pub const HONK_CONFIG_NAME: &str = "honk.json";
pub const SINGBOX_CONFIG_NAME: &str = "sing-box.json";
pub const LEGACY_SHARED_CONFIG_NAME: &str = "config.json";
pub const LEGACY_HONK_CONFIG_NAME: &str = "config.dae";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreSpec {
    pub display_name: &'static str,
    pub bin_name: &'static str,
    /// Pre-rename binary name still accepted during the compat window
    /// (beta.19 assets still ship `honk-core`); probed only when the
    /// primary name is absent, and always with a visible warning.
    pub legacy_bin_name: Option<&'static str>,
    pub conf_name: &'static str,
    pub log_name: &'static str,
    pub pid_name: &'static str,
    pub api_label: &'static str,
    pub summary_label: &'static str,
    pub datapath_desc: &'static str,
    pub summary_datapath: &'static str,
    pub default_api_port: i32,
}

const SINGBOX_SPEC: CoreSpec = CoreSpec {
    display_name: "sing-box",
    bin_name: "sing-box",
    legacy_bin_name: None,
    conf_name: SINGBOX_CONFIG_NAME,
    log_name: "sing-box.log",
    pid_name: "sing-box.pid",
    api_label: "Native API",
    summary_label: "sing-box:",
    datapath_desc: "sing-box owns the ebpf-in datapath",
    summary_datapath: "sing-box ebpf inbound",
    default_api_port: DEFAULT_API_PORT,
};

const HONK_SPEC: CoreSpec = CoreSpec {
    display_name: "honk-box",
    bin_name: "honk-box",
    legacy_bin_name: Some("honk-core"),
    conf_name: HONK_CONFIG_NAME,
    log_name: "honk-box.log",
    pid_name: "honk-box.pid",
    api_label: "Clash API",
    summary_label: "honk-box:",
    datapath_desc: "honk-box owns the eBPF datapath",
    summary_datapath: "honk-box eBPF datapath",
    default_api_port: DEFAULT_HONK_API_PORT,
};

impl ResolvedCore {
    pub const fn spec(self) -> &'static CoreSpec {
        match self {
            ResolvedCore::SingBox => &SINGBOX_SPEC,
            ResolvedCore::Honk => &HONK_SPEC,
        }
    }

    pub fn display_name(self) -> &'static str {
        self.spec().display_name
    }

    pub fn bin_name(self) -> &'static str {
        self.spec().bin_name
    }

    pub fn legacy_bin_name(self) -> Option<&'static str> {
        self.spec().legacy_bin_name
    }

    /// Per-core config file name in the data dir (`honk.json` /
    /// `sing-box.json`).
    pub fn conf_name(self) -> &'static str {
        self.spec().conf_name
    }

    /// `/proc/<pid>/comm` names accepted for this core. honk-box dual-recognizes
    /// the pre-rename `honk-core` during the compat window; sing-box only
    /// accepts its own name (no cross-core comm acceptance).
    pub fn accepts_comm(self, comm: &str) -> bool {
        comm == self.spec().bin_name || self.spec().legacy_bin_name == Some(comm)
    }

    pub fn default_api_port(self) -> i32 {
        self.spec().default_api_port
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HonkApiKind {
    #[default]
    Native,
    Clash,
}

impl HonkApiKind {
    pub fn default_port(self) -> i32 {
        match self {
            HonkApiKind::Native => DEFAULT_HONK_NATIVE_API_PORT,
            HonkApiKind::Clash => DEFAULT_HONK_API_PORT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreConfig {
    pub core_type: CoreType,
    pub honk_api_kind: HonkApiKind,
    pub ui_emoji_enabled: bool,
    pub log_timestamp: bool,
    pub data_dir: String,
    pub run_dir: String,
    pub core_user: String,
    pub core_group: String,
    pub pid_file: String,
    pub log_file: String,
    pub core_bin: String,
    pub core_config: String,
    pub core_log_file: String,
    pub ksu_prop_sync: bool,
    pub tcp_congestion: String,
    pub ipc_allowed_uid: Option<u32>,
    pub ipc_tcp_port: u16,
    pub ipc_secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceConfig {
    pub vpn_auto_mode: bool,
    pub vpn_target_mode: String,
    pub vpn_fallback_mode: String,
    pub vpn_bypass_routes: [VpnBypassRoute; ATP_MAX_VPN_BYPASS_ROUTES],
    pub vpn_bypass_route_count: usize,
    pub vpn_bypass_pref: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceConfig {
    pub restart_delay_sec: i32,
    pub start_timeout_sec: i32,
    pub stop_timeout_sec: i32,
    // Accepted for old atp.conf files; nothing uses it.
    pub grace_period_sec: i32,
    pub max_failures: i32,
    pub circuit_threshold: i32,
    pub circuit_cooldown_sec: i32,
    pub health_check_interval_ms: i32,
    pub args: String,
    pub env: String,
    pub singbox_args: String,
    pub honk_args: String,
    pub singbox_env: String,
    pub honk_env: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiConfig {
    pub port: i32,
    pub host: String,
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub core: CoreConfig,
    pub interface: InterfaceConfig,
    pub service: ServiceConfig,
    pub api: ApiConfig,
    pub(crate) auto_resolved_core: Option<ResolvedCore>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ConfigPresence {
    pub api_port: bool,
    pub api_host: bool,
    pub api_secret: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReloadChanges(pub u32);

impl ReloadChanges {
    pub const NONE: Self = Self(0);
    pub const HOT: Self = Self(1 << 0);
    pub const STATIC: Self = Self(1 << 1);
    pub const REQUIRES_RESTART: Self = Self(1 << 2);
    pub const CORE_RESTART: Self = Self(1 << 3);

    pub fn is_none(&self) -> bool {
        self.0 == 0
    }

    pub fn contains(&self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub fn bits(&self) -> u32 {
        self.0
    }
}

impl std::ops::BitOr for ReloadChanges {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for ReloadChanges {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl std::ops::BitAnd for ReloadChanges {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl std::ops::BitAndAssign for ReloadChanges {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadClassification {
    pub changes: ReloadChanges,
    pub changed_fields: String,
}

impl std::ops::Deref for ReloadClassification {
    type Target = ReloadChanges;
    fn deref(&self) -> &Self::Target {
        &self.changes
    }
}

impl std::ops::BitAnd<ReloadChanges> for ReloadClassification {
    type Output = ReloadChanges;
    fn bitand(self, rhs: ReloadChanges) -> ReloadChanges {
        self.changes & rhs
    }
}

impl std::ops::BitAnd<ReloadChanges> for &ReloadClassification {
    type Output = ReloadChanges;
    fn bitand(self, rhs: ReloadChanges) -> ReloadChanges {
        self.changes & rhs
    }
}

impl PartialEq<ReloadChanges> for ReloadClassification {
    fn eq(&self, other: &ReloadChanges) -> bool {
        &self.changes == other
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Parse {
        line: usize,
        key: Option<String>,
        reason: String,
    },
    Validation(String),
    NotFound(String),
    Io(std::io::Error),
    Json(String),
    InvalidArgument(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Parse {
                line,
                key: Some(key),
                reason,
            } => {
                write!(
                    f,
                    "Invalid configuration at line {} (key {}): {}",
                    line, key, reason
                )
            }
            ConfigError::Parse {
                line,
                key: None,
                reason,
            } => {
                write!(f, "Invalid configuration at line {}: {}", line, reason)
            }
            ConfigError::Validation(msg) => write!(f, "Configuration validation error: {}", msg),
            ConfigError::NotFound(path) => write!(f, "Configuration file not found: {}", path),
            ConfigError::Io(err) => write!(f, "I/O error: {}", err),
            ConfigError::Json(msg) => write!(f, "JSON configuration error: {}", msg),
            ConfigError::InvalidArgument(msg) => write!(f, "Invalid argument: {}", msg),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(err: std::io::Error) -> Self {
        if err.kind() == std::io::ErrorKind::NotFound {
            ConfigError::NotFound(err.to_string())
        } else {
            ConfigError::Io(err)
        }
    }
}

fn get_app_dir() -> String {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            if parent.file_name().and_then(|s| s.to_str()) == Some("bin") {
                if let Some(grandparent) = parent.parent() {
                    return grandparent.to_string_lossy().into_owned();
                }
            }
            return parent.to_string_lossy().into_owned();
        }
    }
    if Path::new("/data/adb/atp").exists() {
        return "/data/adb/atp".to_string();
    }
    ".".to_string()
}

fn get_default_group() -> String {
    #[cfg(target_os = "android")]
    {
        "net_admin".to_string()
    }
    #[cfg(not(target_os = "android"))]
    {
        if let Ok(content) = std::fs::read_to_string("/etc/group") {
            for line in content.lines() {
                if line.starts_with("net_admin:") {
                    return "net_admin".to_string();
                }
            }
        }
        "root".to_string()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            core: CoreConfig {
                core_type: CoreType::Auto,
                honk_api_kind: HonkApiKind::Native,
                ui_emoji_enabled: true,
                log_timestamp: true,
                data_dir: get_app_dir(),
                run_dir: ATP_RUN_DIR.to_string(),
                core_user: "root".to_string(),
                core_group: get_default_group(),
                pid_file: ATP_PID_FILE.to_string(),
                log_file: ATP_LOG_FILE.to_string(),
                core_bin: String::new(),
                core_config: String::new(),
                core_log_file: String::new(),
                ksu_prop_sync: true,
                tcp_congestion: "auto".to_string(),
                ipc_allowed_uid: None,
                ipc_tcp_port: 0,
                ipc_secret: String::new(),
            },
            interface: InterfaceConfig {
                vpn_auto_mode: true,
                vpn_target_mode: "Google VPN".to_string(),
                vpn_fallback_mode: "Rule".to_string(),
                vpn_bypass_routes: [VpnBypassRoute::default(); ATP_MAX_VPN_BYPASS_ROUTES],
                vpn_bypass_route_count: 0,
                vpn_bypass_pref: 12400,
            },
            service: ServiceConfig {
                restart_delay_sec: 2,
                start_timeout_sec: 30,
                stop_timeout_sec: 10,
                grace_period_sec: 3,
                max_failures: 5,
                circuit_threshold: 5,
                circuit_cooldown_sec: 60,
                health_check_interval_ms: 5000,
                args: String::new(),
                env: String::new(),
                singbox_args: String::new(),
                honk_args: String::new(),
                singbox_env: String::new(),
                honk_env: String::new(),
            },
            api: ApiConfig {
                port: DEFAULT_API_PORT,
                host: DEFAULT_API_HOST.to_string(),
                secret: String::new(),
            },
            auto_resolved_core: None,
        }
    }
}

fn apply_run_dir_defaults(cfg: &mut Config) -> Result<(), ConfigError> {
    if cfg.core.run_dir.is_empty() || cfg.core.run_dir == ATP_RUN_DIR {
        return Ok(());
    }

    if cfg.core.pid_file == ATP_PID_FILE {
        let new_pid = format!("{}/atpd.pid", cfg.core.run_dir);
        if new_pid.len() >= 4096 {
            return Err(ConfigError::Validation(
                "RUN_DIR leaves no room for default file paths".to_string(),
            ));
        }
        cfg.core.pid_file = new_pid;
    }
    if cfg.core.log_file == ATP_LOG_FILE {
        let new_log = format!("{}/atp.log", cfg.core.run_dir);
        if new_log.len() >= 4096 {
            return Err(ConfigError::Validation(
                "RUN_DIR leaves no room for default file paths".to_string(),
            ));
        }
        cfg.core.log_file = new_log;
    }
    Ok(())
}

fn apply_core_api_endpoint(
    cfg: &mut Config,
    presence: &ConfigPresence,
    listen_addr: Option<&str>,
    explicit_port: Option<i32>,
    secret: Option<&str>,
    source: &str,
) -> Result<(), ConfigError> {
    if let Some(raw) = listen_addr {
        let addr = raw.trim();
        if !addr.is_empty() {
            let host_part = if addr.starts_with('[') {
                let Some(end_bracket) = addr.find(']') else {
                    return Err(ConfigError::Validation(format!(
                        "invalid IPv6 API address in {}",
                        source
                    )));
                };
                if let Some(port_str) = addr[end_bracket + 1..].strip_prefix(':') {
                    let port: i32 = port_str.parse().map_err(|_| {
                        ConfigError::Validation(format!("invalid API port in {}", source))
                    })?;
                    if !validator::validate_port(port) {
                        return Err(ConfigError::Validation(format!(
                            "invalid API port in {}",
                            source
                        )));
                    }
                    if !presence.api_port {
                        cfg.api.port = port;
                    }
                }
                if !presence.api_host {
                    return Err(ConfigError::Validation(format!(
                        "IPv6 API address in {} requires explicit IPv4 API_HOST in atp.conf",
                        source
                    )));
                }
                ""
            } else if let Some(colon_pos) = addr.rfind(':') {
                let port: i32 = addr[colon_pos + 1..].parse().map_err(|_| {
                    ConfigError::Validation(format!("invalid API port in {}", source))
                })?;
                if !validator::validate_port(port) {
                    return Err(ConfigError::Validation(format!(
                        "invalid API port in {}",
                        source
                    )));
                }
                if !presence.api_port {
                    cfg.api.port = port;
                }
                &addr[..colon_pos]
            } else {
                addr
            };

            if !presence.api_host && !host_part.is_empty() && host_part != "0.0.0.0" {
                if host_part.len() >= 64 {
                    return Err(ConfigError::Validation(format!(
                        "API host too long in {}",
                        source
                    )));
                }
                cfg.api.host = host_part.to_string();
            }
        }
    }

    if let Some(port) = explicit_port {
        if !validator::validate_port(port) {
            return Err(ConfigError::Validation(format!(
                "invalid port in {}",
                source
            )));
        }
        if !presence.api_port {
            cfg.api.port = port;
        }
    }

    if !presence.api_secret {
        if let Some(sec) = secret {
            if sec.len() >= 128 {
                return Err(ConfigError::Validation(format!(
                    "secret too long in {}",
                    source
                )));
            }
            cfg.api.secret = sec.to_string();
        } else {
            cfg.api.secret.clear();
        }
    }

    Ok(())
}

/// Where the effective core config path came from. `LegacyShared` is the
/// migration-compat fallback and must always be announced, never silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreConfigSource {
    /// Explicit `CORE_CONFIG` override, used as-is for the active core.
    Override,
    /// The active core's own file (`honk.json` / `sing-box.json`).
    PerCore,
    /// Legacy shared `config.json`, read only because the per-core file
    /// is absent.
    LegacyShared,
}

/// Resolve the config file for `core`: `CORE_CONFIG` override first, then
/// the per-core file in the data dir, then legacy shared `config.json`
/// when the per-core file is absent (compat read; the caller warns).
/// When nothing exists the per-core path is returned so errors name the
/// file the user should create.
pub fn resolve_core_config_path(
    base_dir: &str,
    core_config_override: &str,
    core: ResolvedCore,
) -> (std::path::PathBuf, CoreConfigSource) {
    if !core_config_override.is_empty() {
        return (
            std::path::PathBuf::from(core_config_override),
            CoreConfigSource::Override,
        );
    }
    let base = Path::new(if base_dir.is_empty() { "." } else { base_dir });
    let per_core = base.join(core.conf_name());
    if per_core.exists() {
        return (per_core, CoreConfigSource::PerCore);
    }
    let legacy = base.join(LEGACY_SHARED_CONFIG_NAME);
    if legacy.exists() {
        return (legacy, CoreConfigSource::LegacyShared);
    }
    (per_core, CoreConfigSource::PerCore)
}

fn core_config_path(cfg: &Config, core: ResolvedCore) -> (std::path::PathBuf, CoreConfigSource) {
    resolve_core_config_path(&cfg.core.data_dir, &cfg.core.core_config, core)
}

fn is_legacy_dae_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dae"))
}

fn is_legacy_shared_config_path(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n == LEGACY_SHARED_CONFIG_NAME)
}

/// Read and parse the active core's config JSON (`honk.json` /
/// `sing-box.json`, a `CORE_CONFIG` override, or the legacy shared
/// `config.json` fallback). Returns `None` when the file is absent or
/// when `CORE_CONFIG` still points at a legacy `.dae` file (the caller
/// then applies defaults; preflight reports the migration error). The
/// returned label names the file actually read, for error messages.
fn read_core_config_json(
    cfg: &Config,
    core: ResolvedCore,
) -> Result<Option<(crate::utils::json::JsonValue, String)>, ConfigError> {
    let (conf_path, _source) = core_config_path(cfg, core);
    if is_legacy_dae_path(&conf_path) || !conf_path.exists() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(&conf_path)
        .map_err(|e| ConfigError::Json(format!("{}: {}", conf_path.display(), e)))?;
    let doc = crate::utils::json::parse_str(&content)
        .map_err(|e| ConfigError::Json(format!("{}: {}", conf_path.display(), e)))?;
    let label = conf_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| conf_path.to_string_lossy().into_owned());
    Ok(Some((doc, label)))
}

fn json_opt_str<'a>(
    obj: &'a crate::utils::json::JsonValue,
    key: &str,
    source: &str,
) -> Result<Option<&'a str>, ConfigError> {
    match obj.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| ConfigError::Validation(format!("invalid {} type in {}", key, source))),
    }
}

fn json_opt_bool(
    obj: &crate::utils::json::JsonValue,
    key: &str,
    source: &str,
) -> Result<Option<bool>, ConfigError> {
    match obj.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| ConfigError::Validation(format!("invalid {} type in {}", key, source))),
    }
}

/// sing-box-only fields that honk-box silently ignores (or, for
/// `services[].listen_port`, rejects) instead of erroring, per the
/// sing-box-alignment review. Returned as dotted paths for a visible
/// warning when they appear in the file honk-box is about to read
/// (`honk.json`, or a legacy shared `config.json` under compat read):
/// they belong in the `sing-box.json` fragment, not in honk-box's file.
pub fn honk_ignored_config_fields(root: &crate::utils::json::JsonValue) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut push = |name: &'static str| {
        if !out.contains(&name) {
            out.push(name);
        }
    };
    // Explicitly parsed-and-dropped top-level keys in honk-box.
    for key in ["ntp", "certificate", "network_namespaces"] {
        if root.get(key).is_some() {
            push(match key {
                "ntp" => "ntp",
                "certificate" => "certificate",
                _ => "network_namespaces",
            });
        }
    }
    if let Some(route) = root.get("route") {
        if route.get("default_domain_resolver").is_some() {
            push("route.default_domain_resolver");
        }
        if route.get("default_network_strategy").is_some() {
            push("route.default_network_strategy");
        }
        if let Some(rules) = route.get("rules").and_then(|v| v.as_array()) {
            for rule in rules {
                // Action-only rules are dropped whole by honk-box.
                if let Some(action) = rule.get("action").and_then(|v| v.as_str()) {
                    if matches!(action, "sniff" | "resolve" | "hijack-dns" | "route-options") {
                        push("route.rules[].action (action-only rule dropped)");
                    }
                }
            }
        }
    }
    if let Some(dns) = root.get("dns") {
        if dns.get("reverse_mapping").is_some() {
            push("dns.reverse_mapping");
        }
        if dns.get("independent_cache").is_some() {
            push("dns.independent_cache");
        }
    }
    if let Some(cache) = root.get("experimental").and_then(|e| e.get("cache_file")) {
        for (key, name) in [
            ("path", "experimental.cache_file.path"),
            ("cache_id", "experimental.cache_file.cache_id"),
            ("store_fakeip", "experimental.cache_file.store_fakeip"),
        ] {
            if cache.get(key).is_some() {
                push(name);
            }
        }
    }
    if let Some(inbounds) = root.get("inbounds").and_then(|v| v.as_array()) {
        for inbound in inbounds {
            // sing-box ebpf inbound nests local{}/shared{}; honk-box reads the
            // entry as its GlobalConfig carrier and ignores both objects.
            if inbound.get("type").and_then(|v| v.as_str()) == Some("ebpf")
                && (inbound.get("local").is_some() || inbound.get("shared").is_some())
            {
                push("inbounds[ebpf].local/shared");
            }
        }
    }
    if let Some(services) = root.get("services").and_then(|v| v.as_array()) {
        for svc in services {
            let ty = svc.get("type").and_then(|v| v.as_str());
            // sing-box splits listen/listen_port; honk-box native_api merges
            // them into listen="ip:port" and rejects listen_port outright.
            if matches!(ty, Some("api") | Some("native_api")) && svc.get("listen_port").is_some() {
                push("services[api].listen_port");
            }
        }
    }
    out
}

fn sync_from_singbox_json(cfg: &mut Config, presence: &ConfigPresence) -> Result<(), ConfigError> {
    let Some((doc, label)) = read_core_config_json(cfg, ResolvedCore::SingBox)? else {
        return Ok(());
    };
    let Some(root) = doc.as_object() else {
        return Ok(());
    };

    let mut api_service = None;
    if let Some(services) = root.get("services").and_then(|v| v.as_array()) {
        for svc in services {
            if svc.get("type").and_then(|t| t.as_str()) == Some("api") {
                api_service = Some(svc);
                break;
            }
        }
    }
    // TEMPORARY FALLBACK: top-level `api` / `experimental.api` are not
    // sing-box schema; kept only so pre-services configs still sync.
    if api_service.is_none() {
        api_service = root.get("api").filter(|v| v.as_object().is_some());
    }
    if api_service.is_none() {
        api_service = root
            .get("experimental")
            .and_then(|e| e.get("api"))
            .filter(|v| v.as_object().is_some());
    }

    if let Some(svc) = api_service {
        // sing-box form: listen is a bare IP, the port is listen_port.
        // TEMPORARY FALLBACK: a merged listen="ip:port" (honk-box form) is
        // also accepted here via apply_core_api_endpoint; sing-box itself
        // would not accept that entry, so do not rely on it in sing-box.json.
        let listen = json_opt_str(svc, "listen", &label)?;
        let explicit_port =
            match svc.get("listen_port").or_else(|| svc.get("port")) {
                Some(pv) => Some(pv.as_i64().and_then(|v| i32::try_from(v).ok()).ok_or_else(
                    || ConfigError::Validation(format!("invalid port type in {}", label)),
                )?),
                None => None,
            };
        let secret = json_opt_str(svc, "secret", &label)?;
        apply_core_api_endpoint(cfg, presence, listen, explicit_port, secret, &label)?;
    }
    Ok(())
}

struct HonkApiEndpoint {
    listen: Option<String>,
    secret: Option<String>,
}

fn honk_endpoint_from(
    obj: &crate::utils::json::JsonValue,
    listen_key: &str,
    source: &str,
) -> Result<HonkApiEndpoint, ConfigError> {
    Ok(HonkApiEndpoint {
        listen: json_opt_str(obj, listen_key, source)?.map(str::to_string),
        secret: json_opt_str(obj, "secret", source)?.map(str::to_string),
    })
}

/// Extract the honk-box control API endpoint from `honk.json` (or the
/// legacy shared `config.json` under compat read).
///
/// Semantic differences vs sing-box (alignment review §2.6): honk-box
/// `experimental.native_api.listen` and `services[api].listen` are merged
/// `"ip:port"` strings, while sing-box `services[api]` splits
/// `listen`/`listen_port`. A services entry carrying `listen_port` is
/// the sing-box form (it belongs in `sing-box.json`) and is NOT a
/// honk-box endpoint (honk-box would reject it); only merged-listen
/// entries count.
///
/// Precedence, highest first: native_api `enabled:true`, honk-form
/// services[api|native_api], clash_api `external_controller`, native_api
/// present with enabled unset, then default Native 9080. This preserves the
/// old .dae rule that a clash-only config selects Clash while an explicit
/// native_api selects Native.
fn sync_from_honk_json(cfg: &mut Config, presence: &ConfigPresence) -> Result<(), ConfigError> {
    let Some((doc, label)) = read_core_config_json(cfg, ResolvedCore::Honk)? else {
        cfg.core.honk_api_kind = HonkApiKind::Native;
        if !presence.api_port {
            cfg.api.port = HonkApiKind::Native.default_port();
        }
        return Ok(());
    };
    let Some(root) = doc.as_object() else {
        cfg.core.honk_api_kind = HonkApiKind::Native;
        if !presence.api_port {
            cfg.api.port = HonkApiKind::Native.default_port();
        }
        return Ok(());
    };

    let ignored = honk_ignored_config_fields(root);
    if !ignored.is_empty() {
        crate::log_warn!(
            "honk-box: {} contains sing-box-only field(s) honk-box silently ignores/rejects: {}; \
             they belong in the {} fragment, not in honk-box's file",
            label,
            ignored.join(", "),
            SINGBOX_CONFIG_NAME
        );
    }

    let experimental = root.get("experimental");
    let native_api = experimental.and_then(|e| e.get("native_api"));
    let clash_api = experimental.and_then(|e| e.get("clash_api"));

    let native_enabled = match native_api {
        Some(obj) => json_opt_bool(
            obj,
            "enabled",
            &format!("{} experimental.native_api", label),
        )?,
        None => None,
    };

    let mut service_endpoint = None;
    if let Some(services) = root.get("services").and_then(|v| v.as_array()) {
        for svc in services {
            let ty = svc.get("type").and_then(|v| v.as_str());
            if !matches!(ty, Some("api") | Some("native_api")) {
                continue;
            }
            if svc.get("listen_port").is_some() {
                continue; // sing-box-form entry; see doc comment above.
            }
            if json_opt_bool(svc, "enabled", &format!("{} services[api]", label))? == Some(false) {
                continue;
            }
            service_endpoint = Some(honk_endpoint_from(
                svc,
                "listen",
                &format!("{} services[api]", label),
            )?);
            break;
        }
    }

    let clash_endpoint = match clash_api {
        Some(obj) => {
            let ep = honk_endpoint_from(
                obj,
                "external_controller",
                &format!("{} experimental.clash_api", label),
            )?;
            ep.listen
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                .then_some(ep)
        }
        None => None,
    };

    let (kind, endpoint, source) = if native_enabled == Some(true) {
        (
            HonkApiKind::Native,
            Some(honk_endpoint_from(
                native_api.expect("enabled checked"),
                "listen",
                &format!("{} experimental.native_api", label),
            )?),
            format!("{} experimental.native_api", label),
        )
    } else if let Some(ep) = service_endpoint {
        // TEMPORARY FALLBACK: honk-box rewrites services[api] into
        // native_api with enabled defaulting true; if that conversion is
        // dropped upstream, this branch must go with it.
        (
            HonkApiKind::Native,
            Some(ep),
            format!("{} services[api]", label),
        )
    } else if let Some(ep) = clash_endpoint {
        (
            HonkApiKind::Clash,
            Some(ep),
            format!("{} experimental.clash_api", label),
        )
    } else if let Some(obj) = native_api.filter(|_| native_enabled != Some(false)) {
        (
            HonkApiKind::Native,
            Some(honk_endpoint_from(
                obj,
                "listen",
                &format!("{} experimental.native_api", label),
            )?),
            format!("{} experimental.native_api", label),
        )
    } else {
        // TEMPORARY FALLBACK: no API section at all (or native_api disabled
        // with no clash_api) assumes the honk-box Native default 9080, as
        // the old .dae sync did; health checks fail visibly if it is off.
        (HonkApiKind::Native, None, label.clone())
    };

    cfg.core.honk_api_kind = kind;
    if !presence.api_port {
        cfg.api.port = kind.default_port();
    }
    if let Some(ep) = endpoint {
        apply_core_api_endpoint(
            cfg,
            presence,
            ep.listen.as_deref(),
            None,
            ep.secret.as_deref(),
            &source,
        )?;
    }
    Ok(())
}

/// Outcome of `CORE_TYPE=auto` selection, with the reason for the log line.
/// This is the single canonical auto rule; the KSU shell scripts must mirror
/// it exactly instead of re-deriving their own (they previously diverged:
/// Rust picked honk while shell picked sing-box with both cores installed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoCoreDecision {
    pub core: ResolvedCore,
    pub reason: String,
    /// True when the choice is a fallback the user should see (both cores
    /// installed, legacy names, or nothing installed), never silent.
    pub warning: bool,
}

impl Config {
    /// Canonical `CORE_TYPE=auto` rule. Probe order:
    /// 1. `CORE_BIN` override name: `honk-box`/`honk-core`/`honk*` -> honk-box,
    ///    `sing-box*` -> sing-box. An unrecognized name falls through.
    /// 2. `CORE_CONFIG` override name: `honk.json` -> honk-box,
    ///    `sing-box.json` -> sing-box, legacy `.dae` -> honk-box (migration
    ///    warning). Legacy shared `config.json` and custom names carry no
    ///    core signal and fall through.
    /// 3. Binaries in `<data_dir>/bin/`: both installed -> honk-box
    ///    (priority kept; shell mirrors this rule; set
    ///    `CORE_TYPE=sing-box` to switch); only honk-box (or legacy
    ///    honk-core) -> honk-box; only sing-box -> sing-box.
    /// 4. No binary: config files decide, `honk.json` before
    ///    `sing-box.json` (same honk-box-first priority as binaries);
    ///    then legacy `config.dae` -> honk-box (migration warning;
    ///    preflight then fails visibly).
    /// 5. Nothing found (or only legacy shared `config.json`, which names
    ///    no core) -> sing-box default, logged as a warning fallback.
    fn compute_auto_core(&self) -> AutoCoreDecision {
        let base_dir = if self.core.data_dir.is_empty() {
            "."
        } else {
            &self.core.data_dir
        };
        let base = Path::new(base_dir);

        if !self.core.core_bin.is_empty() {
            let name = Path::new(&self.core.core_bin)
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if name.contains("honk-box") {
                return AutoCoreDecision {
                    core: ResolvedCore::Honk,
                    reason: format!("CORE_BIN={} names honk-box", self.core.core_bin),
                    warning: false,
                };
            }
            if name.contains("honk-core") {
                return AutoCoreDecision {
                    core: ResolvedCore::Honk,
                    reason: format!(
                        "CORE_BIN={} uses legacy name honk-core; rename it to honk-box",
                        self.core.core_bin
                    ),
                    warning: true,
                };
            }
            if name.contains("sing-box") {
                return AutoCoreDecision {
                    core: ResolvedCore::SingBox,
                    reason: format!("CORE_BIN={} names sing-box", self.core.core_bin),
                    warning: false,
                };
            }
            if name.contains("honk") {
                return AutoCoreDecision {
                    core: ResolvedCore::Honk,
                    reason: format!("CORE_BIN={} names honk", self.core.core_bin),
                    warning: false,
                };
            }
        }

        if !self.core.core_config.is_empty() {
            let conf_path = Path::new(&self.core.core_config);
            let name = conf_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name == HONK_CONFIG_NAME {
                return AutoCoreDecision {
                    core: ResolvedCore::Honk,
                    reason: format!(
                        "CORE_CONFIG={} is the honk-box config",
                        self.core.core_config
                    ),
                    warning: false,
                };
            }
            if name == SINGBOX_CONFIG_NAME {
                return AutoCoreDecision {
                    core: ResolvedCore::SingBox,
                    reason: format!(
                        "CORE_CONFIG={} is the sing-box config",
                        self.core.core_config
                    ),
                    warning: false,
                };
            }
            if is_legacy_dae_path(conf_path) {
                return AutoCoreDecision {
                    core: ResolvedCore::Honk,
                    reason: format!(
                        "CORE_CONFIG={} is a legacy .dae config; migrate it to {}",
                        self.core.core_config, HONK_CONFIG_NAME
                    ),
                    warning: true,
                };
            }
        }

        let honk_box_bin = base.join("bin").join("honk-box").exists();
        let legacy_honk_bin = base.join("bin").join("honk-core").exists();
        let sing_box_bin = base.join("bin").join("sing-box").exists();
        let honk_present = honk_box_bin || legacy_honk_bin;
        let honk_json = base.join(HONK_CONFIG_NAME).exists();
        let singbox_json = base.join(SINGBOX_CONFIG_NAME).exists();
        let legacy_json = base.join(LEGACY_SHARED_CONFIG_NAME).exists();
        let legacy_dae = base.join(LEGACY_HONK_CONFIG_NAME).exists();
        // The chosen core will have to compat-read the legacy shared file
        // (or fail on config.dae): that must be a visible warning.
        let honk_compat = !honk_json && (legacy_json || legacy_dae);
        let singbox_compat = !singbox_json && legacy_json;

        if honk_present && sing_box_bin {
            return AutoCoreDecision {
                core: ResolvedCore::Honk,
                reason: "both sing-box and honk-box binaries installed; auto priority is \
                         honk-box (set CORE_TYPE=sing-box to use sing-box)"
                    .to_string(),
                warning: honk_compat,
            };
        }
        if honk_present {
            let legacy_only = !honk_box_bin && legacy_honk_bin;
            return AutoCoreDecision {
                core: ResolvedCore::Honk,
                reason: if legacy_only {
                    "only legacy bin/honk-core installed; rename it to bin/honk-box".to_string()
                } else {
                    "only bin/honk-box installed".to_string()
                },
                warning: legacy_only || honk_compat,
            };
        }
        if sing_box_bin {
            return AutoCoreDecision {
                core: ResolvedCore::SingBox,
                reason: "only bin/sing-box installed".to_string(),
                warning: singbox_compat || (legacy_dae && !singbox_json && !legacy_json),
            };
        }
        // No binary: per-core config files decide, honk.json first.
        if honk_json {
            return AutoCoreDecision {
                core: ResolvedCore::Honk,
                reason: format!(
                    "no core binary installed but {} found (probed before {}); \
                     install bin/honk-box",
                    HONK_CONFIG_NAME, SINGBOX_CONFIG_NAME
                ),
                warning: true,
            };
        }
        if singbox_json {
            return AutoCoreDecision {
                core: ResolvedCore::SingBox,
                reason: format!(
                    "no core binary installed but {} found; install bin/sing-box",
                    SINGBOX_CONFIG_NAME
                ),
                warning: true,
            };
        }
        if legacy_dae && !legacy_json {
            return AutoCoreDecision {
                core: ResolvedCore::Honk,
                reason: format!(
                    "no core binary installed but legacy {} found; install bin/honk-box and \
                     migrate {} to {}",
                    LEGACY_HONK_CONFIG_NAME, LEGACY_HONK_CONFIG_NAME, HONK_CONFIG_NAME
                ),
                warning: true,
            };
        }
        AutoCoreDecision {
            core: ResolvedCore::SingBox,
            reason: if legacy_json {
                format!(
                    "no core binary found in bin/ and only legacy shared {} present, which \
                     names no core; falling back to sing-box (install a core binary, or split \
                     {} into {} + {} and set CORE_TYPE explicitly)",
                    LEGACY_SHARED_CONFIG_NAME,
                    LEGACY_SHARED_CONFIG_NAME,
                    HONK_CONFIG_NAME,
                    SINGBOX_CONFIG_NAME
                )
            } else {
                "no core binary found in bin/; falling back to sing-box \
                 (install bin/sing-box or bin/honk-box, or set CORE_TYPE explicitly)"
                    .to_string()
            },
            warning: true,
        }
    }

    /// Resolve active proxy core (`SingBox` or `Honk`) from `CORE_TYPE` and latched auto-detection.
    pub fn resolved_core(&self) -> ResolvedCore {
        match self.core.core_type {
            CoreType::SingBox => ResolvedCore::SingBox,
            CoreType::Honk => ResolvedCore::Honk,
            CoreType::Auto => self
                .auto_resolved_core
                .unwrap_or_else(|| self.compute_auto_core().core),
        }
    }

    pub fn effective_service_args(&self) -> &str {
        match self.resolved_core() {
            ResolvedCore::SingBox if !self.service.singbox_args.is_empty() => {
                &self.service.singbox_args
            }
            ResolvedCore::Honk if !self.service.honk_args.is_empty() => &self.service.honk_args,
            _ => &self.service.args,
        }
    }

    pub fn effective_service_env(&self) -> &str {
        match self.resolved_core() {
            ResolvedCore::SingBox if !self.service.singbox_env.is_empty() => {
                &self.service.singbox_env
            }
            ResolvedCore::Honk if !self.service.honk_env.is_empty() => &self.service.honk_env,
            _ => &self.service.env,
        }
    }

    /// Active control API dialect for `honk-box` (`Native` `/api/v1/*` or `Clash` REST).
    pub fn honk_api_kind(&self) -> HonkApiKind {
        self.core.honk_api_kind
    }

    fn finalize_loaded(&mut self, presence: &ConfigPresence) -> Result<(), ConfigError> {
        apply_run_dir_defaults(self)?;
        if self.core.core_type == CoreType::Auto {
            let decision = self.compute_auto_core();
            self.auto_resolved_core = Some(decision.core);
            if decision.warning {
                crate::log_warn!(
                    "CORE_TYPE=auto: selected {}: {}",
                    decision.core.display_name(),
                    decision.reason
                );
            } else {
                crate::log_info!(
                    "CORE_TYPE=auto: selected {}: {}",
                    decision.core.display_name(),
                    decision.reason
                );
            }
        }
        self.warn_legacy_layout();
        match self.resolved_core() {
            ResolvedCore::Honk => sync_from_honk_json(self, presence)?,
            ResolvedCore::SingBox => sync_from_singbox_json(self, presence)?,
        }
        validator::config_validate_values(self)?;
        Ok(())
    }

    /// Visible migration hints for legacy layouts (pre-rename honk binary,
    /// legacy shared `config.json`, legacy `config.dae`). Old files are
    /// never renamed, rewritten, or deleted here: they are the
    /// live-switch rollback landing spot until the user migrates them.
    /// The compat policy is: `config.json` is read as a fallback with
    /// this warning when the per-core file is absent; `config.dae`
    /// cannot be read at all and fails preflight with migration steps.
    fn warn_legacy_layout(&self) {
        let base_dir = if self.core.data_dir.is_empty() {
            "."
        } else {
            &self.core.data_dir
        };
        let base = Path::new(base_dir);
        let core = self.resolved_core();

        if core == ResolvedCore::Honk {
            if self.core.core_bin.is_empty() {
                if !base.join("bin").join("honk-box").exists()
                    && base.join("bin").join("honk-core").exists()
                {
                    crate::log_warn!(
                        "honk-box: using legacy binary bin/honk-core; rename it to bin/honk-box \
                         (honk-core is accepted only during the compat window)"
                    );
                }
            } else if Path::new(&self.core.core_bin)
                .file_name()
                .is_some_and(|n| n == "honk-core")
            {
                crate::log_warn!(
                    "honk-box: CORE_BIN={} uses legacy name honk-core; rename it to honk-box",
                    self.core.core_bin
                );
            }
        }

        if !self.core.core_config.is_empty() {
            let override_path = Path::new(&self.core.core_config);
            if is_legacy_dae_path(override_path) {
                crate::log_warn!(
                    "{}: CORE_CONFIG={} is a legacy .dae config and cannot be read; convert it \
                     to sing-box-style JSON as {} (shared body + honk-box fragment), update or \
                     unset CORE_CONFIG, and keep the .dae file as backup (left untouched)",
                    core.display_name(),
                    self.core.core_config,
                    HONK_CONFIG_NAME
                );
            } else if is_legacy_shared_config_path(override_path) {
                crate::log_warn!(
                    "{}: CORE_CONFIG={} uses the legacy shared config name; it is read for \
                     compat, but migrate by splitting it into {} (honk-box) + {} (sing-box) \
                     and unsetting CORE_CONFIG (the old file is left untouched, never \
                     renamed or deleted by atpd)",
                    core.display_name(),
                    self.core.core_config,
                    HONK_CONFIG_NAME,
                    SINGBOX_CONFIG_NAME
                );
            } else {
                let name = override_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let other = match core {
                    ResolvedCore::Honk => SINGBOX_CONFIG_NAME,
                    ResolvedCore::SingBox => HONK_CONFIG_NAME,
                };
                if name == other {
                    crate::log_warn!(
                        "{}: CORE_CONFIG={} names the other core's config file; it is used \
                         as-is for {} (unset CORE_CONFIG to use per-core {} / {})",
                        core.display_name(),
                        self.core.core_config,
                        core.display_name(),
                        HONK_CONFIG_NAME,
                        SINGBOX_CONFIG_NAME
                    );
                }
            }
            return;
        }

        let per_core = base.join(core.conf_name());
        let legacy_json = base.join(LEGACY_SHARED_CONFIG_NAME);
        let legacy_dae = base.join(LEGACY_HONK_CONFIG_NAME);
        if per_core.exists() {
            if legacy_json.exists() {
                crate::log_warn!(
                    "{}: legacy shared {} also exists but {} takes precedence; {} is no \
                     longer read and is left untouched (delete it yourself once both \
                     per-core files are verified)",
                    core.display_name(),
                    LEGACY_SHARED_CONFIG_NAME,
                    core.conf_name(),
                    LEGACY_SHARED_CONFIG_NAME
                );
            }
        } else if legacy_json.exists() {
            crate::log_warn!(
                "{}: {} not found; compat-reading legacy shared {} instead. Migrate by \
                 splitting {} into {} (honk-box) + {} (sing-box): shared body in both, \
                 core-specific fragment in each. The old file is left untouched, never \
                 renamed or deleted by atpd",
                core.display_name(),
                core.conf_name(),
                LEGACY_SHARED_CONFIG_NAME,
                LEGACY_SHARED_CONFIG_NAME,
                HONK_CONFIG_NAME,
                SINGBOX_CONFIG_NAME
            );
        } else if legacy_dae.exists() {
            crate::log_warn!(
                "{}: {} not found but legacy {} exists; {} cannot be read (honk-box reads \
                 JSON only). Convert {} to sing-box-style JSON as {} (shared body + \
                 honk-box fragment); the old file is left untouched as backup",
                core.display_name(),
                core.conf_name(),
                LEGACY_HONK_CONFIG_NAME,
                LEGACY_HONK_CONFIG_NAME,
                LEGACY_HONK_CONFIG_NAME,
                HONK_CONFIG_NAME
            );
        }
    }

    fn load_inner(path_ref: &Path, require_exists: bool) -> Result<Self, ConfigError> {
        if path_ref.as_os_str().is_empty() {
            return Err(ConfigError::InvalidArgument(
                "empty configuration path".to_string(),
            ));
        }
        if require_exists && !path_ref.exists() {
            return Err(ConfigError::NotFound(
                path_ref.to_string_lossy().into_owned(),
            ));
        }
        let mut cfg = Config::default();
        let mut presence = ConfigPresence::default();
        atp_conf::parse_file(path_ref, &mut cfg, &mut presence)?;
        cfg.finalize_loaded(&presence)?;
        Ok(cfg)
    }

    pub fn load_optional_in_dir(
        path_ref: &Path,
        default_data_dir: &Path,
    ) -> Result<Self, ConfigError> {
        let mut cfg = Config::default();
        if !default_data_dir.as_os_str().is_empty() {
            cfg.core.data_dir = default_data_dir.to_string_lossy().into_owned();
        }
        let mut presence = ConfigPresence::default();
        if path_ref.exists() {
            atp_conf::parse_file(path_ref, &mut cfg, &mut presence)?;
        }
        cfg.finalize_loaded(&presence)?;
        Ok(cfg)
    }

    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, ConfigError> {
        Self::load_inner(path.as_ref(), false)
    }

    pub fn prepare_reload<P: AsRef<Path>>(source_path: P) -> Result<Self, ConfigError> {
        Self::load_inner(source_path.as_ref(), true)
    }
}

pub fn load<P: AsRef<Path>>(path: P) -> Result<Config, ConfigError> {
    Config::load(path)
}

pub fn prepare_reload<P: AsRef<Path>>(source_path: P) -> Result<Config, ConfigError> {
    Config::prepare_reload(source_path)
}

pub fn classify_reload(current: &Config, candidate: &Config) -> ReloadClassification {
    let mut changes = ReloadChanges::NONE;
    let mut restart_fields = Vec::new();

    if current.core.ui_emoji_enabled != candidate.core.ui_emoji_enabled {
        changes |= ReloadChanges::HOT;
    }
    if current.core.tcp_congestion != candidate.core.tcp_congestion {
        changes |= ReloadChanges::HOT;
    }
    if current.service.start_timeout_sec != candidate.service.start_timeout_sec {
        changes |= ReloadChanges::HOT;
    }
    if current.service.stop_timeout_sec != candidate.service.stop_timeout_sec {
        changes |= ReloadChanges::HOT;
    }
    if current.service.max_failures != candidate.service.max_failures {
        changes |= ReloadChanges::HOT;
    }
    if current.service.health_check_interval_ms != candidate.service.health_check_interval_ms {
        changes |= ReloadChanges::HOT;
    }

    if current.core.log_timestamp != candidate.core.log_timestamp {
        changes |= ReloadChanges::STATIC;
    }
    if current.service.restart_delay_sec != candidate.service.restart_delay_sec {
        changes |= ReloadChanges::STATIC;
    }
    if current.service.grace_period_sec != candidate.service.grace_period_sec {
        changes |= ReloadChanges::STATIC;
    }

    if current.core.core_type != candidate.core.core_type
        || current.resolved_core() != candidate.resolved_core()
    {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("CORE_TYPE");
    }
    if current.core.honk_api_kind != candidate.core.honk_api_kind {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("HONK_API_KIND");
    }
    if current.core.data_dir != candidate.core.data_dir {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("DATA_DIR");
    }
    if current.core.run_dir != candidate.core.run_dir {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("RUN_DIR");
    }
    if current.core.pid_file != candidate.core.pid_file {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("PID_FILE");
    }
    if current.core.log_file != candidate.core.log_file {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("LOG_FILE");
    }
    if current.core.core_bin != candidate.core.core_bin {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("CORE_BIN");
    }
    if current.core.core_config != candidate.core.core_config {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("CORE_CONFIG");
    }
    if current.core.core_log_file != candidate.core.core_log_file {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("CORE_LOG_FILE");
    }
    if current.core.ksu_prop_sync != candidate.core.ksu_prop_sync {
        changes |= ReloadChanges::HOT;
    }
    if current.core.ipc_allowed_uid != candidate.core.ipc_allowed_uid {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("IPC_ALLOWED_UID");
    }
    if current.core.ipc_tcp_port != candidate.core.ipc_tcp_port {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("IPC_TCP_PORT");
    }
    if current.core.ipc_secret != candidate.core.ipc_secret {
        changes |= ReloadChanges::REQUIRES_RESTART;
        restart_fields.push("IPC_SECRET");
    }
    if current.core.core_user != candidate.core.core_user
        || current.core.core_group != candidate.core.core_group
    {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("CORE_USER_GROUP");
    }
    if current.effective_service_args() != candidate.effective_service_args() {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("SERVICE_ARGS");
    }
    if current.effective_service_env() != candidate.effective_service_env() {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("SERVICE_ENV");
    }
    if current.api.host != candidate.api.host {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("API_HOST");
    }
    if current.api.port != candidate.api.port {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("API_PORT");
    }
    if current.api.secret != candidate.api.secret {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("API_SECRET");
    }
    if current.interface.vpn_auto_mode != candidate.interface.vpn_auto_mode {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("VPN_AUTO_MODE");
    }
    if current.interface.vpn_target_mode != candidate.interface.vpn_target_mode {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("VPN_TARGET_MODE");
    }
    if current.interface.vpn_fallback_mode != candidate.interface.vpn_fallback_mode {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("VPN_FALLBACK_MODE");
    }

    if current.interface.vpn_bypass_route_count != candidate.interface.vpn_bypass_route_count
        || current.interface.vpn_bypass_routes != candidate.interface.vpn_bypass_routes
    {
        changes |= ReloadChanges::HOT;
    }
    if current.interface.vpn_bypass_pref != candidate.interface.vpn_bypass_pref {
        changes |= ReloadChanges::HOT;
    }

    if current.service.circuit_threshold != candidate.service.circuit_threshold {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("SERVICE_CIRCUIT_THRESHOLD");
    }
    if current.service.circuit_cooldown_sec != candidate.service.circuit_cooldown_sec {
        changes |= ReloadChanges::CORE_RESTART;
        restart_fields.push("SERVICE_CIRCUIT_COOLDOWN");
    }

    ReloadClassification {
        changes,
        changed_fields: restart_fields.join(", "),
    }
}
