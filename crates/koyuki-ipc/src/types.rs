//! Shared JSON request/response and WebSocket event types for Koyuki Local IPC.

use koyuki_core::PeerPresence;
use koyuki_proto::{DeviceMeta, PeerRecord};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfInfo {
    pub meta: DeviceMeta,
    pub relay_url: Option<String>,
    pub direct_addrs: Vec<String>,
    pub trusted_peers: usize,
    pub ipc_addr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerView {
    pub record: PeerRecord,
    pub presence: PeerPresence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairReq {
    #[serde(default = "default_pair_ttl")]
    pub ttl_secs: u64,
    /// Let only this device use the ticket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_node_id: Option<String>,
}

fn default_pair_ttl() -> u64 {
    120
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairResp {
    pub ticket: String,
    pub expires_in_secs: u64,
    /// Echo of the request. Missing from a koyukid that can't bind a ticket to a device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinReq {
    pub ticket: String,
    /// Refuse the ticket of any other device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReq {
    pub bytes: u64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct PruneReq {
    #[serde(default)]
    pub peer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
}

/// Real-time events streamed over `WS /v1/events`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum IpcEvent {
    Presence(PeerPresence),
    Message {
        from_node_id: String,
        from_name: String,
        channel: String,
        payload_b64: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
}

/// Control frame sent when a remote peer opens a `ByteStream` on `/v1/channels/{ch}/accept`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamOpenNotice {
    pub event: String,
    pub from_node_id: String,
    pub from_name: String,
    pub channel: String,
    pub meta_b64: String,
}
