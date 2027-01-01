//! Wire protocol, framing codecs, and pairing ticket definitions for Koyuki.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// ALPN for operational peer-to-peer streams between trusted Koyuki devices.
pub const ALPN_MAIN: &[u8] = b"/koyuki/v1";

/// ALPN used exclusively during an active short-lived pairing window.
pub const ALPN_PAIR: &[u8] = b"/koyuki/pair/1";

/// Current wire protocol version.
pub const PROTO_VERSION: u8 = 1;

/// Maximum payload size for framed control/event messages (4 MiB).
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum channel name length in UTF-8 bytes.
pub const MAX_CHANNEL_LEN: usize = 128;

/// Prefix for encoded invite tickets (`koyuki1:<base64url>`).
pub const TICKET_PREFIX: &str = "koyuki1:";

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u8),
    #[error("unknown stream kind: {0}")]
    UnknownKind(u8),
    #[error("invalid channel name: {0}")]
    InvalidChannel(String),
    #[error("payload too large: {size} bytes (max {max})")]
    PayloadTooLarge { size: usize, max: usize },
    #[error("invalid ticket format: {0}")]
    InvalidTicket(String),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("utf8 error: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

/// Current UNIX timestamp in seconds.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Operating system tag of a Koyuki device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceOs {
    Linux,
    Windows,
    Android,
    MacOs,
    Other(String),
}

impl DeviceOs {
    pub fn current() -> Self {
        match std::env::consts::OS {
            "linux" => Self::Linux,
            "windows" => Self::Windows,
            "android" => Self::Android,
            "macos" => Self::MacOs,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Android => "android",
            Self::MacOs => "macos",
            Self::Other(s) => s.as_str(),
        }
    }
}

/// Public identity metadata for a Koyuki node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceMeta {
    pub node_id: String,
    pub name: String,
    pub os: DeviceOs,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Trust state of a peer in the local registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerStatus {
    Trusted,
    Revoked,
}

/// Stored record for a paired or revoked peer device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecord {
    pub node_id: String,
    pub name: String,
    pub os: DeviceOs,
    #[serde(default)]
    pub capabilities: Vec<String>,
    pub status: PeerStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_addrs: Vec<String>,
    pub updated_at_unix: u64,
}

impl PeerRecord {
    pub fn trusted_from_meta(
        meta: DeviceMeta,
        relay_url: Option<String>,
        direct_addrs: Vec<String>,
    ) -> Self {
        Self {
            node_id: meta.node_id,
            name: meta.name,
            os: meta.os,
            capabilities: meta.capabilities,
            status: PeerStatus::Trusted,
            relay_url,
            direct_addrs,
            updated_at_unix: now_unix(),
        }
    }
}

/// Single-use short-lived pairing ticket encoded for terminal/QR enrollment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingTicket {
    pub version: u8,
    pub inviter: DeviceMeta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_addrs: Vec<String>,
    pub pair_secret: String,
    pub expires_at_unix: u64,
}

impl PairingTicket {
    pub fn encode(&self) -> Result<String, ProtoError> {
        let json = serde_json::to_vec(self)?;
        Ok(format!("{}{}", TICKET_PREFIX, URL_SAFE_NO_PAD.encode(json)))
    }

    pub fn decode(raw: &str) -> Result<Self, ProtoError> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix(TICKET_PREFIX)
            .ok_or_else(|| ProtoError::InvalidTicket("missing koyuki1: prefix".into()))?;
        let bytes = URL_SAFE_NO_PAD.decode(body)?;
        let ticket: Self = serde_json::from_slice(&bytes)?;
        if ticket.version != PROTO_VERSION {
            return Err(ProtoError::UnsupportedVersion(ticket.version));
        }
        Ok(ticket)
    }

    pub fn is_expired(&self) -> bool {
        now_unix() > self.expires_at_unix
    }
}

/// Sent by the joining device over `/koyuki/pair/1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    pub pair_secret: String,
    pub joiner: DeviceMeta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_addrs: Vec<String>,
    /// Existing trusted/revoked roster held by the joining device for bidirectional mesh sync.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roster: Vec<PeerRecord>,
}

/// Sent back by the inviter over `/koyuki/pair/1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub accepted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inviter: Option<DeviceMeta>,
    /// Existing trusted/revoked roster to seed the newly joined device.
    #[serde(default)]
    pub roster: Vec<PeerRecord>,
}

/// Stream header discriminant for `/koyuki/v1` QUIC streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StreamKind {
    Message = 1,
    ByteStream = 2,
    Ping = 3,
    Bench = 4,
    RosterSync = 5,
}

impl TryFrom<u8> for StreamKind {
    type Error = ProtoError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Message),
            2 => Ok(Self::ByteStream),
            3 => Ok(Self::Ping),
            4 => Ok(Self::Bench),
            5 => Ok(Self::RosterSync),
            other => Err(ProtoError::UnknownKind(other)),
        }
    }
}

/// Validate a channel name (e.g. `koyuki.fs`, `koyuki.clip`).
pub fn validate_channel(channel: &str) -> Result<(), ProtoError> {
    if channel.is_empty() || channel.len() > MAX_CHANNEL_LEN {
        return Err(ProtoError::InvalidChannel(channel.to_string()));
    }
    if !channel
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(ProtoError::InvalidChannel(channel.to_string()));
    }
    Ok(())
}

/// Framed message header + payload over `/koyuki/v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: StreamKind,
    pub channel: String,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn encode(&self) -> Result<Vec<u8>, ProtoError> {
        validate_channel(&self.channel)?;
        if self.payload.len() > MAX_MESSAGE_BYTES {
            return Err(ProtoError::PayloadTooLarge {
                size: self.payload.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        let chan_bytes = self.channel.as_bytes();
        let mut out = Vec::with_capacity(8 + chan_bytes.len() + self.payload.len());
        out.push(PROTO_VERSION);
        out.push(self.kind as u8);
        out.extend_from_slice(&(chan_bytes.len() as u16).to_be_bytes());
        out.extend_from_slice(chan_bytes);
        out.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        if bytes.len() < 8 {
            return Err(ProtoError::InvalidTicket("frame too short".into()));
        }
        let ver = bytes[0];
        if ver != PROTO_VERSION {
            return Err(ProtoError::UnsupportedVersion(ver));
        }
        let kind = StreamKind::try_from(bytes[1])?;
        let chan_len = u16::from_be_bytes([bytes[2], bytes[3]]) as usize;
        if bytes.len() < 4 + chan_len + 4 {
            return Err(ProtoError::InvalidTicket("truncated frame header".into()));
        }
        let channel = String::from_utf8(bytes[4..4 + chan_len].to_vec())?;
        validate_channel(&channel)?;
        let len_off = 4 + chan_len;
        let payload_len = u32::from_be_bytes([
            bytes[len_off],
            bytes[len_off + 1],
            bytes[len_off + 2],
            bytes[len_off + 3],
        ]) as usize;
        if payload_len > MAX_MESSAGE_BYTES {
            return Err(ProtoError::PayloadTooLarge {
                size: payload_len,
                max: MAX_MESSAGE_BYTES,
            });
        }
        let payload_start = len_off + 4;
        if bytes.len() < payload_start + payload_len {
            return Err(ProtoError::InvalidTicket("truncated frame payload".into()));
        }
        let payload = bytes[payload_start..payload_start + payload_len].to_vec();
        Ok(Self {
            kind,
            channel,
            payload,
        })
    }
}

/// Payload for `koyuki.core.ping` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PongPayload {
    pub responder: DeviceMeta,
    pub sent_at_ms: u64,
    pub responder_unix: u64,
}

/// Payload for `koyuki.core.bench` summary response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchResult {
    pub bytes_received: u64,
    pub elapsed_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_ticket_roundtrip() {
        let ticket = PairingTicket {
            version: PROTO_VERSION,
            inviter: DeviceMeta {
                node_id: "abc123".into(),
                name: "laptop-hyprland".into(),
                os: DeviceOs::Linux,
                capabilities: vec!["desktop".into()],
            },
            relay_url: Some("https://relay.example.com".into()),
            direct_addrs: vec!["192.168.1.10:12345".into()],
            pair_secret: "secret_token".into(),
            expires_at_unix: now_unix() + 120,
        };
        let encoded = ticket.encode().expect("encode");
        assert!(encoded.starts_with(TICKET_PREFIX));
        let decoded = PairingTicket::decode(&encoded).expect("decode");
        assert_eq!(ticket, decoded);
        assert!(!decoded.is_expired());
    }

    #[test]
    fn frame_roundtrip() {
        let frame = Frame {
            kind: StreamKind::Message,
            channel: "koyuki.clip".into(),
            payload: b"hello koyuki".to_vec(),
        };
        let raw = frame.encode().expect("encode");
        let decoded = Frame::decode(&raw).expect("decode");
        assert_eq!(frame, decoded);
    }

    #[test]
    fn invalid_channel_rejected() {
        assert!(validate_channel("").is_err());
        assert!(validate_channel("koyuki/bad").is_err());
        assert!(validate_channel("koyuki.fs_v1-ok").is_ok());
    }
}
