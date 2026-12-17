#![cfg(test)]

use crate::config::{
    classify_reload, honk_ignored_config_fields, load, prepare_reload, resolve_core_config_path,
    Config, ConfigError, CoreConfigSource, CoreType, HonkApiKind, ReloadChanges, ResolvedCore,
    AF_INET, AF_INET6, DEFAULT_HONK_NATIVE_API_PORT,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create_temp_conf(content: &str) -> (PathBuf, TempFileGuard) {
    let count = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "atpd_test_cfg_{}_{}.conf",
        std::process::id(),
        count
    ));
    if let Err(e) = std::fs::write(&path, content) {
        panic!("failed to write temp file: {}", e);
    }
    let guard = TempFileGuard(path.clone());
    (path, guard)
}

fn create_temp_dir() -> (PathBuf, TempDirGuard) {
    let count = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("atpd_test_dir_{}_{}", std::process::id(), count));
    if let Err(e) = std::fs::create_dir_all(&path) {
        panic!("failed to create temp dir: {}", e);
    }
    let guard = TempDirGuard(path.clone());
    (path, guard)
}

// Mirrors test_vpn_bypass_config.c: Case 1 - Default configuration
#[test]
fn test_vpn_bypass_config_default() {
    let (path, _guard) = create_temp_conf("# empty config\n");
    let cfg = match load(&path) {
        Ok(c) => c,
        Err(e) => panic!("load failed: {}", e),
    };
    assert_eq!(cfg.interface.vpn_bypass_route_count, 0);
    assert_eq!(cfg.interface.vpn_bypass_pref, 12400);
}

// Mirrors test_vpn_bypass_config.c: Case 2 - Valid mixed list
#[test]
fn test_vpn_bypass_config_valid_mixed() {
    let valid_mixed = "VPN_BYPASS_ROUTES=\"100.64.0.0/10, fd7a:115c:a1e0::/48 192.168.88.0/24\"\n";
    let (path, _guard) = create_temp_conf(valid_mixed);
    let cfg = match load(&path) {
        Ok(c) => c,
        Err(e) => panic!("load failed: {}", e),
    };
    assert_eq!(cfg.interface.vpn_bypass_route_count, 3);

    // Route 0: 100.64.0.0/10 (IPv4)
    assert_eq!(cfg.interface.vpn_bypass_routes[0].family, AF_INET);
    assert_eq!(cfg.interface.vpn_bypass_routes[0].prefix_len, 10);
    assert_eq!(
        &cfg.interface.vpn_bypass_routes[0].addr[..4],
        &[100, 64, 0, 0]
    );

    // Route 1: fd7a:115c:a1e0::/48 (IPv6)
    assert_eq!(cfg.interface.vpn_bypass_routes[1].family, AF_INET6);
    assert_eq!(cfg.interface.vpn_bypass_routes[1].prefix_len, 48);
    let expected_v6: [u8; 16] = [
        0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(cfg.interface.vpn_bypass_routes[1].addr, expected_v6);

    // Route 2: 192.168.88.0/24 (IPv4)
    assert_eq!(cfg.interface.vpn_bypass_routes[2].family, AF_INET);
    assert_eq!(cfg.interface.vpn_bypass_routes[2].prefix_len, 24);
    assert_eq!(
        &cfg.interface.vpn_bypass_routes[2].addr[..4],
        &[192, 168, 88, 0]
    );
}

// Mirrors test_vpn_bypass_config.c: Case 3 - Host bits masked off: 192.168.88.7/24 -> 192.168.88.0
#[test]
fn test_vpn_bypass_config_host_bits_masked() {
    let (path, _guard) = create_temp_conf("VPN_BYPASS_ROUTES=\"192.168.88.7/24\"\n");
    let cfg = match load(&path) {
        Ok(c) => c,
        Err(e) => panic!("load failed: {}", e),
    };
    assert_eq!(cfg.interface.vpn_bypass_route_count, 1);
    assert_eq!(cfg.interface.vpn_bypass_routes[0].family, AF_INET);
    assert_eq!(cfg.interface.vpn_bypass_routes[0].prefix_len, 24);
    assert_eq!(
        &cfg.interface.vpn_bypass_routes[0].addr[..4],
        &[192, 168, 88, 0]
    );
}

// Mirrors test_vpn_bypass_config.c: Case 4 - Empty value -> 0 routes
#[test]
fn test_vpn_bypass_config_empty_value() {
    let (path, _guard) = create_temp_conf("VPN_BYPASS_ROUTES=\"\"\n");
    let cfg = match load(&path) {
        Ok(c) => c,
        Err(e) => panic!("load failed: {}", e),
    };
    assert_eq!(cfg.interface.vpn_bypass_route_count, 0);
}

// Mirrors test_vpn_bypass_config.c: Case 5 - Custom pref parsed: VPN_BYPASS_PREF=12000
#[test]
fn test_vpn_bypass_config_custom_pref() {
    let (path, _guard) = create_temp_conf("VPN_BYPASS_PREF=12000\n");
    let cfg = match load(&path) {
        Ok(c) => c,
        Err(e) => panic!("load failed: {}", e),
    };
    assert_eq!(cfg.interface.vpn_bypass_pref, 12000);
}

// Mirrors test_vpn_bypass_config.c: Case 6 - Invalid cases rejected with ATP_ERR_CONFIG
#[test]
fn test_vpn_bypass_config_invalid_cases() {
    let check_invalid = |content: &str| {
        let (p, _g) = create_temp_conf(content);
        assert!(load(&p).is_err(), "expected error for: {}", content);
    };

    check_invalid("VPN_BYPASS_ROUTES=\"100.64.0.0\"\n");
    check_invalid("VPN_BYPASS_ROUTES=\"100.64.0.0/33\"\n");
    check_invalid("VPN_BYPASS_ROUTES=\"0.0.0.0/0\"\n");
    check_invalid("VPN_BYPASS_ROUTES=\"fd7a::/129\"\n");
    check_invalid("VPN_BYPASS_ROUTES=\"nonsense/8\"\n");

    // Exactly 16 entries succeeds
    let sixteen_entries = "VPN_BYPASS_ROUTES=\"10.0.0.0/24 10.0.1.0/24 10.0.2.0/24 10.0.3.0/24 \
        10.0.4.0/24 10.0.5.0/24 10.0.6.0/24 10.0.7.0/24 \
        10.0.8.0/24 10.0.9.0/24 10.0.10.0/24 10.0.11.0/24 \
        10.0.12.0/24 10.0.13.0/24 10.0.14.0/24 10.0.15.0/24\"\n";
    let (p16, _g16) = create_temp_conf(sixteen_entries);
    let cfg16 = match load(&p16) {
        Ok(c) => c,
        Err(e) => panic!("load 16 failed: {}", e),
    };
    assert_eq!(cfg16.interface.vpn_bypass_route_count, 16);

    // 16 unique entries with duplicate succeeds
    let sixteen_with_dup = "VPN_BYPASS_ROUTES=\"10.0.0.0/24 10.0.1.0/24 10.0.2.0/24 10.0.3.0/24 \
        10.0.4.0/24 10.0.5.0/24 10.0.6.0/24 10.0.7.0/24 \
        10.0.8.0/24 10.0.9.0/24 10.0.10.0/24 10.0.11.0/24 \
        10.0.12.0/24 10.0.13.0/24 10.0.14.0/24 10.0.15.0/24 10.0.0.0/24\"\n";
    let (p16dup, _g16dup) = create_temp_conf(sixteen_with_dup);
    let cfg16dup = match load(&p16dup) {
        Ok(c) => c,
        Err(e) => panic!("load 16 with dup failed: {}", e),
    };
    assert_eq!(cfg16dup.interface.vpn_bypass_route_count, 16);

    // 17 entries rejected
    let seventeen_entries = "VPN_BYPASS_ROUTES=\"10.0.0.0/24 10.0.1.0/24 10.0.2.0/24 10.0.3.0/24 \
        10.0.4.0/24 10.0.5.0/24 10.0.6.0/24 10.0.7.0/24 \
        10.0.8.0/24 10.0.9.0/24 10.0.10.0/24 10.0.11.0/24 \
        10.0.12.0/24 10.0.13.0/24 10.0.14.0/24 10.0.15.0/24 10.0.16.0/24\"\n";
    check_invalid(seventeen_entries);

    // VPN_BYPASS_PREF bounds rejected
    check_invalid("VPN_BYPASS_PREF=0\n");
    check_invalid("VPN_BYPASS_PREF=40000\n");
}

// Mirrors test_vpn_bypass_config.c: Case 7 - Classify-reload check
#[test]
fn test_vpn_bypass_config_classify_reload() {
    let current = Config::default();
    let mut candidate = Config::default();

    let changes = classify_reload(&current, &candidate);
    assert_eq!(changes.changes, ReloadChanges::NONE);

    candidate.interface.vpn_bypass_route_count = 1;
    candidate.interface.vpn_bypass_routes[0].family = AF_INET;
    candidate.interface.vpn_bypass_routes[0].prefix_len = 24;
    let changes = classify_reload(&current, &candidate);
    assert!(changes.contains(ReloadChanges::HOT));
    assert!(!changes.contains(ReloadChanges::REQUIRES_RESTART));

    candidate = current.clone();
    candidate.interface.vpn_bypass_pref = 12000;
    let changes = classify_reload(&current, &candidate);
    assert!(changes.contains(ReloadChanges::HOT));
    assert!(!changes.contains(ReloadChanges::REQUIRES_RESTART));
}

// Mirrors test_vpn_bypass_config.c: Case 8 - Deduplication of identical routes
#[test]
fn test_vpn_bypass_config_deduplication() {
    let (path, _guard) = create_temp_conf(
        "VPN_BYPASS_ROUTES=\"100.64.0.0/10 100.64.0.0/10 192.168.88.1/24 192.168.88.2/24\"\n",
    );
    let cfg = match load(&path) {
        Ok(c) => c,
        Err(e) => panic!("load failed: {}", e),
    };
    assert_eq!(cfg.interface.vpn_bypass_route_count, 2);
}

// Mirrors test_config_value.c: atp_config_t copy and value persistence
#[test]
fn test_config_value_copy() {
    let mut source = Config::default();
    source.service.restart_delay_sec = 2;
    source.api.port = 9080;

    let copy = source.clone();
    assert_eq!(
        copy.service.restart_delay_sec,
        source.service.restart_delay_sec
    );
    assert_eq!(copy.api.port, source.api.port);
}

// Mirrors test_reload_transaction.c: test_field_classification
#[test]
fn test_reload_field_classification() {
    let current = Config::default();

    let expect_restart = |candidate: &Config, field: &str| {
        let res = classify_reload(&current, candidate);
        assert!(
            res.contains(ReloadChanges::REQUIRES_RESTART),
            "expected restart-required for field {}",
            field
        );
        assert!(
            res.changed_fields.contains(field),
            "restart-required field {} missing from: {}",
            field,
            res.changed_fields
        );
    };

    let expect_core_restart = |candidate: &Config, field: &str| {
        let res = classify_reload(&current, candidate);
        assert!(
            res.contains(ReloadChanges::CORE_RESTART),
            "expected core-restart for field {}",
            field
        );
        assert!(
            !res.contains(ReloadChanges::REQUIRES_RESTART),
            "did not expect daemon-restart for field {}",
            field
        );
        assert!(
            res.changed_fields.contains(field),
            "core-restart field {} missing from: {}",
            field,
            res.changed_fields
        );
    };

    let mut candidate = current.clone();
    candidate.core.data_dir = "/different/data".to_string();
    expect_restart(&candidate, "DATA_DIR");

    candidate = current.clone();
    candidate.core.run_dir = "/different/run".to_string();
    expect_restart(&candidate, "RUN_DIR");

    candidate = current.clone();
    candidate.core.pid_file = "/different/atpd.pid".to_string();
    expect_restart(&candidate, "PID_FILE");

    candidate = current.clone();
    candidate.core.log_file = "/different/atp.log".to_string();
    expect_restart(&candidate, "LOG_FILE");

    candidate = current.clone();
    candidate.core.core_user = "different-user".to_string();
    expect_core_restart(&candidate, "CORE_USER_GROUP");

    candidate = current.clone();
    candidate.core.core_group = "different-group".to_string();
    expect_core_restart(&candidate, "CORE_USER_GROUP");

    candidate = current.clone();
    candidate.service.args = "-c different.json".to_string();
    expect_core_restart(&candidate, "SERVICE_ARGS");

    candidate = current.clone();
    candidate.service.env = "KEY=value".to_string();
    expect_core_restart(&candidate, "SERVICE_ENV");

    candidate = current.clone();
    candidate.api.host = "127.0.0.2".to_string();
    expect_core_restart(&candidate, "API_HOST");

    candidate = current.clone();
    candidate.api.port += 1;
    expect_core_restart(&candidate, "API_PORT");

    candidate = current.clone();
    candidate.api.secret = "different-secret".to_string();
    expect_core_restart(&candidate, "API_SECRET");

    candidate = current.clone();
    candidate.interface.vpn_auto_mode = !candidate.interface.vpn_auto_mode;
    expect_core_restart(&candidate, "VPN_AUTO_MODE");

    candidate = current.clone();
    candidate.interface.vpn_target_mode = "Different".to_string();
    expect_core_restart(&candidate, "VPN_TARGET_MODE");

    candidate = current.clone();
    candidate.interface.vpn_fallback_mode = "Different".to_string();
    expect_core_restart(&candidate, "VPN_FALLBACK_MODE");

    candidate = current.clone();
    candidate.service.circuit_threshold += 1;
    expect_core_restart(&candidate, "SERVICE_CIRCUIT_THRESHOLD");

    candidate = current.clone();
    candidate.service.circuit_cooldown_sec += 1;
    expect_core_restart(&candidate, "SERVICE_CIRCUIT_COOLDOWN");

    // HOT changes
    candidate = current.clone();
    candidate.core.ui_emoji_enabled = !candidate.core.ui_emoji_enabled;
    candidate.service.start_timeout_sec += 1;
    candidate.service.stop_timeout_sec += 1;
    candidate.service.max_failures += 1;
    candidate.service.health_check_interval_ms += 1;
    let res = classify_reload(&current, &candidate);
    assert_eq!(res.changes, ReloadChanges::HOT);
    assert_eq!(res.changed_fields, "");

    // STATIC changes
    candidate = current.clone();
    candidate.core.log_timestamp = !candidate.core.log_timestamp;
    candidate.service.restart_delay_sec += 1;
    candidate.service.grace_period_sec += 1;
    let res = classify_reload(&current, &candidate);
    assert_eq!(res.changes, ReloadChanges::STATIC);
}

// Mirrors test_reload_transaction.c: config_prepare_reload behavior
#[test]
fn test_prepare_reload_behavior() {
    let (path, _guard) = create_temp_conf("API_PORT=9099\n");
    let candidate = match prepare_reload(&path) {
        Ok(c) => c,
        Err(e) => panic!("prepare_reload failed: {}", e),
    };
    assert_eq!(candidate.api.port, 9099);

    // Missing file returns NotFound
    let missing_path = std::env::temp_dir().join("atpd_nonexistent_file.conf");
    let res = prepare_reload(&missing_path);
    assert!(matches!(res, Err(ConfigError::NotFound(_))));

    // Empty path returns InvalidArgument
    let empty_res = prepare_reload("");
    assert!(matches!(empty_res, Err(ConfigError::InvalidArgument(_))));
}

// Mirrors test_config_validation.sh: invalid and valid configuration cases
#[test]
fn test_config_validation_cases() {
    let expect_invalid = |content: &str| {
        let (p, _g) = create_temp_conf(content);
        assert!(
            load(&p).is_err(),
            "expected config to be invalid: {}",
            content
        );
    };

    expect_invalid("API_PORT=0\n");
    expect_invalid("API_P0RT=9080\n");
    expect_invalid("API_PORT=abc\n");
    expect_invalid("SERVICE_START_TIMEOUT=30x\n");
    expect_invalid("VPN_AUTO_MODE=2\n");
    expect_invalid("UI_EMOJI_ENABLED=-1\n");
    expect_invalid("API_PORT=9080\nAPI_PORT=9090\n");
    expect_invalid("IPC_TCP_PORT=9999\n");
    expect_invalid("IPC_TCP_PORT=9999\nIPC_SECRET=short\n");

    // 64 'x' for API_HOST
    let x64 = "x".repeat(64);
    expect_invalid(&format!("API_HOST={}\n", x64));

    expect_invalid("API_PORT 9080\n");
    expect_invalid("API_HOST=\"127.0.0.1\n");
    expect_invalid("API_HOST=\n");
    expect_invalid("API_HOST=192.0.2.999\n");
    expect_invalid("API_HOST=localhost\n");
    expect_invalid("API_HOST=::1\n");

    // DATA_DIR with invalid legacy config.json (port: 0): auto falls back
    // to sing-box and compat-reads the legacy shared file, so it is parsed.
    let (data_dir, _dir_guard) = create_temp_dir();
    let legacy_path = data_dir.join("config.json");
    if let Err(e) = std::fs::write(&legacy_path, r#"{"api":{"port":0}}"#) {
        panic!("failed to write sing-box.json: {}", e);
    }
    expect_invalid(&format!("DATA_DIR={}\n", data_dir.to_string_lossy()));
    std::fs::remove_file(&legacy_path).expect("remove legacy config.json");

    // DATA_DIR with invalid sing-box.json (invalid IP in listen)
    let json_path = data_dir.join("sing-box.json");
    if let Err(e) = std::fs::write(
        &json_path,
        r#"{"services":[{"type":"api","listen":"192.0.2.999:9080"}]}"#,
    ) {
        panic!("failed to write sing-box.json: {}", e);
    }
    expect_invalid(&format!("DATA_DIR={}\n", data_dir.to_string_lossy()));

    // Port that wraps to 80 when truncated to i32 must be rejected
    if let Err(e) = std::fs::write(&json_path, r#"{"api":{"port":4294967376}}"#) {
        panic!("failed to write sing-box.json: {}", e);
    }
    expect_invalid(&format!("DATA_DIR={}\n", data_dir.to_string_lossy()));

    // Unreadable sing-box.json (invalid UTF-8) must be rejected, as the C loader does
    if let Err(e) = std::fs::write(&json_path, [0xff, 0xfe]) {
        panic!("failed to write sing-box.json: {}", e);
    }
    expect_invalid(&format!("DATA_DIR={}\n", data_dir.to_string_lossy()));

    // Missing file rejected
    let missing = std::env::temp_dir().join("atpd_missing_test.conf");
    assert!(load(&missing).is_err());

    // Valid configurations
    let (v1, _g1) = create_temp_conf("API_PORT=9080\n");
    let c1 = match load(&v1) {
        Ok(c) => c,
        Err(e) => panic!("valid 1 failed: {}", e),
    };
    assert_eq!(c1.api.port, 9080);

    let (v2, _g2) = create_temp_conf("API_HOST=192.0.2.1\n");
    let c2 = match load(&v2) {
        Ok(c) => c,
        Err(e) => panic!("valid 2 failed: {}", e),
    };
    assert_eq!(c2.api.host, "192.0.2.1");
}

// Additional test for deprecated aliases and sing-box.json sync
#[test]
fn test_deprecated_aliases_and_singbox_json_sync() {
    // Deprecated alias WORK_DIR
    let (p1, _g1) = create_temp_conf("WORK_DIR=/tmp/custom_data\n");
    let c1 = match load(&p1) {
        Ok(c) => c,
        Err(e) => panic!("alias WORK_DIR failed: {}", e),
    };
    assert_eq!(c1.core.data_dir, "/tmp/custom_data");

    // Duplicate canonical key via alias
    let (p2, _g2) = create_temp_conf("WORK_DIR=/tmp/a\nDATA_DIR=/tmp/b\n");
    assert!(load(&p2).is_err());

    // sing-box.json sync when not present in atp.conf
    let (data_dir, _dir_guard) = create_temp_dir();
    let json_path = data_dir.join("sing-box.json");
    let json_content = r#"{
        "services": [
            {
                "type": "api",
                "listen": "127.0.0.1:9191",
                "secret": "my-secret-key"
            }
        ]
    }"#;
    if let Err(e) = std::fs::write(&json_path, json_content) {
        panic!("failed to write sing-box.json: {}", e);
    }

    let (conf_path, _conf_guard) =
        create_temp_conf(&format!("DATA_DIR={}\n", data_dir.to_string_lossy()));
    let cfg = match load(&conf_path) {
        Ok(c) => c,
        Err(e) => panic!("sync test failed: {}", e),
    };
    assert_eq!(cfg.api.port, 9191);
    assert_eq!(cfg.api.host, "127.0.0.1");
    assert_eq!(cfg.api.secret, "my-secret-key");

    // atp.conf overrides sing-box.json
    let (conf_path2, _conf_guard2) = create_temp_conf(&format!(
        "DATA_DIR={}\nAPI_PORT=9292\n",
        data_dir.to_string_lossy()
    ));
    let cfg2 = match load(&conf_path2) {
        Ok(c) => c,
        Err(e) => panic!("override test failed: {}", e),
    };
    assert_eq!(cfg2.api.port, 9292);
}

#[test]
fn test_tcp_congestion_config_and_reload() {
    let (conf_path, _conf_guard) = create_temp_conf("TCP_CONGESTION=bbr3\n");
    let cfg = load(&conf_path).expect("failed to load conf with TCP_CONGESTION");
    assert_eq!(cfg.core.tcp_congestion, "bbr3");

    let current = Config::default();
    let mut candidate = current.clone();
    candidate.core.tcp_congestion = "bbr3".to_string();

    let res = classify_reload(&current, &candidate);
    assert!(res.contains(ReloadChanges::HOT));
    assert!(!res.contains(ReloadChanges::REQUIRES_RESTART));

    // Test invalid characters in TCP_CONGESTION
    let (bad_conf_path, _bad_guard) = create_temp_conf("TCP_CONGESTION=bbr 3\n");
    assert!(load(&bad_conf_path).is_err());

    let (bad_chars_path, _bad_chars_guard) = create_temp_conf("TCP_CONGESTION=bbr;rm\n");
    assert!(load(&bad_chars_path).is_err());
}

#[test]
fn test_core_type_parsing_and_reload() {
    let (honk_path, _g1) = create_temp_conf("CORE_TYPE=honk-box\n");
    let honk_cfg = load(&honk_path).expect("CORE_TYPE=honk-box should load");
    assert_eq!(honk_cfg.core.core_type, CoreType::Honk);
    assert_eq!(honk_cfg.resolved_core(), ResolvedCore::Honk);

    // Pre-rename alias kept for existing atp.conf files.
    let (alias_path, _g1b) = create_temp_conf("CORE_TYPE=honk\n");
    let alias_cfg = load(&alias_path).expect("CORE_TYPE=honk alias should load");
    assert_eq!(alias_cfg.core.core_type, CoreType::Honk);
    assert_eq!(alias_cfg.resolved_core(), ResolvedCore::Honk);

    let (sb_path, _g2) = create_temp_conf("CORE_TYPE=SING-BOX\n");
    let sb_cfg = load(&sb_path).expect("CORE_TYPE=SING-BOX should load");
    assert_eq!(sb_cfg.core.core_type, CoreType::SingBox);
    assert_eq!(sb_cfg.resolved_core(), ResolvedCore::SingBox);

    let (auto_path, _g3) = create_temp_conf("CORE_TYPE=AUTO\n");
    let auto_cfg = load(&auto_path).expect("CORE_TYPE=AUTO should load");
    assert_eq!(auto_cfg.core.core_type, CoreType::Auto);

    let (bad_path, _g4) = create_temp_conf("CORE_TYPE=mihomo\n");
    assert!(load(&bad_path).is_err());
    let (empty_path, _g5) = create_temp_conf("CORE_TYPE=\n");
    assert!(load(&empty_path).is_err());

    let current = Config::default();
    let mut candidate = current.clone();
    candidate.core.core_type = CoreType::Honk;
    let res = classify_reload(&current, &candidate);
    assert!(res.contains(ReloadChanges::CORE_RESTART));
    assert!(!res.contains(ReloadChanges::REQUIRES_RESTART));
    assert!(res.changed_fields.contains("CORE_TYPE"));
}

#[test]
fn test_per_core_args_and_env_selection() {
    let base_conf = "\
SERVICE_ARGS=\"-c fallback.json\"
SERVICE_ENV=\"FALLBACK=1\"
SINGBOX_ARGS=\"-c sing-box.json -c ebpf-inbound.json\"
SINGBOX_ENV=\"SB=1\"
HONK_ARGS=\"-c honk.json -c honk-fragment.json\"
HONK_ENV=\"HONK_RUNTIME_DIR=run/honk_rt\"
";
    let (sb_path, _g1) = create_temp_conf(&format!("CORE_TYPE=sing-box\n{}", base_conf));
    let sb_cfg = load(&sb_path).expect("load sing-box per-core");
    assert_eq!(
        sb_cfg.effective_service_args(),
        "-c sing-box.json -c ebpf-inbound.json"
    );
    assert_eq!(sb_cfg.effective_service_env(), "SB=1");

    let (honk_path, _g2) = create_temp_conf(&format!("CORE_TYPE=honk\n{}", base_conf));
    let honk_cfg = load(&honk_path).expect("load honk per-core");
    assert_eq!(
        honk_cfg.effective_service_args(),
        "-c honk.json -c honk-fragment.json"
    );
    assert_eq!(
        honk_cfg.effective_service_env(),
        "HONK_RUNTIME_DIR=run/honk_rt"
    );

    // Changing only inactive core's args/env should not trigger a core restart.
    let mut honk_unchanged = honk_cfg.clone();
    honk_unchanged.service.singbox_args = "-c other.json".to_string();
    let no_restart = classify_reload(&honk_cfg, &honk_unchanged);
    assert!(!no_restart.contains(ReloadChanges::CORE_RESTART));

    // Changing active core's args/env triggers CORE_RESTART.
    let mut sb_changed = sb_cfg.clone();
    sb_changed.service.singbox_args = "-c sing-box.json".to_string();
    let restart = classify_reload(&sb_cfg, &sb_changed);
    assert!(restart.contains(ReloadChanges::CORE_RESTART));

    // HONKBOX_ARGS/HONKBOX_ENV are canonical aliases of the retained keys.
    let (alias_path, _g3) = create_temp_conf(
        "CORE_TYPE=honk-box\nHONKBOX_ARGS=\"-c alias.json\"\nHONKBOX_ENV=\"HB=1\"\n",
    );
    let alias_cfg = load(&alias_path).expect("load HONKBOX alias");
    assert_eq!(alias_cfg.effective_service_args(), "-c alias.json");
    assert_eq!(alias_cfg.effective_service_env(), "HB=1");
    let (dup_path, _g4) = create_temp_conf("HONK_ARGS=\"-c a.json\"\nHONKBOX_ARGS=\"-c b.json\"\n");
    assert!(
        load(&dup_path).is_err(),
        "alias + retained key is a duplicate"
    );

    // Switching CORE_TYPE switches effective args/env and triggers CORE_RESTART.
    let switch_res = classify_reload(&sb_cfg, &honk_cfg);
    assert!(switch_res.contains(ReloadChanges::CORE_RESTART));
    assert!(!switch_res.contains(ReloadChanges::REQUIRES_RESTART));
}

#[test]
fn test_example_atp_conf_loads_cleanly() {
    let example =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/atp.conf.example");
    let cfg = load(&example).expect("examples/atp.conf.example should parse cleanly");
    assert_eq!(cfg.core.core_type, CoreType::Auto);
    assert_eq!(cfg.core.run_dir, "run");
    assert_eq!(cfg.core.pid_file, "run/atpd.pid");
    assert_eq!(cfg.core.log_file, "run/atp.log");
}

#[test]
fn test_core_auto_detection() {
    let (dir, _guard) = create_temp_dir();
    let (conf_path, _cg) = create_temp_conf(&format!("DATA_DIR={}\n", dir.to_string_lossy()));
    let bin_dir = dir.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("mkdir bin");

    // 1. Empty data_dir -> SingBox fallback (logged, not silent).
    let cfg_empty = load(&conf_path).expect("empty dir load");
    assert_eq!(cfg_empty.resolved_core(), ResolvedCore::SingBox);

    // 2. Legacy shared config.json alone carries no core signal ->
    //    SingBox fallback (compat-read, with a migration warning).
    std::fs::write(dir.join("config.json"), "{}\n").expect("write config.json");
    let cfg_json_only = load(&conf_path).expect("json only load");
    assert_eq!(cfg_json_only.resolved_core(), ResolvedCore::SingBox);
    std::fs::remove_file(dir.join("config.json")).expect("remove legacy config.json");

    // 2b. No binary: per-core config files decide, honk.json probed
    //     before sing-box.json (honk-box-first, like binaries).
    std::fs::write(dir.join("sing-box.json"), "{}\n").expect("write sing-box.json");
    let cfg_sb_json = load(&conf_path).expect("sing-box.json only load");
    assert_eq!(cfg_sb_json.resolved_core(), ResolvedCore::SingBox);
    std::fs::write(dir.join("honk.json"), "{}\n").expect("write honk.json");
    let cfg_both_json = load(&conf_path).expect("both config files load");
    assert_eq!(cfg_both_json.resolved_core(), ResolvedCore::Honk);

    // 3. Only bin/honk-box -> Honk.
    std::fs::write(bin_dir.join("honk-box"), b"").expect("touch honk-box");
    let cfg_honk = load(&conf_path).expect("honk-box load");
    assert_eq!(cfg_honk.resolved_core(), ResolvedCore::Honk);

    // 4. Both binaries -> honk-box priority (canonical auto rule, shell mirrors).
    std::fs::write(bin_dir.join("sing-box"), b"").expect("touch sing-box");
    let cfg_both = load(&conf_path).expect("both cores auto load");
    assert_eq!(cfg_both.resolved_core(), ResolvedCore::Honk);

    // 5. Explicit CORE_TYPE=honk-box overrides the both-installed priority;
    //    the honk alias resolves identically.
    for value in ["honk-box", "honk"] {
        let (explicit_conf, _eg) = create_temp_conf(&format!(
            "DATA_DIR={}\nCORE_TYPE={}\n",
            dir.to_string_lossy(),
            value
        ));
        let cfg_explicit = load(&explicit_conf).expect("explicit honk load");
        assert_eq!(cfg_explicit.resolved_core(), ResolvedCore::Honk);
    }

    // 6. Only legacy bin/honk-core -> Honk (dual-name compat).
    let (legacy_dir, _lg) = create_temp_dir();
    std::fs::create_dir_all(legacy_dir.join("bin")).expect("mkdir legacy bin");
    std::fs::write(legacy_dir.join("bin/honk-core"), b"").expect("touch honk-core");
    std::fs::write(legacy_dir.join("honk.json"), "{}\n").expect("write honk.json");
    let (legacy_conf, _lc) =
        create_temp_conf(&format!("DATA_DIR={}\n", legacy_dir.to_string_lossy()));
    let cfg_legacy = load(&legacy_conf).expect("legacy bin load");
    assert_eq!(cfg_legacy.resolved_core(), ResolvedCore::Honk);

    // 7. Legacy config.dae alone (no binary, no honk.json) -> Honk with a
    //    migration warning, not a silent sing-box fallback.
    let (dae_dir, _dg) = create_temp_dir();
    std::fs::write(dae_dir.join("config.dae"), "global {}\n").expect("write config.dae");
    let (dae_conf, _dc) = create_temp_conf(&format!("DATA_DIR={}\n", dae_dir.to_string_lossy()));
    let cfg_dae = load(&dae_conf).expect("dae only load");
    assert_eq!(cfg_dae.resolved_core(), ResolvedCore::Honk);
    assert_eq!(cfg_dae.honk_api_kind(), HonkApiKind::Native);
    assert_eq!(cfg_dae.api.port, DEFAULT_HONK_NATIVE_API_PORT);

    // 8. CORE_BIN override name wins over bin/ contents (both names).
    for (bin_name, expected) in [
        ("honk-box", ResolvedCore::Honk),
        ("honk-core", ResolvedCore::Honk),
        ("sing-box", ResolvedCore::SingBox),
    ] {
        let (ovr_conf, _oc) = create_temp_conf(&format!(
            "DATA_DIR={}\nCORE_BIN={}\n",
            dir.to_string_lossy(),
            dir.join("elsewhere").join(bin_name).to_string_lossy()
        ));
        let cfg_ovr = load(&ovr_conf).expect("CORE_BIN override load");
        assert_eq!(cfg_ovr.resolved_core(), expected, "CORE_BIN={}", bin_name);
    }

    // 9. CORE_CONFIG pointing at a legacy .dae selects honk-box (migration
    //    warning; load itself does not parse the .dae file).
    let (dae_ovr_conf, _doc) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_CONFIG={}\n",
        dir.to_string_lossy(),
        dir.join("my.dae").to_string_lossy()
    ));
    let cfg_dae_ovr = load(&dae_ovr_conf).expect("CORE_CONFIG dae load");
    assert_eq!(cfg_dae_ovr.resolved_core(), ResolvedCore::Honk);

    // 10. CORE_CONFIG naming a per-core file selects that core, even with
    //     both binaries installed (override name beats the bin/ probe).
    for (conf_name, expected) in [
        ("honk.json", ResolvedCore::Honk),
        ("sing-box.json", ResolvedCore::SingBox),
    ] {
        let (ovr_conf, _oc) = create_temp_conf(&format!(
            "DATA_DIR={}\nCORE_CONFIG={}\n",
            dir.to_string_lossy(),
            dir.join(conf_name).to_string_lossy()
        ));
        let cfg_ovr = load(&ovr_conf).expect("CORE_CONFIG per-core load");
        assert_eq!(
            cfg_ovr.resolved_core(),
            expected,
            "CORE_CONFIG={}",
            conf_name
        );
    }
}

#[test]
fn test_legacy_shared_config_compat_read() {
    // Policy: legacy shared config.json is compat-read (with a visible
    // warning, asserted via source resolution) when the per-core file is
    // absent; it is never renamed or deleted. config.dae is not read.
    let (dir, _guard) = create_temp_dir();
    std::fs::write(
        dir.join("config.json"),
        r#"{"services":[{"type":"api","listen":"127.0.0.1","listen_port":9181,"secret":"sb"}],
            "experimental":{"clash_api":{"external_controller":"127.0.0.1:9182","secret":"hk"}}}"#,
    )
    .expect("write legacy config.json");

    // Resolution reports the legacy fallback for both cores.
    for core in [ResolvedCore::Honk, ResolvedCore::SingBox] {
        let (path, source) = resolve_core_config_path(&dir.to_string_lossy(), "", core);
        assert_eq!(path, dir.join("config.json"));
        assert_eq!(source, CoreConfigSource::LegacyShared);
    }

    // honk-box compat-reads it (clash_api fragment) ...
    let (honk_conf, _hc) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=honk-box\n",
        dir.to_string_lossy()
    ));
    let honk_cfg = load(&honk_conf).expect("honk legacy compat load");
    assert_eq!(honk_cfg.api.port, 9182);
    assert_eq!(honk_cfg.api.secret, "hk");

    // ... and sing-box compat-reads the same file (services[api]).
    let (sb_conf, _sc) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=sing-box\n",
        dir.to_string_lossy()
    ));
    let sb_cfg = load(&sb_conf).expect("sing-box legacy compat load");
    assert_eq!(sb_cfg.api.port, 9181);
    assert_eq!(sb_cfg.api.secret, "sb");

    // The legacy file is left exactly where it was.
    assert!(dir.join("config.json").exists());
    assert!(!dir.join("honk.json").exists());
    assert!(!dir.join("sing-box.json").exists());

    // Per-core file wins over the legacy file once it exists.
    std::fs::write(
        dir.join("honk.json"),
        r#"{"experimental":{"clash_api":{"external_controller":"127.0.0.1:9183","secret":"new"}}}"#,
    )
    .expect("write honk.json");
    let (path, source) = resolve_core_config_path(&dir.to_string_lossy(), "", ResolvedCore::Honk);
    assert_eq!(path, dir.join("honk.json"));
    assert_eq!(source, CoreConfigSource::PerCore);
    let honk_cfg2 = load(&honk_conf).expect("honk per-core load");
    assert_eq!(honk_cfg2.api.port, 9183);
    assert!(dir.join("config.json").exists(), "legacy file untouched");

    // Explicit CORE_CONFIG=config.json is also compat-read.
    let (ovr_conf, _oc) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=sing-box\nCORE_CONFIG={}\n",
        dir.to_string_lossy(),
        dir.join("config.json").to_string_lossy()
    ));
    let ovr_cfg = load(&ovr_conf).expect("CORE_CONFIG legacy load");
    assert_eq!(ovr_cfg.api.port, 9181);
}

#[test]
fn test_core_auto_latched_and_reload_detects_resolved_core_change() {
    let (dir, _guard) = create_temp_dir();
    let (conf_path, _cg) = create_temp_conf(&format!(
        "DATA_DIR={}\nAPI_PORT=9080\n",
        dir.to_string_lossy()
    ));

    // Initial load with empty dir latches SingBox.
    let current = load(&conf_path).expect("initial auto load");
    assert_eq!(current.resolved_core(), ResolvedCore::SingBox);

    // Stage bin/honk-box + honk.json while the daemon is running.
    std::fs::create_dir_all(dir.join("bin")).expect("mkdir bin");
    std::fs::write(dir.join("bin/honk-box"), b"").expect("touch honk-box");
    std::fs::write(dir.join("honk.json"), "{}\n").expect("write honk.json");

    // Latched config stays SingBox; candidate reload sees Honk.
    assert_eq!(current.resolved_core(), ResolvedCore::SingBox);
    let candidate = prepare_reload(&conf_path).expect("reload candidate");
    assert_eq!(candidate.resolved_core(), ResolvedCore::Honk);

    let res = classify_reload(&current, &candidate);
    assert!(res.contains(ReloadChanges::CORE_RESTART));
    assert!(!res.contains(ReloadChanges::REQUIRES_RESTART));
    assert!(res.changed_fields.contains("CORE_TYPE"));
}

#[test]
fn test_load_optional_missing_atp_conf_syncs_honk_json() {
    let (dir, _guard) = create_temp_dir();
    std::fs::create_dir_all(dir.join("bin")).expect("mkdir bin");
    std::fs::write(dir.join("bin/honk-box"), b"").expect("touch honk-box");
    std::fs::write(
        dir.join("honk.json"),
        r#"{"experimental":{"clash_api":{"external_controller":"127.0.0.1:9190","secret":"s"}}}"#,
    )
    .expect("write honk.json");

    let missing_conf = dir.join("atp.conf");
    let cfg =
        Config::load_optional_in_dir(&missing_conf, &dir).expect("load optional without atp.conf");
    assert_eq!(cfg.resolved_core(), ResolvedCore::Honk);
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Clash);
    assert_eq!(cfg.api.port, 9190);
    assert_eq!(cfg.api.secret, "s");
}

fn honk_json_cfg(dir: &std::path::Path, json: &str) -> Config {
    std::fs::write(dir.join("honk.json"), json).expect("write honk.json");
    let (conf_path, _cg) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=honk-box\n",
        dir.to_string_lossy()
    ));
    load(&conf_path).expect("honk json sync")
}

#[test]
fn test_honk_json_clash_api_sync_and_overrides() {
    let (dir, _guard) = create_temp_dir();
    let cfg = honk_json_cfg(
        &dir,
        r#"{"experimental":{"cache_file":{"enabled":true},
            "clash_api":{"external_controller":"127.0.0.1:9190","secret":"honk-sec","default_mode":"Rule"}}}"#,
    );
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Clash);
    assert_eq!(cfg.api.host, "127.0.0.1");
    assert_eq!(cfg.api.port, 9190);
    assert_eq!(cfg.api.secret, "honk-sec");

    // atp.conf API_* overrides honk.json.
    let (conf_override, _og) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=honk-box\nAPI_PORT=9292\nAPI_SECRET=override\n",
        dir.to_string_lossy()
    ));
    let cfg2 = load(&conf_override).expect("atp.conf override");
    assert_eq!(cfg2.api.port, 9292);
    assert_eq!(cfg2.api.secret, "override");
}

#[test]
fn test_honk_json_native_api_precedence() {
    let (dir, _guard) = create_temp_dir();

    // Explicit native_api wins over clash_api.
    let cfg = honk_json_cfg(
        &dir,
        r#"{"experimental":{
            "native_api":{"enabled":true,"listen":"127.0.0.1:9527","secret":"tok-123"},
            "clash_api":{"external_controller":"127.0.0.1:9090","secret":"cls"}}}"#,
    );
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Native);
    assert_eq!(cfg.api.port, 9527);
    assert_eq!(cfg.api.secret, "tok-123");

    // native_api without listen defaults to Native 9080.
    let cfg = honk_json_cfg(
        &dir,
        r#"{"experimental":{"cache_file":{"enabled":true},"native_api":{"enabled":true}}}"#,
    );
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Native);
    assert_eq!(cfg.api.port, DEFAULT_HONK_NATIVE_API_PORT);

    // Disabled native_api falls back to Clash.
    let cfg = honk_json_cfg(
        &dir,
        r#"{"experimental":{
            "native_api":{"enabled":false,"listen":"127.0.0.1:9527","secret":"off"},
            "clash_api":{"external_controller":"127.0.0.1:9095","secret":"clash-sec"}}}"#,
    );
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Clash);
    assert_eq!(cfg.api.port, 9095);
    assert_eq!(cfg.api.secret, "clash-sec");

    // No API section at all defaults to Native 9080.
    let cfg = honk_json_cfg(&dir, r#"{"log":{"level":"info"}}"#);
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Native);
    assert_eq!(cfg.api.port, DEFAULT_HONK_NATIVE_API_PORT);
}

#[test]
fn test_honk_json_services_api_forms() {
    let (dir, _guard) = create_temp_dir();

    // honk-form services[api]: merged listen="ip:port" selects Native.
    let cfg = honk_json_cfg(
        &dir,
        r#"{"services":[{"type":"api","listen":"127.0.0.1:9530","secret":"svc-sec"}]}"#,
    );
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Native);
    assert_eq!(cfg.api.port, 9530);
    assert_eq!(cfg.api.secret, "svc-sec");

    // sing-box-form services[api] (listen + listen_port) in honk.json
    // is NOT a honk-box endpoint; clash_api is used instead.
    let cfg = honk_json_cfg(
        &dir,
        r#"{"services":[{"type":"api","listen":"127.0.0.1","listen_port":9080,"secret":"sb"}],
            "experimental":{"clash_api":{"external_controller":"127.0.0.1:9090","secret":"cls"}}}"#,
    );
    assert_eq!(cfg.honk_api_kind(), HonkApiKind::Clash);
    assert_eq!(cfg.api.port, 9090);
    assert_eq!(cfg.api.secret, "cls");

    // The sing-box fragment lives in sing-box.json: same body, services[api]
    // in sing-box form. sing-box syncs that endpoint from its own file.
    std::fs::write(
        dir.join("sing-box.json"),
        r#"{"services":[{"type":"api","listen":"127.0.0.1","listen_port":9080,"secret":"sb"}]}"#,
    )
    .expect("write sing-box.json");
    let (sb_conf, _sg) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=sing-box\n",
        dir.to_string_lossy()
    ));
    let sb_cfg = load(&sb_conf).expect("sing-box.json sync");
    assert_eq!(sb_cfg.api.port, 9080);
    assert_eq!(sb_cfg.api.secret, "sb");
}

#[test]
fn test_honk_json_wildcard_and_ipv6() {
    let (dir, _guard) = create_temp_dir();
    let cfg = honk_json_cfg(
        &dir,
        r#"{"experimental":{"clash_api":{"external_controller":":9095"}}}"#,
    );
    assert_eq!(cfg.api.host, "127.0.0.1");
    assert_eq!(cfg.api.port, 9095);

    let cfg = honk_json_cfg(
        &dir,
        r#"{"experimental":{"clash_api":{"external_controller":"0.0.0.0:9096"}}}"#,
    );
    assert_eq!(cfg.api.host, "127.0.0.1");
    assert_eq!(cfg.api.port, 9096);

    std::fs::write(
        dir.join("honk.json"),
        r#"{"experimental":{"clash_api":{"external_controller":"[::1]:9090"}}}"#,
    )
    .expect("write ipv6 honk.json");
    let (conf_path, _cg) = create_temp_conf(&format!(
        "DATA_DIR={}\nCORE_TYPE=honk-box\n",
        dir.to_string_lossy()
    ));
    assert!(load(&conf_path).is_err(), "IPv6 controller needs API_HOST");
}

#[test]
fn test_honk_ignored_config_fields_whitelist() {
    let doc = crate::utils::json::parse_str(
        r#"{
          "ntp":{"enabled":true},
          "certificate":{"store":"system"},
          "network_namespaces":[],
          "route":{"default_domain_resolver":"local",
                   "rules":[{"action":"sniff"},{"domain":["x"],"outbound":"direct"}]},
          "dns":{"reverse_mapping":true,"independent_cache":true},
          "experimental":{"cache_file":{"enabled":true,"path":"cache.db","store_fakeip":true}},
          "inbounds":[{"type":"ebpf","tag":"ebpf-in","local":{"enabled":true}}],
          "services":[{"type":"api","listen":"127.0.0.1","listen_port":9080}]
        }"#,
    )
    .expect("parse honk.json");
    let ignored = honk_ignored_config_fields(doc.as_object().unwrap());
    for expected in [
        "ntp",
        "certificate",
        "network_namespaces",
        "route.default_domain_resolver",
        "route.rules[].action (action-only rule dropped)",
        "dns.reverse_mapping",
        "dns.independent_cache",
        "experimental.cache_file.path",
        "experimental.cache_file.store_fakeip",
        "inbounds[ebpf].local/shared",
        "services[api].listen_port",
    ] {
        assert!(
            ignored.contains(&expected),
            "missing {} in {:?}",
            expected,
            ignored
        );
    }

    // A honk.json without sing-box-only fields produces no warning fields.
    let clean = crate::utils::json::parse_str(
        r#"{"log":{"level":"info"},"experimental":{"clash_api":{"external_controller":"127.0.0.1:9090"}}}"#,
    )
    .expect("parse clean json");
    assert!(honk_ignored_config_fields(clean.as_object().unwrap()).is_empty());
}
