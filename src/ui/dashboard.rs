//! Dashboard human-readable status rendering.
//!
//! Mirrors `src/status_render.c` as pure string builders.
//! Produces byte-identical output to C for the same snapshot and terminal parameters.

use crate::config::{HonkApiKind, ResolvedCore};
use crate::status::StatusSnapshot;
use crate::supervisor::ServiceState;
use crate::ui::{UiRenderCtx, COLOR_GREEN, COLOR_RED, COLOR_YELLOW};
use crate::utils::json::JsonValue;

pub fn format_uptime(seconds: i32) -> String {
    if seconds < 0 {
        return "N/A".to_string();
    }
    let days = seconds / 86400;
    let hours = (seconds % 86400) / 3600;
    let mins = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if days > 0 {
        format!("{}d {:02}:{:02}:{:02}", days, hours, mins, secs)
    } else if hours > 0 {
        format!("{}h {:02}m {:02}s", hours, mins, secs)
    } else if mins > 0 {
        format!("{}m {:02}s", mins, secs)
    } else {
        format!("{}s", secs)
    }
}

fn format_scaled(value: u64, unit: u64, suffix: &str) -> String {
    let hundredths = ((value as u128) * 100 + (unit as u128) / 2) / (unit as u128);
    format!("{}.{:02} {}", hundredths / 100, hundredths % 100, suffix)
}

pub fn format_kb(kb: i64) -> String {
    if kb < 0 {
        "N/A".to_string()
    } else if kb >= 1024 * 1024 {
        format_scaled(kb as u64, 1024 * 1024, "GB")
    } else if kb >= 1024 {
        format_scaled(kb as u64, 1024, "MB")
    } else {
        format!("{} KB", kb)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format_scaled(bytes, 1024 * 1024 * 1024, "GB")
    } else if bytes >= 1024 * 1024 {
        format_scaled(bytes, 1024 * 1024, "MB")
    } else if bytes >= 1024 {
        format_scaled(bytes, 1024, "KB")
    } else {
        format!("{} B", bytes)
    }
}

pub fn format_int(value: i32) -> String {
    if value < 0 {
        "N/A".to_string()
    } else {
        value.to_string()
    }
}

pub fn service_display_state(snapshot: &StatusSnapshot) -> &'static str {
    match snapshot.singbox_state {
        ServiceState::Running => {
            if snapshot.singbox_healthy {
                "RUNNING / healthy"
            } else {
                "RUNNING / unhealthy"
            }
        }
        ServiceState::Starting => "STARTING",
        ServiceState::Failed => "FAILED",
        ServiceState::Stopping => "STOPPING",
        ServiceState::Stopped => "STOPPED",
    }
}

pub fn service_display_color(snapshot: &StatusSnapshot) -> &'static str {
    if snapshot.singbox_state == ServiceState::Running {
        if snapshot.singbox_healthy {
            COLOR_GREEN
        } else {
            COLOR_YELLOW
        }
    } else if snapshot.singbox_state == ServiceState::Starting
        || snapshot.singbox_state == ServiceState::Stopping
    {
        COLOR_YELLOW
    } else {
        COLOR_RED
    }
}

fn render_atpd<W: std::fmt::Write>(
    ui: &mut UiRenderCtx<W>,
    snapshot: &StatusSnapshot,
) -> std::fmt::Result {
    let uptime = format_uptime(snapshot.atpd_uptime_sec);
    let rss = format_kb(snapshot.atpd_rss_kb);
    let hwm = format_kb(snapshot.atpd_hwm_kb);
    let fds = format_int(snapshot.atpd_fd_count);
    let threads = format_int(snapshot.atpd_thread_count);

    ui.table_header("🚀", "ATPD DAEMON")?;
    ui.table_row_color(
        "State",
        if snapshot.daemon_running {
            "RUNNING"
        } else {
            "STOPPED"
        },
        if snapshot.daemon_running {
            COLOR_GREEN
        } else {
            COLOR_YELLOW
        },
    )?;
    if snapshot.daemon_running {
        ui.table_subrow_int("├─", "PID", snapshot.atpd_pid)?;
    }
    ui.table_subrow("├─", "Uptime", &uptime)?;
    ui.table_subrow("├─", "RSS", &rss)?;
    ui.table_subrow("├─", "Peak RSS", &hwm)?;
    ui.table_subrow("├─", "FDs", &fds)?;
    ui.table_subrow("└─", "Threads", &threads)?;
    ui.table_end()?;
    Ok(())
}

fn render_proxy<W: std::fmt::Write>(
    ui: &mut UiRenderCtx<W>,
    snapshot: &StatusSnapshot,
) -> std::fmt::Result {
    ui.table_header("📦", "PROXY CORE")?;
    ui.table_row_color(
        "State",
        service_display_state(snapshot),
        service_display_color(snapshot),
    )?;
    if snapshot.singbox_pid <= 0 {
        ui.table_end()?;
        return Ok(());
    }

    let uptime = format_uptime(snapshot.singbox_uptime_sec);
    let rss = format_kb(snapshot.singbox_rss_kb);
    let hwm = format_kb(snapshot.singbox_hwm_kb);
    let cpu = if snapshot.singbox_cpu_tenths < 0 {
        "N/A".to_string()
    } else {
        format!(
            "{}.{}%",
            snapshot.singbox_cpu_tenths / 10,
            snapshot.singbox_cpu_tenths % 10
        )
    };
    let threads = format_int(snapshot.singbox_thread_count);
    let fds = format_int(snapshot.singbox_fd_count);
    let version = if snapshot.native_api.version_valid {
        snapshot.native_api.version_str()
    } else {
        "N/A"
    };

    ui.table_subrow_int("├─", "PID", snapshot.singbox_pid)?;
    ui.table_subrow("├─", "Uptime", &uptime)?;
    ui.table_subrow("├─", "Memory", &rss)?;
    ui.table_subrow("├─", "Peak Memory", &hwm)?;
    ui.table_subrow("├─", "CPU", &cpu)?;
    ui.table_subrow("├─", "Threads", &threads)?;
    if snapshot.core_type != ResolvedCore::Honk {
        let goroutines = if snapshot.native_api.valid && snapshot.native_api.status.goroutines >= 0
        {
            snapshot.native_api.status.goroutines.to_string()
        } else {
            "N/A".to_string()
        };
        ui.table_subrow("├─", "Goroutines", &goroutines)?;
    }
    ui.table_subrow("├─", "FDs", &fds)?;
    ui.table_subrow("└─", "Version", version)?;
    ui.table_end()?;
    Ok(())
}

fn render_api<W: std::fmt::Write>(
    ui: &mut UiRenderCtx<W>,
    snapshot: &StatusSnapshot,
) -> std::fmt::Result {
    let api_label = match snapshot.core_type {
        ResolvedCore::SingBox => snapshot.core_type.spec().api_label,
        ResolvedCore::Honk => match snapshot.honk_api_kind {
            HonkApiKind::Native => "Honk Native API",
            HonkApiKind::Clash => snapshot.core_type.spec().api_label,
        },
    };
    let api = format!("{} (Port {})", api_label, snapshot.api_port);
    let clash_mode = if snapshot.native_api.clash_mode_valid {
        snapshot.native_api.clash_mode_str()
    } else {
        "N/A"
    };
    let clash_color = if snapshot.native_api.clash_mode_valid {
        COLOR_GREEN
    } else {
        COLOR_YELLOW
    };

    ui.table_header("🔌", "NATIVE API & MODE")?;
    ui.table_subrow("├─", "API Engine", &api)?;
    ui.table_subrow_color("└─", "Clash Mode", clash_mode, clash_color)?;
    ui.table_end()?;
    Ok(())
}

fn render_vpn<W: std::fmt::Write>(
    ui: &mut UiRenderCtx<W>,
    snapshot: &StatusSnapshot,
) -> std::fmt::Result {
    ui.table_header("🌐", "VPN TUNNEL STATUS")?;
    let iface = snapshot.vpn.iface_str();
    if snapshot.vpn.state != crate::context::VpnState::Ready || iface.is_empty() {
        ui.table_row_color("State", "STANDALONE / DIRECT", COLOR_GREEN)?;
        ui.table_end()?;
        return Ok(());
    }

    let connected = if ui.emoji_enabled {
        format!("CONNECTED {}", ui.emoji_vpn(true))
    } else {
        "CONNECTED".to_string()
    };
    ui.table_row_color("State", &connected, COLOR_GREEN)?;
    ui.table_subrow("├─", "Interface", iface)?;
    if snapshot.traffic_available {
        let rx = format_bytes(snapshot.vpn_rx_bytes);
        let tx = format_bytes(snapshot.vpn_tx_bytes);
        ui.table_subrow("├─", "Total RX", &rx)?;
        ui.table_subrow("└─", "Total TX", &tx)?;
    } else {
        ui.table_subrow("├─", "Total RX", "N/A")?;
        ui.table_subrow("└─", "Total TX", "N/A")?;
    }
    ui.table_end()?;
    Ok(())
}

fn render_system<W: std::fmt::Write>(
    ui: &mut UiRenderCtx<W>,
    snapshot: &StatusSnapshot,
) -> std::fmt::Result {
    let temperature = if snapshot.cpu_temperature_c < 0 {
        "N/A".to_string()
    } else {
        let unit = if ui.emoji_enabled { "°C" } else { "C" };
        format!("{}{}", snapshot.cpu_temperature_c, unit)
    };
    let kernel = if snapshot.kernel_release[0] != 0 {
        snapshot.kernel_release_str()
    } else {
        "N/A"
    };

    ui.table_header("💻", "SYSTEM")?;
    ui.table_subrow("├─", "ATPD Version", crate::version::get_full_version())?;
    ui.table_subrow("├─", "Kernel", kernel)?;
    if !snapshot.tcp_congestion_str().is_empty() {
        let cong = snapshot.tcp_congestion_str();
        let qdisc = snapshot.default_qdisc_str();
        let val = if !qdisc.is_empty() {
            format!("{} ({})", cong, qdisc)
        } else {
            cong.to_string()
        };
        ui.table_subrow("├─", "TCP Congestion", &val)?;
    }
    ui.table_subrow("└─", "CPU Temp", &temperature)?;
    ui.table_end()?;
    Ok(())
}

pub fn status_render_snapshot_width<W: std::fmt::Write>(
    out: W,
    no_color: bool,
    snapshot: &StatusSnapshot,
    width: usize,
) -> std::fmt::Result {
    let mut ui = UiRenderCtx::new(out, width, !no_color, snapshot.emoji_enabled);
    ui.title(if snapshot.emoji_enabled {
        "📊 ATPD Status"
    } else {
        "ATPD Status"
    })?;
    render_atpd(&mut ui, snapshot)?;
    render_proxy(&mut ui, snapshot)?;
    render_api(&mut ui, snapshot)?;
    render_vpn(&mut ui, snapshot)?;
    render_system(&mut ui, snapshot)?;
    Ok(())
}

pub fn status_render_to_string(snapshot: &StatusSnapshot, width: usize, no_color: bool) -> String {
    let mut buf = String::with_capacity(2048);
    let _ = status_render_snapshot_width(&mut buf, no_color, snapshot, width);
    buf
}

pub fn status_render_summary<W: std::fmt::Write>(
    out: &mut W,
    snapshot: &StatusSnapshot,
) -> std::fmt::Result {
    let atpd_uptime = format_uptime(snapshot.atpd_uptime_sec);
    let atpd_rss = format_kb(snapshot.atpd_rss_kb);
    let singbox_uptime = format_uptime(snapshot.singbox_uptime_sec);
    let singbox_rss = format_kb(snapshot.singbox_rss_kb);

    writeln!(out, "Runtime status:")?;
    write!(
        out,
        "  ATPD:      {}",
        if snapshot.daemon_running {
            "RUNNING"
        } else {
            "STOPPED"
        }
    )?;
    if snapshot.atpd_pid > 0 {
        write!(out, " (PID: {})", snapshot.atpd_pid)?;
    }
    writeln!(out, ", uptime {}, RSS {}", atpd_uptime, atpd_rss)?;

    let spec = snapshot.core_type.spec();
    write!(
        out,
        "  {}  {}",
        spec.summary_label,
        service_display_state(snapshot)
    )?;
    if snapshot.singbox_pid > 0 {
        write!(out, " (PID: {})", snapshot.singbox_pid)?;
    }
    writeln!(out, ", uptime {}, memory {}", singbox_uptime, singbox_rss)?;

    let kernel = if snapshot.kernel_release[0] != 0 {
        snapshot.kernel_release_str()
    } else {
        "N/A"
    };
    writeln!(out, "  Kernel:    {}", kernel)?;
    if !snapshot.tcp_congestion_str().is_empty() {
        let cong = snapshot.tcp_congestion_str();
        let qdisc = snapshot.default_qdisc_str();
        if !qdisc.is_empty() {
            writeln!(out, "  TCP Cong:  {} ({})", cong, qdisc)?;
        } else {
            writeln!(out, "  TCP Cong:  {}", cong)?;
        }
    }
    writeln!(out, "  Data path: {}", spec.summary_datapath)?;
    Ok(())
}

pub fn status_summary_to_string(snapshot: &StatusSnapshot) -> String {
    let mut buf = String::with_capacity(512);
    let _ = status_render_summary(&mut buf, snapshot);
    buf
}

fn infer_vpn_type(iface: &str) -> &'static str {
    if iface.starts_with("ipsec") || iface.starts_with("xfrm") {
        "ipsec"
    } else if iface.starts_with("tun") || iface.starts_with("utun") {
        "tun"
    } else if iface.starts_with("wg") {
        "wireguard"
    } else {
        "vpn"
    }
}

pub fn status_json_to_string(snapshot: &StatusSnapshot) -> String {
    let iface = snapshot.vpn.iface_str();
    let vpn_active = snapshot.vpn.state == crate::context::VpnState::Ready && !iface.is_empty();
    let api_engine = match snapshot.core_type {
        ResolvedCore::SingBox => "sing-box-native",
        ResolvedCore::Honk => match snapshot.honk_api_kind {
            HonkApiKind::Native => "honk-native",
            HonkApiKind::Clash => "clash",
        },
    };
    let core_running = snapshot.singbox_state == ServiceState::Running && snapshot.singbox_pid > 0;
    let memory_bytes = if snapshot.native_api.status.memory > 0 {
        snapshot.native_api.status.memory
    } else if snapshot.singbox_rss_kb > 0 {
        (snapshot.singbox_rss_kb as u64).saturating_mul(1024)
    } else {
        0
    };
    let tcp_cong = snapshot.tcp_congestion_str();

    let payload = JsonValue::Object(vec![
        (
            "daemon_running".to_string(),
            JsonValue::Bool(snapshot.daemon_running),
        ),
        (
            "daemon_pid".to_string(),
            if snapshot.atpd_pid > 0 {
                JsonValue::Number(snapshot.atpd_pid.to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "core_type".to_string(),
            JsonValue::String(snapshot.core_type.display_name().to_string()),
        ),
        ("core_running".to_string(), JsonValue::Bool(core_running)),
        (
            "core_pid".to_string(),
            if snapshot.singbox_pid > 0 {
                JsonValue::Number(snapshot.singbox_pid.to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "uptime_sec".to_string(),
            JsonValue::Number(snapshot.atpd_uptime_sec.max(0).to_string()),
        ),
        (
            "api_engine".to_string(),
            JsonValue::String(api_engine.to_string()),
        ),
        (
            "api_port".to_string(),
            JsonValue::Number(snapshot.api_port.to_string()),
        ),
        (
            "api_ready".to_string(),
            JsonValue::Bool(snapshot.native_api.valid),
        ),
        (
            "version".to_string(),
            if snapshot.native_api.version_valid {
                JsonValue::String(snapshot.native_api.version_str().to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "current_mode".to_string(),
            if snapshot.native_api.clash_mode_valid {
                JsonValue::String(snapshot.native_api.clash_mode_str().to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "mode_list".to_string(),
            JsonValue::Array(
                snapshot
                    .native_api
                    .clash_modes
                    .iter()
                    .cloned()
                    .map(JsonValue::String)
                    .collect(),
            ),
        ),
        ("vpn_active".to_string(), JsonValue::Bool(vpn_active)),
        (
            "vpn_interface".to_string(),
            if vpn_active {
                JsonValue::String(iface.to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "vpn_type".to_string(),
            if vpn_active {
                JsonValue::String(infer_vpn_type(iface).to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "tcp_congestion".to_string(),
            if !tcp_cong.is_empty() {
                JsonValue::String(tcp_cong.to_string())
            } else {
                JsonValue::Null
            },
        ),
        (
            "uplink_total".to_string(),
            JsonValue::Number(snapshot.native_api.status.uplink_total.max(0).to_string()),
        ),
        (
            "downlink_total".to_string(),
            JsonValue::Number(snapshot.native_api.status.downlink_total.max(0).to_string()),
        ),
        (
            "connections".to_string(),
            JsonValue::Number(
                snapshot
                    .native_api
                    .status
                    .connections_out
                    .max(0)
                    .to_string(),
            ),
        ),
        (
            "memory_bytes".to_string(),
            JsonValue::Number(memory_bytes.to_string()),
        ),
        (
            "atpd_version".to_string(),
            JsonValue::String(crate::version::get_full_version().to_string()),
        ),
        (
            "last_error".to_string(),
            match &snapshot.last_error {
                Some(err) => JsonValue::String(err.clone()),
                None => JsonValue::Null,
            },
        ),
    ]);

    payload.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from tests/test_status_render.c: render_with_pid
    fn render_with_pid(pid: i32) -> String {
        let mut kernel_release = [0u8; 256];
        let krel = b"6.1.0-test";
        kernel_release[..krel.len()].copy_from_slice(krel);

        let snapshot = StatusSnapshot {
            emoji_enabled: true,
            daemon_running: true,
            api_port: 9080,
            kernel_release,
            atpd_pid: pid,
            atpd_uptime_sec: 5,
            atpd_fd_count: 7,
            atpd_thread_count: 1,
            atpd_rss_kb: 1024,
            atpd_hwm_kb: 1280,
            singbox_pid: -1,
            cpu_temperature_c: -1,
            ..Default::default()
        };

        status_render_to_string(&snapshot, 0, true)
    }

    // Ported from tests/test_status_render.c: render_narrow
    fn render_narrow(emoji_enabled: bool) -> String {
        let mut kernel_release = [0u8; 256];
        let krel = b"6.1.0-test-kernel-release";
        kernel_release[..krel.len()].copy_from_slice(krel);

        let snapshot = StatusSnapshot {
            emoji_enabled,
            daemon_running: true,
            atpd_pid: 10101,
            singbox_state: ServiceState::Running,
            singbox_pid: 30303,
            singbox_healthy: true,
            kernel_release,
            ..Default::default()
        };

        status_render_to_string(&snapshot, 30, true)
    }

    // Ported from tests/test_status_render.c: render_with_native_api
    fn render_with_native_api(traffic_available: bool) -> String {
        let mut version = [0u8; 128];
        let ver = b"1.12.0";
        version[..ver.len()].copy_from_slice(ver);

        let mut clash_mode = [0u8; 64];
        let mode = b"Rule";
        clash_mode[..mode.len()].copy_from_slice(mode);

        let snapshot = StatusSnapshot {
            api_port: 9080,
            singbox_pid: 30303,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            singbox_uptime_sec: 10,
            singbox_fd_count: 8,
            singbox_thread_count: 4,
            singbox_rss_kb: 2048,
            singbox_hwm_kb: 4096,
            native_api: crate::status::NativeApiSnapshot {
                valid: true,
                version_valid: true,
                clash_mode_valid: true,
                status: crate::nativeapi::SingboxStatus {
                    goroutines: 17,
                    traffic_available,
                    ..Default::default()
                },
                version,
                clash_mode,
                ..Default::default()
            },
            ..Default::default()
        };

        status_render_to_string(&snapshot, 0, true)
    }

    // Ported from tests/test_status_render.c: render_service_state
    fn render_service_state(state: ServiceState, pid: i32, healthy: bool) -> String {
        let snapshot = StatusSnapshot {
            singbox_state: state,
            singbox_pid: pid,
            singbox_healthy: healthy,
            singbox_uptime_sec: -1,
            singbox_fd_count: -1,
            singbox_thread_count: -1,
            singbox_rss_kb: -1,
            singbox_hwm_kb: -1,
            singbox_cpu_tenths: -1,
            atpd_uptime_sec: -1,
            atpd_fd_count: -1,
            atpd_thread_count: -1,
            atpd_rss_kb: -1,
            atpd_hwm_kb: -1,
            cpu_temperature_c: -1,
            ..Default::default()
        };

        status_render_to_string(&snapshot, 0, true)
    }

    #[test]
    fn test_status_render_c_golden_mirrored() {
        assert_eq!(format_kb(512), "512 KB");
        assert_eq!(format_kb(1024), "1.00 MB");
        assert_eq!(format_kb(1024 * 1024), "1.00 GB");
        assert_eq!(format_bytes(123_456_789), "117.74 MB");
        // Mirrors tests/test_status_render.c main()
        let first = render_with_pid(10101);
        let second = render_with_pid(20202);

        assert!(!first.contains("\x1b["));
        assert!(first.contains("10101"));
        assert!(!first.contains("20202"));
        assert!(second.contains("20202"));
        assert!(!second.contains("10101"));
        assert!(first.contains("Peak RSS"));
        assert!(!first.contains("Data Path"));
        assert!(first.contains("6.1.0-test"));

        let headers = [
            "📊 ATPD Status",
            "🚀 ATPD DAEMON",
            "📦 PROXY CORE",
            "🔌 NATIVE API & MODE",
            "🌐 VPN TUNNEL STATUS",
            "💻 SYSTEM",
        ];
        let narrow_emoji = render_narrow(true);
        let narrow = render_narrow(false);
        for h in &headers {
            assert!(first.contains(h), "first should contain {}", h);
            assert!(
                narrow_emoji.contains(h),
                "narrow_emoji should contain {}",
                h
            );
            assert!(!narrow.contains(h), "narrow should not contain {}", h);
        }
        assert!(narrow.contains("ATPD DAEMON"));
        assert!(narrow.contains("State: STANDALONE / DIRECT"));
        assert!(narrow_emoji.contains("State: STANDALONE / DIRECT"));
        assert!(!narrow_emoji.contains('ℹ'));
        assert!(!narrow_emoji.contains("\x1b["));
        assert!(narrow.contains("\n  |- Kernel: "));
        assert!(narrow_emoji.contains("\n  ├─ Kernel: "));
        assert!(!narrow.contains("6.1.0-test-kernel-release"));

        let mut kernel_release = [0u8; 256];
        let krel = b"6.1.0-test";
        kernel_release[..krel.len()].copy_from_slice(krel);

        let summary_snapshot = StatusSnapshot {
            daemon_running: true,
            atpd_pid: 10101,
            atpd_uptime_sec: 2,
            atpd_rss_kb: 1024,
            singbox_pid: 30303,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            singbox_uptime_sec: 1,
            singbox_rss_kb: 2048,
            kernel_release,
            ..Default::default()
        };

        let summary = status_summary_to_string(&summary_snapshot);
        assert!(summary.contains("ATPD:      RUNNING (PID: 10101)"));
        assert!(summary.contains("sing-box:  RUNNING / healthy (PID: 30303)"));
        assert!(summary.contains("Kernel:    6.1.0-test"));
        assert!(summary.contains("Data path: sing-box ebpf inbound"));

        let active = render_with_native_api(true);
        let standby = render_with_native_api(false);
        assert!(active.contains("Goroutines"));
        assert!(active.contains("17"));
        assert!(active.contains("1.12.0"));
        assert!(active.contains("Rule"));
        assert!(!active.contains("FCM"));
        assert!(!active.contains("MONITORS & SENSING"));
        assert!(!active.contains("Netlink Listener"));
        assert!(!active.contains("XFRM SA Listener"));
        assert_eq!(active, standby);
        assert!(!active.contains("owner snapshot unavailable"));

        let healthy = render_service_state(ServiceState::Running, 40401, true);
        let unhealthy = render_service_state(ServiceState::Running, 40402, false);
        let failed = render_service_state(ServiceState::Failed, 40403, false);
        let starting = render_service_state(ServiceState::Starting, 40404, false);
        assert!(healthy.contains("RUNNING / healthy"));
        assert!(!healthy.contains("RUNNING / unhealthy"));
        assert!(unhealthy.contains("RUNNING / unhealthy"));
        assert!(failed.contains("FAILED"));
        assert!(failed.contains("40403"));
        assert!(starting.contains("STARTING"));
    }

    #[test]
    fn test_status_render_with_tcp_congestion() {
        let mut kernel_release = [0u8; 256];
        let krel = b"6.1.162-sultan";
        kernel_release[..krel.len()].copy_from_slice(krel);

        let mut tcp_congestion = [0u8; 32];
        let cong = b"bbr3";
        tcp_congestion[..cong.len()].copy_from_slice(cong);

        let mut default_qdisc = [0u8; 32];
        let qdisc = b"fq";
        default_qdisc[..qdisc.len()].copy_from_slice(qdisc);

        let snapshot = StatusSnapshot {
            emoji_enabled: false,
            daemon_running: true,
            atpd_pid: 1234,
            kernel_release,
            tcp_congestion,
            default_qdisc,
            ..Default::default()
        };

        let rendered = status_render_to_string(&snapshot, 0, true);
        assert!(rendered.contains("TCP Congestion"));
        assert!(rendered.contains("bbr3 (fq)"));

        let summary = status_summary_to_string(&snapshot);
        assert!(summary.contains("TCP Cong:  bbr3 (fq)"));

        // Fallback when default_qdisc is empty
        let snapshot_no_qdisc = StatusSnapshot {
            emoji_enabled: false,
            daemon_running: true,
            atpd_pid: 1234,
            kernel_release,
            tcp_congestion,
            default_qdisc: [0u8; 32],
            ..Default::default()
        };
        let rendered_no_qdisc = status_render_to_string(&snapshot_no_qdisc, 0, true);
        assert!(rendered_no_qdisc.contains("TCP Congestion"));
        assert!(rendered_no_qdisc.contains("bbr3"));
        assert!(!rendered_no_qdisc.contains("bbr3 ("));

        let summary_no_qdisc = status_summary_to_string(&snapshot_no_qdisc);
        assert!(summary_no_qdisc.contains("TCP Cong:  bbr3\n"));
    }

    #[test]
    fn test_status_render_honk_core() {
        let mut snapshot = StatusSnapshot {
            emoji_enabled: false,
            core_type: crate::config::ResolvedCore::Honk,
            honk_api_kind: crate::config::HonkApiKind::Clash,
            daemon_running: true,
            api_port: 9090,
            atpd_pid: 1000,
            singbox_pid: 2000,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            ..Default::default()
        };
        snapshot.native_api.valid = true;
        snapshot.native_api.status.goroutines = -1;
        snapshot.native_api.version_valid = true;
        snapshot.native_api.version[..10].copy_from_slice(b"honk 0.2.0");

        let rendered = status_render_to_string(&snapshot, 0, true);
        assert!(rendered.contains("Clash API (Port 9090)"));
        assert!(rendered.contains("honk 0.2.0"));
        assert!(!rendered.contains("Goroutines"));
        assert!(rendered.contains("N/A"));

        snapshot.honk_api_kind = crate::config::HonkApiKind::Native;
        snapshot.api_port = 9527;
        let native_rendered = status_render_to_string(&snapshot, 0, true);
        assert!(native_rendered.contains("Honk Native API (Port 9527)"));
        assert!(!native_rendered.contains("Clash API (Port"));

        let summary = status_summary_to_string(&snapshot);
        assert!(summary.contains("honk-box:  RUNNING / healthy (PID: 2000)"));
        assert!(summary.contains("Data path: honk-box eBPF datapath"));
    }

    #[test]
    fn test_status_json_serialization() {
        let mut tcp_congestion = [0u8; 32];
        tcp_congestion[..3].copy_from_slice(b"bbr");

        let mut vpn = StatusSnapshot::default().vpn;
        vpn.state = crate::context::VpnState::Ready;
        vpn.iface[..6].copy_from_slice(b"ipsec0");

        let mut snapshot = StatusSnapshot {
            core_type: ResolvedCore::Honk,
            honk_api_kind: HonkApiKind::Native,
            daemon_running: true,
            api_port: 9527,
            tcp_congestion,
            atpd_pid: 1001,
            atpd_uptime_sec: 321,
            singbox_pid: 2002,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            vpn,
            ..Default::default()
        };
        snapshot.native_api.valid = true;
        snapshot.native_api.version_valid = true;
        snapshot.native_api.version[..10].copy_from_slice(b"honk 0.2.0");
        snapshot.native_api.clash_mode_valid = true;
        snapshot.native_api.clash_mode[..4].copy_from_slice(b"Rule");
        snapshot.native_api.clash_modes = vec![
            "Rule".to_string(),
            "Global".to_string(),
            "Direct".to_string(),
            "Google VPN".to_string(),
        ];
        snapshot.native_api.status.uplink_total = 1024;
        snapshot.native_api.status.downlink_total = 4096;
        snapshot.native_api.status.connections_out = 7;
        snapshot.native_api.status.memory = 16_777_216;

        let raw = status_json_to_string(&snapshot);
        assert!(!raw.contains('\n'), "status --json must be a single line");
        let parsed = crate::utils::json::parse_str(&raw).expect("valid JSON");
        assert_eq!(
            parsed.get("daemon_running").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            parsed.get("daemon_pid").and_then(|v| v.as_i64()),
            Some(1001)
        );
        assert_eq!(
            parsed.get("core_type").and_then(|v| v.as_str()),
            Some("honk-box")
        );
        assert_eq!(
            parsed.get("core_running").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(parsed.get("core_pid").and_then(|v| v.as_i64()), Some(2002));
        assert_eq!(parsed.get("uptime_sec").and_then(|v| v.as_i64()), Some(321));
        assert_eq!(
            parsed.get("api_engine").and_then(|v| v.as_str()),
            Some("honk-native")
        );
        assert_eq!(parsed.get("api_port").and_then(|v| v.as_i64()), Some(9527));
        assert_eq!(
            parsed.get("api_ready").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            parsed.get("version").and_then(|v| v.as_str()),
            Some("honk 0.2.0")
        );
        assert_eq!(
            parsed.get("current_mode").and_then(|v| v.as_str()),
            Some("Rule")
        );
        let modes: Vec<&str> = parsed
            .get("mode_list")
            .and_then(|v| v.as_array())
            .expect("mode_list array")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(modes, vec!["Rule", "Global", "Direct", "Google VPN"]);
        assert_eq!(
            parsed.get("vpn_active").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            parsed.get("vpn_interface").and_then(|v| v.as_str()),
            Some("ipsec0")
        );
        assert_eq!(
            parsed.get("vpn_type").and_then(|v| v.as_str()),
            Some("ipsec")
        );
        assert_eq!(
            parsed.get("tcp_congestion").and_then(|v| v.as_str()),
            Some("bbr")
        );
        assert_eq!(
            parsed.get("uplink_total").and_then(|v| v.as_i64()),
            Some(1024)
        );
        assert_eq!(
            parsed.get("downlink_total").and_then(|v| v.as_i64()),
            Some(4096)
        );
        assert_eq!(parsed.get("connections").and_then(|v| v.as_i64()), Some(7));
        assert_eq!(
            parsed.get("memory_bytes").and_then(|v| v.as_u64()),
            Some(16_777_216)
        );
    }

    #[test]
    fn test_status_render_responsive_widths() {
        let mut kernel_release = [0u8; 256];
        let krel = b"6.1.0-test";
        kernel_release[..krel.len()].copy_from_slice(krel);

        let mut tcp_congestion = [0u8; 32];
        let cong = b"bbr";
        tcp_congestion[..cong.len()].copy_from_slice(cong);

        let mut default_qdisc = [0u8; 32];
        let qdisc = b"fq";
        default_qdisc[..qdisc.len()].copy_from_slice(qdisc);

        let mut vpn = StatusSnapshot::default().vpn;
        vpn.state = crate::context::VpnState::Ready;
        vpn.iface[..5].copy_from_slice(b"tun0\0");
        let snapshot = StatusSnapshot {
            vpn,
            traffic_available: true,
            vpn_rx_bytes: 123_456_789,
            vpn_tx_bytes: 987_654_321,
            emoji_enabled: true,
            daemon_running: true,
            api_port: 9080,
            kernel_release,
            tcp_congestion,
            default_qdisc,
            atpd_pid: 1234,
            atpd_uptime_sec: 120,
            atpd_fd_count: 5,
            atpd_thread_count: 3,
            atpd_rss_kb: 2048,
            atpd_hwm_kb: 4096,
            singbox_pid: 5678,
            singbox_state: ServiceState::Running,
            singbox_healthy: true,
            singbox_uptime_sec: 100,
            cpu_temperature_c: 42,
            ..Default::default()
        };

        for (no_color, emoji) in [(false, true), (true, true), (true, false)] {
            let snapshot = StatusSnapshot {
                emoji_enabled: emoji,
                ..snapshot.clone()
            };
            for width in [30, 45, 60, 80, 120, 200] {
                let rendered = status_render_to_string(&snapshot, width, no_color);
                assert!(!rendered.is_empty());
                assert!(rendered.contains("CONNECTED"));
                if !emoji {
                    assert!(
                        rendered.is_ascii(),
                        "non-ASCII output with emoji off: {}",
                        rendered
                    );
                }
                if no_color {
                    assert!(!rendered.contains("\x1b["));
                }
                for line in rendered.lines() {
                    // Strip ANSI escape codes to measure visible length
                    let visible: String = {
                        let mut in_esc = false;
                        line.chars()
                            .filter(|c| {
                                if *c == '\x1b' {
                                    in_esc = true;
                                    false
                                } else if in_esc {
                                    if *c == 'm' {
                                        in_esc = false;
                                    }
                                    false
                                } else {
                                    true
                                }
                            })
                            .collect()
                    };
                    let display_w = crate::ui::str_display_width(&visible);
                    assert!(
                        display_w <= width,
                        "Line '{}' display width {} exceeds max_allowed {} at width {}",
                        visible,
                        display_w,
                        width,
                        width
                    );
                    if visible.starts_with('━') || visible.starts_with("==") {
                        let expected = if width < 60 { width } else { width.min(90) };
                        assert_eq!(display_w, expected, "title rule '{}' at {}", visible, width);
                    }
                    if width >= 60
                        && (visible.contains('─') || visible.contains("--"))
                        && !visible.starts_with("  ")
                    {
                        assert_eq!(
                            display_w,
                            width.min(90),
                            "section header '{}' at {}",
                            visible,
                            width
                        );
                    }
                }
                assert!(
                    !rendered.contains("\n\n\n"),
                    "double blank line at width {}",
                    width
                );
            }
        }
    }
}
