//! Blocking HTTP/1.1 JSON client for `honk` Native API (`/api/v1/*`).

use super::clash::parse_http_json_response;
use super::client::{ClientError, HttpEndpoint};
use super::proto::ProtoError;
use super::status::{SingboxClashModeStatus, SingboxStatus, SINGBOX_MAX_CLASH_MODES};
use crate::config::DEFAULT_HONK_NATIVE_API_PORT;
use crate::utils::json::{self, JsonValue};
use std::io;
use std::time::Duration;

const MAX_HONK_NATIVE_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HonkNativeClient {
    endpoint: HttpEndpoint,
}

impl HonkNativeClient {
    pub fn new(
        host: &str,
        port: u16,
        secret: &str,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        Ok(Self {
            endpoint: HttpEndpoint::new(
                host,
                port,
                DEFAULT_HONK_NATIVE_API_PORT as u16,
                secret,
                timeout,
            )?,
        })
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), ClientError> {
        let extra = if body.is_some() {
            "Accept: application/json\r\nUser-Agent: ATPd-HonkNative/1.0\r\nContent-Type: application/json\r\n"
        } else {
            "Accept: application/json\r\nUser-Agent: ATPd-HonkNative/1.0\r\n"
        };

        self.endpoint.exchange(
            method,
            path,
            extra,
            body,
            MAX_HONK_NATIVE_RESPONSE_BYTES,
            |raw, eof| {
                parse_http_json_response(
                    raw,
                    eof,
                    MAX_HONK_NATIVE_RESPONSE_BYTES,
                    "Honk Native API",
                )
            },
        )
    }

    /// Probe Honk Native API readiness via `GET /api/v1/version`.
    pub fn health_check(&self) -> Result<(), ClientError> {
        let _ = self.get_version()?;
        Ok(())
    }

    pub fn get_version(&self) -> Result<String, ClientError> {
        let (_, body) = self.request("GET", "/api/v1/version", None)?;
        let doc = json::parse_slice(&body)
            .map_err(|e| ClientError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;

        if let Some(engine) = doc.get("engine") {
            if let Some(ver) = engine.get("version").and_then(|v| v.as_str()) {
                if !ver.is_empty() {
                    let name = engine.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    if !name.is_empty() && !ver.starts_with(name) {
                        return Ok(format!("{} {}", name, ver));
                    }
                    return Ok(ver.to_string());
                }
            }
        }

        let ver = doc
            .get("version")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or(ClientError::Proto(ProtoError::FieldNotFound(1)))?;
        Ok(ver.to_string())
    }

    pub fn get_status(&self) -> Result<SingboxStatus, ClientError> {
        let (_, body) = self.request("GET", "/api/v1/runtime", None)?;
        let doc = json::parse_slice(&body)
            .map_err(|e| ClientError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;

        let mut status = SingboxStatus {
            goroutines: -1,
            traffic_available: true,
            ..Default::default()
        };

        if let Some(traffic) = doc.get("traffic") {
            if let Some(conns) = traffic.get("connections") {
                let total = parse_json_u64(conns.get("total")).unwrap_or_else(|| {
                    parse_json_u64(conns.get("tcp"))
                        .unwrap_or(0)
                        .saturating_add(parse_json_u64(conns.get("udp")).unwrap_or(0))
                });
                status.connections_out = total.min(i32::MAX as u64) as i32;
            }
            if let Some(bytes) = traffic.get("bytes") {
                if let Some(up) = parse_json_i64(bytes.get("upload")) {
                    status.uplink_total = up;
                }
                if let Some(down) = parse_json_i64(bytes.get("download")) {
                    status.downlink_total = down;
                }
            }
            if let Some(rates) = traffic.get("rates") {
                if let Some(up) = parse_json_i64(rates.get("upload_bytes_per_second")) {
                    status.uplink = up;
                }
                if let Some(down) = parse_json_i64(rates.get("download_bytes_per_second")) {
                    status.downlink = down;
                }
            }
        }

        if let Ok((_, mem_body)) = self.request("GET", "/api/v1/runtime/memory", None) {
            if let Ok(mem_doc) = json::parse_slice(&mem_body) {
                let rss = parse_json_u64(mem_doc.get("process").and_then(|p| p.get("rss_bytes")))
                    .or_else(|| {
                        parse_json_u64(mem_doc.get("cgroup").and_then(|c| c.get("current_bytes")))
                    })
                    .or_else(|| parse_json_u64(mem_doc.get("rss_bytes")));
                if let Some(bytes) = rss {
                    status.memory = bytes;
                }
            }
        }

        Ok(status)
    }

    pub fn get_clash_mode_status(&self) -> Result<SingboxClashModeStatus, ClientError> {
        let (_, body) = self.request("GET", "/api/v1/x-honk/runtime/mode", None)?;
        let doc = json::parse_slice(&body)
            .map_err(|e| ClientError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;

        let current_mode = doc
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        let mut modes = Vec::new();
        if let Some(arr) = doc.get("mode_list").and_then(|v| v.as_array()) {
            for item in arr.iter().take(SINGBOX_MAX_CLASH_MODES) {
                if let Some(s) = item.as_str() {
                    if !s.is_empty() {
                        modes.push(s.to_string());
                    }
                }
            }
        }
        if modes.is_empty() {
            modes.push("Rule".to_string());
            modes.push("Global".to_string());
            modes.push("Direct".to_string());
        }

        Ok(SingboxClashModeStatus {
            modes,
            current_mode,
        })
    }

    pub fn set_clash_mode(&self, mode: &str) -> Result<(), ClientError> {
        if mode.is_empty() {
            return Err(ClientError::InvalidMode("empty mode".to_string()));
        }
        let mut payload = String::from("{\"mode\":");
        json::push_escaped_string(&mut payload, mode);
        payload.push('}');
        let _ = self.request(
            "PUT",
            "/api/v1/x-honk/runtime/mode",
            Some(payload.as_bytes()),
        )?;
        Ok(())
    }
}

fn parse_json_u64(val: Option<&JsonValue>) -> Option<u64> {
    let v = val?;
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
}

fn parse_json_i64(val: Option<&JsonValue>) -> Option<i64> {
    let v = val?;
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|u| i64::try_from(u).ok()))
        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
}
