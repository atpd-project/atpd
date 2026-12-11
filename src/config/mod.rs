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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreSpec {
    pub display_name: &'static str,
    pub bin_name: &'static str,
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
    conf_name: "config.json",
    log_name: "sing-box.log",
    pid_name: "sing-box.pid",
    api_label: "Native API",
    summary_label: "sing-box:",
    datapath_desc: "sing-box owns the ebpf-in datapath",
    summary_datapath: "sing-box ebpf inbound",
    default_api_port: DEFAULT_API_PORT,
};

const HONK_SPEC: CoreSpec = CoreSpec {
    display_name: "honk",
    bin_name: "honk-core",
    conf_name: "config.dae",
    log_name: "honk.log",
    pid_name: "honk.pid",
    api_label: "Clash API",
    summary_label: "honk:    ",
    datapath_desc: "honk owns the eBPF datapath",
    summary_datapath: "honk eBPF datapath",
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

fn sync_from_singbox_json(cfg: &mut Config, presence: &ConfigPresence) -> Result<(), ConfigError> {
    let conf_path = if !cfg.core.core_config.is_empty() {
        std::path::PathBuf::from(&cfg.core.core_config)
    } else {
        Path::new(&cfg.core.data_dir).join("config.json")
    };
    if !conf_path.exists() {
        return Ok(());
    }

    let content = std::fs::read_to_string(&conf_path)
        .map_err(|e| ConfigError::Json(format!("{}: {}", conf_path.display(), e)))?;

    let doc = match crate::utils::json::parse_str(&content) {
        Ok(v) => v,
        Err(e) => return Err(ConfigError::Json(e.to_string())),
    };

    let root = match doc.as_object() {
        Some(r) => r,
        None => return Ok(()),
    };

    let mut api_service = None;

    if let Some(services) = root.get("services").and_then(|v| v.as_array()) {
        for svc in services {
            if let Some(svc_obj) = svc.as_object() {
                if svc_obj.get("type").and_then(|t| t.as_str()) == Some("api") {
                    api_service = Some(svc_obj);
                    break;
                }
            }
        }
    }

    if api_service.is_none() {
        if let Some(top_api) = root.get("api").and_then(|v| v.as_object()) {
            api_service = Some(top_api);
        }
    }

    if api_service.is_none() {
        if let Some(exp_api) = root
            .get("experimental")
            .and_then(|e| e.get("api"))
            .and_then(|v| v.as_object())
        {
            api_service = Some(exp_api);
        }
    }

    if let Some(svc) = api_service {
        let listen = svc.get("listen").and_then(|v| v.as_str());
        let explicit_port =
            match svc.get("listen_port").or_else(|| svc.get("port")) {
                Some(pv) => Some(pv.as_i64().and_then(|v| i32::try_from(v).ok()).ok_or_else(
                    || ConfigError::Validation("invalid port type in config.json".to_string()),
                )?),
                None => None,
            };
        let secret = match svc.get("secret") {
            Some(sv) => Some(sv.as_str().ok_or_else(|| {
                ConfigError::Validation("invalid secret type in config.json".to_string())
            })?),
            None => None,
        };
        apply_core_api_endpoint(cfg, presence, listen, explicit_port, secret, "config.json")?;
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DaeTok {
    LBrace,
    RBrace,
    Newline,
    Assign,
    Atom(bool), // quoted
}

fn lex_dae(src: &str) -> Vec<(DaeTok, String)> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        // Any ASCII whitespace (incl. \x0c): the atom loop below would otherwise make no progress.
        if b.is_ascii_whitespace() && b != b'\n' {
            i += 1;
            continue;
        }
        if b == b'\n' || b == b';' {
            out.push((DaeTok::Newline, String::new()));
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'{' {
            out.push((DaeTok::LBrace, String::new()));
            i += 1;
            continue;
        }
        if b == b'}' {
            out.push((DaeTok::RBrace, String::new()));
            i += 1;
            continue;
        }
        if b == b':' || b == b'=' {
            out.push((DaeTok::Assign, String::new()));
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            let quote = b;
            i += 1;
            let mut val = String::new();
            while i < bytes.len() && bytes[i] != quote {
                if quote == b'"' && bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                let ch = src[i..].chars().next().unwrap_or('\0');
                val.push(ch);
                i += ch.len_utf8();
            }
            if i < bytes.len() && bytes[i] == quote {
                i += 1;
            }
            out.push((DaeTok::Atom(true), val));
            continue;
        }

        let start = i;
        while i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_whitespace() || matches!(c, b'{' | b'}' | b';' | b'#' | b'\'' | b'"') {
                break;
            }
            if c == b'/' && i + 1 < bytes.len() && (bytes[i + 1] == b'/' || bytes[i + 1] == b'*') {
                break;
            }
            // Unspaced `key:value` for the keys we read (values keep host:port intact).
            if c == b':'
                && matches!(
                    &src[start..i],
                    "external_controller" | "secret" | "enabled" | "listen"
                )
            {
                break;
            }
            // Stop at ':' when it acts as key:value separator (not inside host:port or scheme://)
            if c == b':'
                && (i + 1 >= bytes.len()
                    || bytes[i + 1].is_ascii_whitespace()
                    || matches!(bytes[i + 1], b'\'' | b'"'))
            {
                break;
            }
            if c == b'=' {
                break;
            }
            i += 1;
        }
        if i > start {
            out.push((DaeTok::Atom(false), src[start..i].to_string()));
        }
    }
    out
}

#[derive(Debug, Default)]
struct DaeApiConfig {
    native_enabled: Option<bool>,
    native_listen: Option<String>,
    native_secret: Option<String>,
    clash_controller: Option<String>,
    clash_secret: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DaeExpSection {
    None,
    NativeApi,
    ClashApi,
}

fn extract_dae_api(content: &str) -> DaeApiConfig {
    let tokens = lex_dae(content);
    let mut depth: usize = 0;
    let mut in_experimental = false;
    let mut section = DaeExpSection::None;
    let mut out = DaeApiConfig::default();
    let mut idx = 0;

    while idx < tokens.len() {
        match &tokens[idx] {
            (DaeTok::LBrace, _) => {
                depth += 1;
                idx += 1;
            }
            (DaeTok::RBrace, _) => {
                if depth == 2 && section != DaeExpSection::None {
                    section = DaeExpSection::None;
                } else if depth == 1 && in_experimental {
                    in_experimental = false;
                }
                depth = depth.saturating_sub(1);
                idx += 1;
            }
            (DaeTok::Atom(false), key) => {
                let mut brace_idx = idx + 1;
                while matches!(tokens.get(brace_idx), Some((DaeTok::Newline, _))) {
                    brace_idx += 1;
                }
                let next_is_lbrace = matches!(tokens.get(brace_idx), Some((DaeTok::LBrace, _)));
                if depth == 0 && key == "experimental" && next_is_lbrace {
                    in_experimental = true;
                    depth = 1;
                    idx = brace_idx + 1;
                    continue;
                }
                if depth == 1 && in_experimental && next_is_lbrace {
                    if key == "native_api" {
                        section = DaeExpSection::NativeApi;
                        depth = 2;
                        idx = brace_idx + 1;
                        continue;
                    }
                    if key == "clash_api" {
                        section = DaeExpSection::ClashApi;
                        depth = 2;
                        idx = brace_idx + 1;
                        continue;
                    }
                }
                if depth == 2 && section != DaeExpSection::None {
                    let is_target_key = match section {
                        DaeExpSection::NativeApi => {
                            matches!(key.as_str(), "enabled" | "listen" | "secret")
                        }
                        DaeExpSection::ClashApi => {
                            matches!(key.as_str(), "external_controller" | "secret")
                        }
                        DaeExpSection::None => false,
                    };
                    if is_target_key {
                        let mut val_idx = idx + 1;
                        while matches!(tokens.get(val_idx), Some((DaeTok::Assign, _))) {
                            val_idx += 1;
                        }
                        if let Some((DaeTok::Atom(_), val)) = tokens.get(val_idx) {
                            match (section, key.as_str()) {
                                (DaeExpSection::NativeApi, "enabled") => {
                                    if val.eq_ignore_ascii_case("true") {
                                        out.native_enabled = Some(true);
                                    } else if val.eq_ignore_ascii_case("false") {
                                        out.native_enabled = Some(false);
                                    }
                                }
                                (DaeExpSection::NativeApi, "listen") => {
                                    out.native_listen = Some(val.clone());
                                }
                                (DaeExpSection::NativeApi, "secret") => {
                                    out.native_secret = Some(val.clone());
                                }
                                (DaeExpSection::ClashApi, "external_controller") => {
                                    out.clash_controller = Some(val.clone());
                                }
                                (DaeExpSection::ClashApi, "secret") => {
                                    out.clash_secret = Some(val.clone());
                                }
                                _ => {}
                            }
                            idx = val_idx + 1;
                            continue;
                        }
                    }
                }
                idx += 1;
            }
            _ => idx += 1,
        }
    }

    out
}

fn sync_from_honk_dae(cfg: &mut Config, presence: &ConfigPresence) -> Result<(), ConfigError> {
    let conf_path = if !cfg.core.core_config.is_empty() {
        std::path::PathBuf::from(&cfg.core.core_config)
    } else {
        let base_dir = if cfg.core.data_dir.is_empty() {
            "."
        } else {
            &cfg.core.data_dir
        };
        Path::new(base_dir).join("config.dae")
    };
    if !conf_path.exists() {
        cfg.core.honk_api_kind = HonkApiKind::Native;
        if !presence.api_port {
            cfg.api.port = HonkApiKind::Native.default_port();
        }
        return Ok(());
    }

    let content = std::fs::read_to_string(&conf_path)
        .map_err(|e| ConfigError::Validation(format!("{}: {}", conf_path.display(), e)))?;

    let dae = extract_dae_api(&content);
    let has_clash_controller = dae
        .clash_controller
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let api_kind = if dae.native_enabled == Some(true) || !has_clash_controller {
        HonkApiKind::Native
    } else {
        HonkApiKind::Clash
    };

    cfg.core.honk_api_kind = api_kind;
    if !presence.api_port {
        cfg.api.port = api_kind.default_port();
    }

    match api_kind {
        HonkApiKind::Native => {
            if dae.native_enabled != Some(false) {
                apply_core_api_endpoint(
                    cfg,
                    presence,
                    dae.native_listen.as_deref(),
                    None,
                    dae.native_secret.as_deref(),
                    "config.dae",
                )?;
            }
        }
        HonkApiKind::Clash => {
            apply_core_api_endpoint(
                cfg,
                presence,
                dae.clash_controller.as_deref(),
                None,
                dae.clash_secret.as_deref(),
                "config.dae",
            )?;
        }
    }

    Ok(())
}

impl Config {
    fn compute_auto_core(&self) -> ResolvedCore {
        let base_dir = if self.core.data_dir.is_empty() {
            "."
        } else {
            &self.core.data_dir
        };
        let base = Path::new(base_dir);
        // CORE_BIN/CORE_CONFIG overrides replace the data_dir probes; they are judged by name.
        let (honk_bin, sb_bin) = if self.core.core_bin.is_empty() {
            (
                base.join("bin").join("honk-core").exists(),
                base.join("bin").join("sing-box").exists(),
            )
        } else {
            let name = Path::new(&self.core.core_bin)
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            (name.contains("honk"), name.contains("sing-box"))
        };
        let (dae_conf, sb_conf) = if self.core.core_config.is_empty() {
            (
                base.join("config.dae").exists(),
                base.join("config.json").exists(),
            )
        } else {
            let ext = Path::new(&self.core.core_config).extension();
            (
                ext.is_some_and(|e| e.eq_ignore_ascii_case("dae")),
                ext.is_some_and(|e| e.eq_ignore_ascii_case("json")),
            )
        };

        if (honk_bin && (dae_conf || !sb_bin)) || (dae_conf && !sb_bin && !sb_conf) {
            ResolvedCore::Honk
        } else {
            ResolvedCore::SingBox
        }
    }

    /// Resolve active proxy core (`SingBox` or `Honk`) from `CORE_TYPE` and latched auto-detection.
    pub fn resolved_core(&self) -> ResolvedCore {
        match self.core.core_type {
            CoreType::SingBox => ResolvedCore::SingBox,
            CoreType::Honk => ResolvedCore::Honk,
            CoreType::Auto => self
                .auto_resolved_core
                .unwrap_or_else(|| self.compute_auto_core()),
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

    /// Active control API dialect for `honk` (`Native` `/api/v1/*` or `Clash` REST).
    pub fn honk_api_kind(&self) -> HonkApiKind {
        self.core.honk_api_kind
    }

    fn finalize_loaded(&mut self, presence: &ConfigPresence) -> Result<(), ConfigError> {
        apply_run_dir_defaults(self)?;
        if self.core.core_type == CoreType::Auto {
            self.auto_resolved_core = Some(self.compute_auto_core());
        }
        match self.resolved_core() {
            ResolvedCore::Honk => {
                sync_from_honk_dae(self, presence)?;
            }
            ResolvedCore::SingBox => {
                sync_from_singbox_json(self, presence)?;
            }
        }
        validator::config_validate_values(self)?;
        Ok(())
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
