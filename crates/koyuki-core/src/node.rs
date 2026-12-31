//! Core P2P QUIC mesh node powered by `iroh` (non-VPN, NetBird-safe).

use crate::storage::{KoyukiPaths, LocalIdentity, PeerStore};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::endpoint::{Connection, Incoming, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr};
use koyuki_proto::{
    ALPN_MAIN, ALPN_PAIR, BenchResult, DeviceMeta, Frame, MAX_MESSAGE_BYTES, PROTO_VERSION,
    PairRequest, PairResponse, PairingTicket, PeerRecord, PeerStatus, PongPayload, StreamKind,
    now_unix, validate_channel,
};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot};
use tracing::{debug, info, warn};

/// Message received on a multiplexed `koyuki.*` channel from a trusted peer.
#[derive(Debug, Clone)]
pub struct IncomingMessage {
    pub from_node_id: String,
    pub from_name: String,
    pub channel: String,
    pub payload: Vec<u8>,
}

/// Diagnostic result of a P2P ping.
#[derive(Debug, Clone)]
pub struct PingReport {
    pub peer_name: String,
    pub peer_node_id: String,
    pub rtt_ms: f64,
    pub path: String,
    pub remote_addr: String,
}

/// Throughput result of a streaming benchmark.
#[derive(Debug, Clone)]
pub struct BenchReport {
    pub peer_name: String,
    pub bytes_sent: u64,
    pub elapsed_ms: u64,
    pub throughput_mbps: f64,
    pub path: String,
}

struct PairingWindow {
    secret: String,
    expires_at_unix: u64,
    completed_tx: Option<oneshot::Sender<PeerRecord>>,
}

/// Running Koyuki P2P node.
#[derive(Clone)]
pub struct KoyukiNode {
    endpoint: Endpoint,
    identity: LocalIdentity,
    peers: PeerStore,
    pairing: Arc<Mutex<Option<PairingWindow>>>,
    incoming_tx: broadcast::Sender<IncomingMessage>,
}

impl KoyukiNode {
    /// Start the P2P node using `presets::N0` (LAN + QUIC Hole Punch + Encrypted Relay).
    pub async fn start(paths: &KoyukiPaths) -> Result<Self> {
        let identity = LocalIdentity::load(paths)?;
        let peers = PeerStore::load_or_create(paths.peers_file())?;
        Self::start_with_builder(identity, peers, false).await
    }

    /// Start an isolated local-only node (for fast offline unit/integration tests).
    #[doc(hidden)]
    pub async fn start_local_only(paths: &KoyukiPaths) -> Result<Self> {
        let identity = LocalIdentity::load(paths)?;
        let peers = PeerStore::load_or_create(paths.peers_file())?;
        Self::start_with_builder(identity, peers, true).await
    }

    async fn start_with_builder(
        identity: LocalIdentity,
        peers: PeerStore,
        local_only: bool,
    ) -> Result<Self> {
        let mut builder = if local_only {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
        } else {
            let mut b = Endpoint::builder(presets::N0);
            if let Some(ref custom_relay) = identity.config.relay_url {
                let url = RelayUrl::from_str(custom_relay)
                    .with_context(|| format!("invalid relay_url in config: {custom_relay}"))?;
                b = b.relay_mode(RelayMode::Custom(RelayMap::from(url)));
            }
            b
        };

        builder = builder
            .secret_key(identity.secret_key.clone())
            .alpns(vec![ALPN_MAIN.to_vec(), ALPN_PAIR.to_vec()]);

        let endpoint = builder.bind().await.context("failed to bind iroh QUIC endpoint")?;
        let (incoming_tx, _) = broadcast::channel(256);

        let node = Self {
            endpoint,
            identity,
            peers,
            pairing: Arc::new(Mutex::new(None)),
            incoming_tx,
        };

        node.spawn_accept_loop();
        Ok(node)
    }

    /// Wait until the endpoint has discovered its home relay / network addresses.
    pub async fn wait_online(&self) {
        self.endpoint.online().await;
    }

    pub fn node_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub fn device_meta(&self) -> DeviceMeta {
        self.identity.device_meta()
    }

    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.endpoint.addr()
    }

    pub fn peers(&self) -> &PeerStore {
        &self.peers
    }

    pub fn subscribe_messages(&self) -> broadcast::Receiver<IncomingMessage> {
        self.incoming_tx.subscribe()
    }

    /// Open a single-use short-lived pairing window and return the encoded `koyuki1:...` ticket.
    pub fn create_pair_ticket(&self, ttl_secs: u64) -> Result<(String, oneshot::Receiver<PeerRecord>)> {
        let secret_bytes = SecretKey::generate().to_bytes();
        let pair_secret = URL_SAFE_NO_PAD.encode(secret_bytes);
        let expires_at_unix = now_unix().saturating_add(ttl_secs);

        let addr = self.endpoint.addr();
        let relay_url = addr.relay_urls().next().map(|u| u.to_string());
        let direct_addrs: Vec<String> = addr.ip_addrs().map(|a| a.to_string()).collect();

        let ticket = PairingTicket {
            version: PROTO_VERSION,
            inviter: self.device_meta(),
            relay_url,
            direct_addrs,
            pair_secret: pair_secret.clone(),
            expires_at_unix,
        };
        let encoded = ticket.encode()?;

        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self.pairing.lock().map_err(|_| anyhow!("pairing lock poisoned"))?;
            *guard = Some(PairingWindow {
                secret: pair_secret,
                expires_at_unix,
                completed_tx: Some(tx),
            });
        }

        Ok((encoded, rx))
    }

    /// Join an inviter device using an encoded `koyuki1:...` pairing ticket.
    pub async fn join_with_ticket(&self, raw_ticket: &str) -> Result<PeerRecord> {
        let ticket = PairingTicket::decode(raw_ticket)?;
        if ticket.is_expired() {
            return Err(anyhow!("pairing ticket has expired"));
        }

        let inviter_addr = build_endpoint_addr(
            &ticket.inviter.node_id,
            ticket.relay_url.as_deref(),
            &ticket.direct_addrs,
        )?;

        let conn = self
            .endpoint
            .connect(inviter_addr, ALPN_PAIR)
            .await
            .context("failed to connect to inviter for pairing")?;

        let (mut send, mut recv) = conn.open_bi().await.context("failed to open pair stream")?;

        let self_addr = self.endpoint.addr();
        let req = PairRequest {
            pair_secret: ticket.pair_secret,
            joiner: self.device_meta(),
            relay_url: self_addr.relay_urls().next().map(|u| u.to_string()),
            direct_addrs: self_addr.ip_addrs().map(|a| a.to_string()).collect(),
        };
        let req_bytes = serde_json::to_vec(&req)?;
        send.write_all(&req_bytes).await?;
        send.finish()?;

        let resp_bytes = recv.read_to_end(MAX_MESSAGE_BYTES).await?;
        let resp: PairResponse = serde_json::from_slice(&resp_bytes)?;
        conn.close(0u32.into(), b"pair done");

        if !resp.accepted {
            return Err(anyhow!(
                "pairing rejected by inviter: {}",
                resp.reason.unwrap_or_else(|| "unknown reason".into())
            ));
        }

        let inviter_meta = resp.inviter.unwrap_or(ticket.inviter);
        let inviter_record =
            PeerRecord::trusted_from_meta(inviter_meta, ticket.relay_url, ticket.direct_addrs);
        self.peers.upsert_trusted(inviter_record.clone())?;
        self.peers
            .merge_roster(resp.roster, &self.node_id().to_string())?;

        Ok(inviter_record)
    }

    /// Connect to a trusted peer resolved by name or NodeId prefix.
    pub async fn connect_trusted(&self, peer_query: &str) -> Result<(PeerRecord, Connection)> {
        let peer = self
            .peers
            .resolve(peer_query)
            .ok_or_else(|| anyhow!("unknown peer: {peer_query}"))?;
        if peer.status != PeerStatus::Trusted {
            return Err(anyhow!("peer '{}' is revoked", peer.name));
        }
        let addr = build_endpoint_addr(
            &peer.node_id,
            peer.relay_url.as_deref(),
            &peer.direct_addrs,
        )?;
        let conn = self
            .endpoint
            .connect(addr, ALPN_MAIN)
            .await
            .with_context(|| format!("failed to connect to peer '{}'", peer.name))?;
        Ok((peer, conn))
    }

    /// Ping a trusted peer over `/koyuki/v1`, measuring RTT and active transport path.
    pub async fn ping(&self, peer_query: &str) -> Result<PingReport> {
        let (peer, conn) = self.connect_trusted(peer_query).await?;
        let started = Instant::now();

        let (mut send, mut recv) = conn.open_bi().await?;
        let frame = Frame {
            kind: StreamKind::Ping,
            channel: "koyuki.core.ping".into(),
            payload: now_unix().to_be_bytes().to_vec(),
        };
        send.write_all(&frame.encode()?).await?;
        send.finish()?;

        let resp_bytes = recv.read_to_end(MAX_MESSAGE_BYTES).await?;
        let elapsed = started.elapsed();
        let _pong: PongPayload = serde_json::from_slice(&resp_bytes)?;

        let (path, remote_addr) = describe_connection_path(&conn);
        conn.close(0u32.into(), b"ping done");

        Ok(PingReport {
            peer_name: peer.name,
            peer_node_id: peer.node_id,
            rtt_ms: elapsed.as_secs_f64() * 1000.0,
            path,
            remote_addr,
        })
    }

    /// Stream `total_bytes` to a trusted peer to benchmark P2P throughput without buffering in RAM.
    pub async fn bench(&self, peer_query: &str, total_bytes: u64) -> Result<BenchReport> {
        let (peer, conn) = self.connect_trusted(peer_query).await?;
        let started = Instant::now();

        let (mut send, mut recv) = conn.open_bi().await?;
        // Header frame with empty payload followed by raw streaming bytes
        let header = Frame {
            kind: StreamKind::Bench,
            channel: "koyuki.core.bench".into(),
            payload: total_bytes.to_be_bytes().to_vec(),
        };
        send.write_all(&header.encode()?).await?;

        let chunk = vec![0xA5u8; 64 * 1024];
        let mut remaining = total_bytes;
        while remaining > 0 {
            let n = remaining.min(chunk.len() as u64) as usize;
            send.write_all(&chunk[..n]).await?;
            remaining -= n as u64;
        }
        send.finish()?;

        let resp_bytes = recv.read_to_end(64 * 1024).await?;
        let elapsed = started.elapsed();
        let result: BenchResult = serde_json::from_slice(&resp_bytes)?;
        let (path, _) = describe_connection_path(&conn);
        conn.close(0u32.into(), b"bench done");

        let secs = elapsed.as_secs_f64().max(0.000_001);
        let throughput_mbps = (result.bytes_received as f64 / (1024.0 * 1024.0)) / secs;

        Ok(BenchReport {
            peer_name: peer.name,
            bytes_sent: result.bytes_received,
            elapsed_ms: elapsed.as_millis() as u64,
            throughput_mbps,
            path,
        })
    }

    /// Send a framed control/event message on `channel` to a trusted peer.
    pub async fn send_message(&self, peer_query: &str, channel: &str, payload: Vec<u8>) -> Result<()> {
        validate_channel(channel)?;
        let (_peer, conn) = self.connect_trusted(peer_query).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        let frame = Frame {
            kind: StreamKind::Message,
            channel: channel.to_string(),
            payload,
        };
        send.write_all(&frame.encode()?).await?;
        send.finish()?;
        // Wait for minimal 1-byte ACK so delivery is confirmed before closing
        let _ = recv.read_to_end(64).await;
        conn.close(0u32.into(), b"msg done");
        Ok(())
    }

    /// Revoke a peer locally and best-effort push the tombstone to other trusted peers.
    pub async fn revoke_and_broadcast(&self, peer_query: &str) -> Result<PeerRecord> {
        let revoked = self.peers.revoke(peer_query)?;
        let roster = self.peers.list();
        self.broadcast_roster(roster).await;
        Ok(revoked)
    }

    async fn broadcast_roster(&self, roster: Vec<PeerRecord>) {
        let payload = match serde_json::to_vec(&roster) {
            Ok(p) => p,
            Err(_) => return,
        };
        for peer in self.peers.trusted_peers() {
            let node = self.clone();
            let data = payload.clone();
            tokio::spawn(async move {
                let addr = match build_endpoint_addr(
                    &peer.node_id,
                    peer.relay_url.as_deref(),
                    &peer.direct_addrs,
                ) {
                    Ok(a) => a,
                    Err(_) => return,
                };
                if let Ok(Ok(conn)) =
                    tokio::time::timeout(Duration::from_secs(3), node.endpoint.connect(addr, ALPN_MAIN))
                        .await
                    && let Ok((mut send, mut recv)) = conn.open_bi().await
                {
                    let frame = Frame {
                        kind: StreamKind::RosterSync,
                        channel: "koyuki.core.roster".into(),
                        payload: data,
                    };
                    if let Ok(encoded) = frame.encode() {
                        let _ = send.write_all(&encoded).await;
                        let _ = send.finish();
                        let _ = tokio::time::timeout(Duration::from_secs(2), recv.read_to_end(64)).await;
                    }
                    conn.close(0u32.into(), b"roster done");
                }
            });
        }
    }

    /// Gracefully close the underlying QUIC endpoint.
    pub async fn shutdown(&self) {
        self.endpoint.close().await;
    }

    fn spawn_accept_loop(&self) {
        let node = self.clone();
        tokio::spawn(async move {
            while let Some(incoming) = node.endpoint.accept().await {
                let n = node.clone();
                tokio::spawn(async move {
                    if let Err(err) = n.handle_incoming(incoming).await {
                        debug!("incoming connection ended: {err:#}");
                    }
                });
            }
        });
    }

    async fn handle_incoming(&self, incoming: Incoming) -> Result<()> {
        let conn = incoming.await.context("incoming QUIC handshake failed")?;
        let alpn = conn.alpn().to_vec();
        let remote_id = conn.remote_id();

        if alpn == ALPN_PAIR {
            return self.handle_pair_connection(conn, remote_id).await;
        }

        if alpn != ALPN_MAIN {
            conn.close(400u32.into(), b"unsupported alpn");
            return Err(anyhow!("unsupported ALPN from {remote_id}"));
        }

        // STRICT ALLOWLIST CHECK before reading any application stream
        if !self.peers.is_trusted(&remote_id) {
            warn!("rejected untrusted peer {remote_id}");
            conn.close(403u32.into(), b"untrusted peer");
            return Ok(());
        }

        let peer_name = self
            .peers
            .resolve(&remote_id.to_string())
            .map(|p| p.name)
            .unwrap_or_else(|| remote_id.to_string());

        loop {
            let (send, recv) = match conn.accept_bi().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let node = self.clone();
            let rid = remote_id.to_string();
            let pname = peer_name.clone();
            tokio::spawn(async move {
                if let Err(err) = node.handle_stream(send, recv, rid, pname).await {
                    debug!("stream error: {err:#}");
                }
            });
        }
        Ok(())
    }

    async fn handle_pair_connection(&self, conn: Connection, remote_id: EndpointId) -> Result<()> {
        let (mut send, mut recv) = conn.accept_bi().await?;
        let req_bytes = recv.read_to_end(MAX_MESSAGE_BYTES).await?;
        let req: PairRequest = serde_json::from_slice(&req_bytes)?;

        // Verify the claimed joiner node_id matches the TLS-authenticated QUIC remote_id
        if req.joiner.node_id != remote_id.to_string() {
            let resp = PairResponse {
                accepted: false,
                reason: Some("node_id mismatch with TLS identity".into()),
                inviter: None,
                roster: vec![],
            };
            send.write_all(&serde_json::to_vec(&resp)?).await?;
            send.finish()?;
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
            return Ok(());
        }

        let matched = {
            let mut guard = self
                .pairing
                .lock()
                .map_err(|_| anyhow!("pairing lock poisoned"))?;
            let valid = matches!(
                guard.as_ref(),
                Some(win)
                    if now_unix() <= win.expires_at_unix
                        && constant_time_eq(&win.secret, &req.pair_secret)
            );
            if valid {
                Some(guard.take().and_then(|w| w.completed_tx))
            } else {
                None
            }
        };

        let Some(completed_tx) = matched else {
            let resp = PairResponse {
                accepted: false,
                reason: Some("no active pairing window or invalid/expired secret".into()),
                inviter: None,
                roster: vec![],
            };
            send.write_all(&serde_json::to_vec(&resp)?).await?;
            send.finish()?;
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
            return Ok(());
        };

        let record = PeerRecord::trusted_from_meta(req.joiner, req.relay_url, req.direct_addrs);
        self.peers.upsert_trusted(record.clone())?;
        info!(peer = %record.name, node_id = %record.node_id, "paired new device");

        let roster = self.peers.list();
        let resp = PairResponse {
            accepted: true,
            reason: None,
            inviter: Some(self.device_meta()),
            roster: roster.clone(),
        };
        send.write_all(&serde_json::to_vec(&resp)?).await?;
        send.finish()?;

        if let Some(tx) = completed_tx {
            let _ = tx.send(record);
        }

        // Gossip updated roster to existing peers in background
        let node = self.clone();
        tokio::spawn(async move {
            node.broadcast_roster(roster).await;
        });

        // Keep the QUIC connection alive until the joiner finishes reading PairResponse and closes it
        let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;

        Ok(())
    }

    async fn handle_stream(
        &self,
        mut send: iroh::endpoint::SendStream,
        mut recv: iroh::endpoint::RecvStream,
        remote_id: String,
        peer_name: String,
    ) -> Result<()> {
        // Read fixed header prefix: version(1) + kind(1) + chan_len(2)
        let mut prefix = [0u8; 4];
        recv.read_exact(&mut prefix).await?;
        if prefix[0] != PROTO_VERSION {
            return Err(anyhow!("unsupported protocol version {}", prefix[0]));
        }
        let kind = StreamKind::try_from(prefix[1])?;
        let chan_len = u16::from_be_bytes([prefix[2], prefix[3]]) as usize;
        let mut chan_buf = vec![0u8; chan_len];
        recv.read_exact(&mut chan_buf).await?;
        let channel = String::from_utf8(chan_buf)?;
        validate_channel(&channel)?;

        let mut len_buf = [0u8; 4];
        recv.read_exact(&mut len_buf).await?;
        let payload_len = u32::from_be_bytes(len_buf) as usize;
        if payload_len > MAX_MESSAGE_BYTES {
            return Err(anyhow!("payload exceeds MAX_MESSAGE_BYTES"));
        }
        let mut payload = vec![0u8; payload_len];
        if payload_len > 0 {
            recv.read_exact(&mut payload).await?;
        }

        match kind {
            StreamKind::Ping => {
                let sent_at_ms = if payload.len() == 8 {
                    u64::from_be_bytes(payload.try_into().unwrap())
                } else {
                    0
                };
                let pong = PongPayload {
                    responder: self.device_meta(),
                    sent_at_ms,
                    responder_unix: now_unix(),
                };
                send.write_all(&serde_json::to_vec(&pong)?).await?;
                send.finish()?;
            }
            StreamKind::Bench => {
                let started = Instant::now();
                let mut total = 0u64;
                let mut buf = vec![0u8; 64 * 1024];
                while let Some(n) = recv.read(&mut buf).await? {
                    total += n as u64;
                }
                let res = BenchResult {
                    bytes_received: total,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                };
                send.write_all(&serde_json::to_vec(&res)?).await?;
                send.finish()?;
            }
            StreamKind::RosterSync => {
                let records: Vec<PeerRecord> = serde_json::from_slice(&payload)?;
                let merged = self
                    .peers
                    .merge_roster(records, &self.node_id().to_string())?;
                if merged > 0 {
                    info!(merged, from = %peer_name, "merged roster update");
                }
                send.write_all(b"ok").await?;
                send.finish()?;
            }
            StreamKind::Message => {
                let _ = self.incoming_tx.send(IncomingMessage {
                    from_node_id: remote_id,
                    from_name: peer_name,
                    channel,
                    payload,
                });
                send.write_all(b"ok").await?;
                send.finish()?;
            }
            StreamKind::ByteStream => {
                // Reserved for Phase 2 Local IPC stream forwarding
                send.finish()?;
            }
        }
        Ok(())
    }
}

fn build_endpoint_addr(
    node_id_str: &str,
    relay_url: Option<&str>,
    direct_addrs: &[String],
) -> Result<EndpointAddr> {
    let id = EndpointId::from_str(node_id_str)
        .with_context(|| format!("invalid peer node_id: {node_id_str}"))?;
    let mut addr = EndpointAddr::new(id);
    if let Some(r) = relay_url
        && let Ok(url) = RelayUrl::from_str(r)
    {
        addr = addr.with_relay_url(url);
    }
    for s in direct_addrs {
        if let Ok(sock) = SocketAddr::from_str(s) {
            addr = addr.with_ip_addr(sock);
        }
    }
    Ok(addr)
}

fn describe_connection_path(conn: &Connection) -> (String, String) {
    let paths = conn.paths();
    let selected = paths.iter().find(|p| p.is_selected()).or_else(|| paths.iter().next());
    let Some(p) = selected else {
        return ("unknown".into(), "-".into());
    };
    match p.remote_addr() {
        TransportAddr::Relay(url) => ("relay".into(), url.to_string()),
        TransportAddr::Ip(sock) => {
            let label = if is_private_or_loopback(sock.ip()) {
                "lan"
            } else {
                "direct_p2p"
            };
            (label.into(), sock.to_string())
        }
        other => ("custom".into(), format!("{other:?}")),
    }
}

fn is_private_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
