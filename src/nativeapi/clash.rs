//! Blocking HTTP/1.1 JSON client for `honk` Clash-compatible REST API.

use super::client::{ClientError, DEFAULT_API_HOST};
use super::proto::ProtoError;
use super::status::{SingboxClashModeStatus, SingboxStatus, SINGBOX_MAX_CLASH_MODES};
use crate::config::DEFAULT_HONK_API_PORT;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::time::Duration;

const MAX_CLASH_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ClashClient {
    host: String,
    port: u16,
    secret: String,
    timeout: Duration,
}

impl ClashClient {
    pub fn new(
        host: &str,
        port: u16,
        secret: &str,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        let clean_host = if host.is_empty() {
            DEFAULT_API_HOST
        } else {
            host
        };

        clean_host
            .parse::<Ipv4Addr>()
            .map_err(|_| ClientError::InvalidHost(clean_host.to_string()))?;

        let effective_port = if port > 0 {
            port
        } else {
            DEFAULT_HONK_API_PORT as u16
        };

        Ok(Self {
            host: clean_host.to_string(),
            port: effective_port,
            secret: secret.to_string(),
            timeout,
        })
    }

    fn connect(&self) -> Result<TcpStream, ClientError> {
        let ip = self
            .host
            .parse::<Ipv4Addr>()
            .map_err(|_| ClientError::InvalidHost(self.host.clone()))?;
        let addr = SocketAddr::V4(SocketAddrV4::new(ip, self.port));
        let stream = TcpStream::connect_timeout(&addr, self.timeout)?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        Ok(stream)
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), ClientError> {
        let mut stream = self.connect()?;

        let mut req = Vec::with_capacity(512 + body.map_or(0, |b| b.len()));
        req.extend_from_slice(
            format!(
                "{} {} HTTP/1.1\r\nHost: {}:{}\r\nAccept: application/json\r\nUser-Agent: ATPd-Clash/1.0\r\n",
                method, path, self.host, self.port
            )
            .as_bytes(),
        );
        if !self.secret.is_empty() {
            req.extend_from_slice(format!("Authorization: Bearer {}\r\n", self.secret).as_bytes());
        }
        if let Some(payload) = body {
            req.extend_from_slice(
                format!(
                    "Content-Type: application/json\r\nContent-Length: {}\r\n",
                    payload.len()
                )
                .as_bytes(),
            );
        }
        req.extend_from_slice(b"Connection: close\r\n\r\n");
        if let Some(payload) = body {
            req.extend_from_slice(payload);
        }

        stream.write_all(&req)?;

        let mut raw = Vec::with_capacity(4096);
        let mut tmp = [0u8; 4096];
        let mut header_end: Option<usize> = None;

        while raw.len() < MAX_CLASH_RESPONSE_BYTES {
            let n = match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(ClientError::Io(e)),
            };
            if raw.len().saturating_add(n) > MAX_CLASH_RESPONSE_BYTES {
                return Err(ClientError::Proto(ProtoError::BufferOverflow));
            }
            raw.extend_from_slice(&tmp[..n]);
            if header_end.is_none() {
                header_end = raw.windows(4).position(|w| w == b"\r\n\r\n");
            }
        }

        let hend = header_end.ok_or(ClientError::IncompleteResponse)?;
        let header_str = std::str::from_utf8(&raw[..hend])
            .map_err(|_| ClientError::Proto(ProtoError::InvalidString))?;

        let mut lines = header_str.split("\r\n");
        let status_line = lines.next().ok_or(ClientError::IncompleteResponse)?;
        let status_code: u16 = status_line
            .split_ascii_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or(ClientError::IncompleteResponse)?;

        let mut content_length: Option<usize> = None;
        let mut is_chunked = false;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let k_low = k.trim().to_ascii_lowercase();
                let v_trim = v.trim();
                if k_low == "content-length" {
                    content_length = v_trim.parse().ok();
                } else if k_low == "transfer-encoding"
                    && v_trim.to_ascii_lowercase().contains("chunked")
                {
                    is_chunked = true;
                }
            }
        }

        let raw_body = &raw[hend + 4..];
        let parsed_body = if is_chunked {
            decode_chunked_body(raw_body)?
        } else if let Some(cl) = content_length {
            if cl > MAX_CLASH_RESPONSE_BYTES {
                return Err(ClientError::Proto(ProtoError::BufferOverflow));
            }
            if raw_body.len() < cl {
                return Err(ClientError::IncompleteResponse);
            }
            raw_body[..cl].to_vec()
        } else {
            raw_body.to_vec()
        };

        if !(200..300).contains(&status_code) {
            return Err(ClientError::Io(io::Error::other(format!(
                "HTTP {} from Clash API",
                status_code
            ))));
        }

        Ok((status_code, parsed_body))
    }

    /// Probe Clash API readiness via `GET /version`.
    pub fn health_check(&self) -> Result<(), ClientError> {
        let _ = self.get_version()?;
        Ok(())
    }

    pub fn get_version(&self) -> Result<String, ClientError> {
        let (_, body) = self.request("GET", "/version", None)?;
        let doc: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| ClientError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
        let ver = doc
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or(ClientError::Proto(ProtoError::FieldNotFound(1)))?;
        Ok(ver.to_string())
    }

    pub fn get_status(&self) -> Result<SingboxStatus, ClientError> {
        let (_, body) = self.request("GET", "/connections", None)?;
        let doc: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| ClientError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;

        let uplink_total = doc.get("uploadTotal").and_then(|v| v.as_i64()).unwrap_or(0);
        let downlink_total = doc
            .get("downloadTotal")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let memory = doc.get("memory").and_then(|v| v.as_u64()).unwrap_or(0);
        let conns = doc
            .get("connections")
            .and_then(|v| v.as_array())
            .map_or(0, |arr| arr.len().min(i32::MAX as usize) as i32);

        Ok(SingboxStatus {
            memory,
            goroutines: -1,
            connections_in: 0,
            connections_out: conns,
            traffic_available: true,
            uplink: 0,
            downlink: 0,
            uplink_total,
            downlink_total,
        })
    }

    pub fn get_clash_mode_status(&self) -> Result<SingboxClashModeStatus, ClientError> {
        let (_, body) = self.request("GET", "/configs", None)?;
        let doc: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| ClientError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;

        let current_mode = doc
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        let mut modes = Vec::new();
        if let Some(arr) = doc.get("mode-list").and_then(|v| v.as_array()) {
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
        let payload = serde_json::json!({ "mode": mode }).to_string();
        let _ = self.request("PATCH", "/configs", Some(payload.as_bytes()))?;
        Ok(())
    }
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, ClientError> {
    let mut out = Vec::new();
    let mut pos = 0;

    loop {
        let line_rel = raw[pos..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or(ClientError::Proto(ProtoError::MalformedChunk))?;
        let size_line = std::str::from_utf8(&raw[pos..pos + line_rel])
            .map_err(|_| ClientError::Proto(ProtoError::MalformedChunk))?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| ClientError::Proto(ProtoError::MalformedChunk))?;
        pos += line_rel + 2;

        if chunk_len == 0 {
            return Ok(out);
        }
        if out.len().saturating_add(chunk_len) > MAX_CLASH_RESPONSE_BYTES {
            return Err(ClientError::Proto(ProtoError::BufferOverflow));
        }
        if raw.len().saturating_sub(pos) < chunk_len + 2 {
            return Err(ClientError::IncompleteResponse);
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
        if &raw[pos..pos + 2] != b"\r\n" {
            return Err(ClientError::Proto(ProtoError::MalformedChunk));
        }
        pos += 2;
    }
}
