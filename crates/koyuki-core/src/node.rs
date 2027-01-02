//! Core P2P QUIC mesh node powered by `iroh` (non-VPN, NetBird-safe).

use crate::storage::{KoyukiPaths, LocalIdentity, NodeConfig, PeerStore};
use crate::streams::{StreamChannel, StreamRegistry};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream, presets};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr,
};
use koyuki_proto::{
    ALPN_MAIN, ALPN_PAIR, BenchResult, DeviceMeta, DeviceOs, Frame, MAX_MESSAGE_BYTES, PROTO_VERSION,
    PairRequest, PairResponse, PairingTicket, PeerRecord, PeerStatus, PongPayload, StreamKind,
    now_unix, validate_channel,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, broadcast, oneshot, watch};
use tracing::{debug, info, warn};

/// Message received on a multiplexed `koyuki.*` channel from a trusted peer.
#[derive(Debug, Clone)]
pub struct IncomingMessage {
    pub from_node_id: String,
    pub from_name: String,
    pub channel: String,
    pub payload: Vec<u8>,
}

/// Live reachability snapshot for a paired peer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerPresence {
    pub node_id: String,
    pub state: String, // "online" | "offline"
    pub path: String,  // "lan" | "direct_p2p" | "relay" | "unknown"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_addr: Option<String>,
    pub last_seen_unix: u64,
}

impl PeerPresence {
    pub fn offline(node_id: String) -> Self {
        Self {
            node_id,
            state: "offline".into(),
            path: "unknown".into(),
            rtt_ms: None,
            remote_addr: None,
            last_seen_unix: 0,
        }
    }
}

/// Keeps the parent QUIC connection alive after splitting a [`PeerByteStream`].
pub struct PeerStreamGuard {
    _conn: Connection,
}

/// Bi-directional QUIC byte stream opened on a `koyuki.*` channel.
pub struct PeerByteStream {
    pub remote_node_id: String,
    pub remote_name: String,
    pub channel: String,
    pub meta: Vec<u8>,
    pub send: SendStream,
    pub recv: RecvStream,
    /// Keeps the parent QUIC connection alive for the lifetime of this stream.
    _conn: Connection,
}

impl PeerByteStream {
    /// Split into independent send and receive halves while keeping the parent connection alive.
    pub fn into_parts(self) -> (SendStream, RecvStream, PeerStreamGuard) {
        (self.send, self.recv, PeerStreamGuard { _conn: self._conn })
    }
}

/// Diagnostic result of a P2P ping.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingReport {
    pub peer_name: String,
    pub peer_node_id: String,
    pub rtt_ms: f64,
    pub path: String,
    pub remote_addr: String,
}

/// Throughput result of a streaming benchmark.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// The only device that may use the ticket, when it was made for a known one.
    for_node_id: Option<String>,
    completed_tx: Option<oneshot::Sender<PeerRecord>>,
}

enum PairingState {
    Idle,
    Active(PairingWindow),
    Consumed {
        secret: String,
        used_by_name: String,
    },
}

/// Running Koyuki P2P node.
#[derive(Clone)]
pub struct KoyukiNode {
    endpoint: Endpoint,
    identity: LocalIdentity,
    peers: PeerStore,
    pairing: Arc<Mutex<PairingState>>,
    presence: Arc<RwLock<BTreeMap<String, PeerPresence>>>,
    presence_tx: broadcast::Sender<PeerPresence>,
    incoming_tx: broadcast::Sender<IncomingMessage>,
    streams: StreamRegistry,
    presence_every: Arc<watch::Sender<Duration>>,
    presence_now: Arc<Notify>,
    /// Probes in a row that a peer did not answer.
    misses: Arc<Mutex<HashMap<String, u32>>>,
}

/// Every how many rounds a peer is probed. A probe wakes a phone, and one to a device that is
/// switched off is wasted; that device says hello by itself when it is back.
fn probe_stride(is_phone: bool, misses: u32) -> u64 {
    let backoff = 1 << misses.saturating_sub(2).min(4);
    if is_phone { backoff.max(4) } else { backoff }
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

        let endpoint = builder
            .bind()
            .await
            .context("failed to bind iroh QUIC endpoint")?;
        let (incoming_tx, _) = broadcast::channel(256);
        let (presence_tx, _) = broadcast::channel(128);

        let node = Self {
            endpoint,
            identity,
            peers,
            pairing: Arc::new(Mutex::new(PairingState::Idle)),
            presence: Arc::new(RwLock::new(BTreeMap::new())),
            presence_tx,
            incoming_tx,
            streams: StreamRegistry::new(),
            presence_every: Arc::new(watch::channel(Duration::from_secs(30)).0),
            presence_now: Arc::new(Notify::new()),
            misses: Arc::new(Mutex::new(HashMap::new())),
        };

        node.spawn_accept_loop();
        Ok(node)
    }

    /// Start a lightweight background loop probing trusted peers to keep presence fresh.
    ///
    /// Phones and peers that don't answer are probed less often, and a peer that was heard from
    /// in the meantime is not probed at all.
    pub fn spawn_presence_loop(&self, interval: Duration) {
        self.presence_every.send_replace(interval);
        let mut every = self.presence_every.subscribe();
        let node = self.clone();
        tokio::spawn(async move {
            let mut round = 0u64;
            let mut everyone = true;
            while !node.endpoint.is_closed() {
                let interval = *every.borrow_and_update();
                for peer in node.peers.trusted_peers() {
                    if everyone || node.probe_due(&peer, round, interval) {
                        let n = node.clone();
                        tokio::spawn(async move { n.probe(&peer.node_id).await });
                    }
                }
                round += 1;
                everyone = tokio::select! {
                    _ = tokio::time::sleep(interval) => false,
                    _ = every.changed() => true,
                    _ = node.presence_now.notified() => true,
                };
            }
        });
    }

    /// Change how often the presence loop runs, such as rarely while a phone's app is not on
    /// screen. It probes every peer once right away.
    pub fn set_presence_interval(&self, interval: Duration) {
        self.presence_every.send_replace(interval);
    }

    fn probe_due(&self, peer: &PeerRecord, round: u64, interval: Duration) -> bool {
        let seen = self.peer_presence(&peer.node_id);
        let heard_recently = seen.state == "online"
            && now_unix().saturating_sub(seen.last_seen_unix) < interval.as_secs() / 2;
        let misses = self
            .misses
            .lock()
            .ok()
            .and_then(|m| m.get(&peer.node_id).copied())
            .unwrap_or(0);
        !heard_recently && round.is_multiple_of(probe_stride(peer.os == DeviceOs::Android, misses))
    }

    async fn probe(&self, node_id: &str) {
        if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_secs(8), self.ping(node_id)).await {
            return;
        }
        if let Ok(mut misses) = self.misses.lock() {
            *misses.entry(node_id.to_string()).or_default() += 1;
        }
        self.mark_offline(node_id);
    }

    /// Wait until the endpoint has discovered its home relay / network addresses.
    pub async fn wait_online(&self) {
        self.endpoint.online().await;
    }

    /// Tell the endpoint that the network may have changed (Wi-Fi, mobile data, a VPN).
    ///
    /// Android does not let native code see this, so without it the node keeps using the sockets
    /// and the relay connection of the network that is gone.
    pub async fn network_changed(&self) {
        self.endpoint.network_change().await;
        self.presence_now.notify_one();
    }

    pub fn node_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub fn config(&self) -> &NodeConfig {
        &self.identity.config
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

    pub fn subscribe_presence(&self) -> broadcast::Receiver<PeerPresence> {
        self.presence_tx.subscribe()
    }

    /// Snapshot live presence of a peer (defaults to `offline` if never seen).
    pub fn peer_presence(&self, node_id: &str) -> PeerPresence {
        self.presence
            .read()
            .ok()
            .and_then(|g| g.get(node_id).cloned())
            .unwrap_or_else(|| PeerPresence::offline(node_id.to_string()))
    }

    /// Register an incoming handler for bi-directional `StreamKind::ByteStream` channels.
    ///
    /// The newest registration of a channel receives its streams, including those the previous
    /// one left waiting. Drop the returned [`StreamChannel`] to unregister it.
    pub fn register_stream_channel(&self, channel: &str) -> Result<StreamChannel> {
        validate_channel(channel)?;
        Ok(self.streams.register(channel))
    }

    /// Open a bi-directional byte stream on `channel` with optional framing `meta` bytes.
    pub async fn open_byte_stream(
        &self,
        peer_query: &str,
        channel: &str,
        meta: Vec<u8>,
    ) -> Result<PeerByteStream> {
        validate_channel(channel)?;
        let (peer, conn) = self.connect_trusted(peer_query).await?;
        let (mut send, recv) = conn.open_bi().await?;
        let header = Frame {
            kind: StreamKind::ByteStream,
            channel: channel.to_string(),
            payload: meta.clone(),
        };
        send.write_all(&header.encode()?).await?;
        Ok(PeerByteStream {
            remote_node_id: peer.node_id,
            remote_name: peer.name,
            channel: channel.to_string(),
            meta,
            send,
            recv,
            _conn: conn,
        })
    }

    /// Open a single-use short-lived pairing window and return the encoded `koyuki1:...` ticket.
    pub fn create_pair_ticket(
        &self,
        ttl_secs: u64,
    ) -> Result<(String, oneshot::Receiver<PeerRecord>)> {
        self.create_pair_ticket_for(ttl_secs, None)
    }

    /// Like [`Self::create_pair_ticket`], but only the device `for_node_id` can use the ticket,
    /// so that it is worthless to anyone else who sees it on the way.
    pub fn create_pair_ticket_for(
        &self,
        ttl_secs: u64,
        for_node_id: Option<String>,
    ) -> Result<(String, oneshot::Receiver<PeerRecord>)> {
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
            let mut guard = self
                .pairing
                .lock()
                .map_err(|_| anyhow!("pairing lock poisoned"))?;
            *guard = PairingState::Active(PairingWindow {
                secret: pair_secret,
                expires_at_unix,
                for_node_id,
                completed_tx: Some(tx),
            });
        }

        Ok((encoded, rx))
    }

    /// Join an inviter device using an encoded `koyuki1:...` pairing ticket.
    pub async fn join_with_ticket(&self, raw_ticket: &str) -> Result<PeerRecord> {
        self.join_with_ticket_from(raw_ticket, None).await
    }

    /// Like [`Self::join_with_ticket`], but refuses a ticket of any device but `expected_node_id`.
    pub async fn join_with_ticket_from(
        &self,
        raw_ticket: &str,
        expected_node_id: Option<&str>,
    ) -> Result<PeerRecord> {
        let ticket = PairingTicket::decode(raw_ticket)?;
        if expected_node_id.is_some_and(|id| id != ticket.inviter.node_id) {
            return Err(anyhow!("the pairing ticket belongs to another device"));
        }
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
            roster: self.peers.list(),
        };
        let req_bytes = serde_json::to_vec(&req)?;
        send.write_all(&req_bytes).await?;
        send.finish()?;

        let resp_bytes = recv.read_to_end(MAX_MESSAGE_BYTES).await?;
        let resp: PairResponse = serde_json::from_slice(&resp_bytes)?;
        let (path, remote_addr) = describe_connection_path(&conn);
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
        let merged = self
            .peers
            .merge_roster(resp.roster, &self.node_id().to_string())?;
        let _ = self.record_online(&inviter_record.node_id, path, None, Some(remote_addr));

        // Propagate the merged mesh roster to any other trusted peers this device
        // already knew (and newly learned ones) so all devices converge immediately.
        let full_roster = self.peers.list();
        if full_roster.len() > 1 {
            let node = self.clone();
            let inviter_id = inviter_record.node_id.clone();
            tokio::spawn(async move {
                node.broadcast_roster_except(full_roster, Some(&inviter_id))
                    .await;
            });
        }
        if merged > 0 {
            let node = self.clone();
            let inviter_id = inviter_record.node_id.clone();
            tokio::spawn(async move {
                for peer in node.peers.trusted_peers() {
                    if peer.node_id != inviter_id {
                        let _ =
                            tokio::time::timeout(Duration::from_secs(5), node.ping(&peer.node_id))
                                .await;
                    }
                }
            });
        }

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
        let rtt_ms = elapsed.as_secs_f64() * 1000.0;
        let became_online = self.record_online(
            &peer.node_id,
            path.clone(),
            Some(rtt_ms),
            Some(remote_addr.clone()),
        );
        conn.close(0u32.into(), b"ping done");
        if became_online {
            self.spawn_roster_sync_to(peer.node_id.clone());
        }

        Ok(PingReport {
            peer_name: peer.name,
            peer_node_id: peer.node_id,
            rtt_ms,
            path,
            remote_addr,
        })
    }

    /// Stream `total_bytes` to a trusted peer to benchmark P2P throughput without buffering in RAM.
    pub async fn bench(&self, peer_query: &str, total_bytes: u64) -> Result<BenchReport> {
        let (peer, conn) = self.connect_trusted(peer_query).await?;
        let started = Instant::now();

        let (mut send, mut recv) = conn.open_bi().await?;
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
        let (path, remote_addr) = describe_connection_path(&conn);
        self.record_online(&peer.node_id, path.clone(), None, Some(remote_addr));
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
    pub async fn send_message(
        &self,
        peer_query: &str,
        channel: &str,
        payload: Vec<u8>,
    ) -> Result<()> {
        validate_channel(channel)?;
        let (peer, conn) = self.connect_trusted(peer_query).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        let frame = Frame {
            kind: StreamKind::Message,
            channel: channel.to_string(),
            payload,
        };
        send.write_all(&frame.encode()?).await?;
        send.finish()?;
        let _ = recv.read_to_end(64).await;
        let (path, remote_addr) = describe_connection_path(&conn);
        self.record_online(&peer.node_id, path, None, Some(remote_addr));
        conn.close(0u32.into(), b"msg done");
        Ok(())
    }

    /// Revoke a peer locally and best-effort push the tombstone to other trusted peers.
    pub async fn revoke_and_broadcast(&self, peer_query: &str) -> Result<PeerRecord> {
        let revoked = self.peers.revoke(peer_query)?;
        self.mark_offline(&revoked.node_id);
        let roster = self.peers.list();
        self.broadcast_roster(roster).await;
        Ok(revoked)
    }

    fn record_online(
        &self,
        node_id: &str,
        path: String,
        rtt_ms: Option<f64>,
        remote_addr: Option<String>,
    ) -> bool {
        if let Ok(mut misses) = self.misses.lock() {
            misses.remove(node_id);
        }
        // Only a ping measures it, so keep the last one for as long as the route is the same.
        let rtt_ms = rtt_ms.or_else(|| {
            let last = self.peer_presence(node_id);
            last.rtt_ms.filter(|_| last.state == "online" && last.path == path)
        });
        let snapshot = PeerPresence {
            node_id: node_id.to_string(),
            state: "online".into(),
            path,
            rtt_ms,
            remote_addr,
            last_seen_unix: now_unix(),
        };
        let became_online = if let Ok(mut guard) = self.presence.write() {
            let was_online = guard
                .get(node_id)
                .map(|p| p.state == "online")
                .unwrap_or(false);
            guard.insert(node_id.to_string(), snapshot.clone());
            !was_online
        } else {
            false
        };
        let _ = self.presence_tx.send(snapshot);
        became_online
    }

    fn mark_offline(&self, node_id: &str) {
        let changed = if let Ok(mut guard) = self.presence.write() {
            let prev = guard.get(node_id).cloned();
            let was_online = prev
                .as_ref()
                .map(|p| p.state == "online")
                .unwrap_or(false);
            let mut next = prev.unwrap_or_else(|| PeerPresence::offline(node_id.to_string()));
            next.state = "offline".into();
            guard.insert(node_id.to_string(), next.clone());
            if was_online { Some(next) } else { None }
        } else {
            None
        };
        if let Some(ev) = changed {
            let _ = self.presence_tx.send(ev);
        }
    }

    async fn send_roster_to_peer(&self, peer: PeerRecord, payload: Vec<u8>) {
        let addr = match build_endpoint_addr(
            &peer.node_id,
            peer.relay_url.as_deref(),
            &peer.direct_addrs,
        ) {
            Ok(a) => a,
            Err(_) => return,
        };
        if let Ok(Ok(conn)) = tokio::time::timeout(
            Duration::from_secs(3),
            self.endpoint.connect(addr, ALPN_MAIN),
        )
        .await
            && let Ok((mut send, mut recv)) = conn.open_bi().await
        {
            let frame = Frame {
                kind: StreamKind::RosterSync,
                channel: "koyuki.core.roster".into(),
                payload,
            };
            if let Ok(encoded) = frame.encode() {
                let _ = send.write_all(&encoded).await;
                let _ = send.finish();
                let _ = tokio::time::timeout(Duration::from_secs(2), recv.read_to_end(64)).await;
            }
            conn.close(0u32.into(), b"roster done");
        }
    }

    fn spawn_roster_sync_to(&self, peer_node_id: String) {
        let Some(peer) = self.peers.resolve(&peer_node_id) else {
            return;
        };
        if peer.status != PeerStatus::Trusted {
            return;
        }
        let Ok(payload) = serde_json::to_vec(&self.peers.list()) else {
            return;
        };
        let node = self.clone();
        tokio::spawn(async move {
            node.send_roster_to_peer(peer, payload).await;
        });
    }

    async fn broadcast_roster(&self, roster: Vec<PeerRecord>) {
        self.broadcast_roster_except(roster, None).await;
    }

    async fn broadcast_roster_except(&self, roster: Vec<PeerRecord>, exclude_node_id: Option<&str>) {
        let payload = match serde_json::to_vec(&roster) {
            Ok(p) => p,
            Err(_) => return,
        };
        let mut handles = Vec::new();
        for peer in self.peers.trusted_peers() {
            if exclude_node_id == Some(peer.node_id.as_str()) {
                continue;
            }
            let node = self.clone();
            let data = payload.clone();
            handles.push(tokio::spawn(async move {
                node.send_roster_to_peer(peer, data).await;
            }));
        }
        for h in handles {
            let _ = h.await;
        }
    }

    /// Gracefully close the underlying QUIC endpoint.
    pub async fn shutdown(&self) {
        self.streams.close();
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

        let rid_str = remote_id.to_string();
        let (path, remote_addr) = describe_connection_path(&conn);
        let became_online = self.record_online(&rid_str, path, None, Some(remote_addr));
        if became_online {
            self.spawn_roster_sync_to(rid_str.clone());
        }

        let peer_name = self
            .peers
            .resolve(&rid_str)
            .map(|p| p.name)
            .unwrap_or_else(|| rid_str.clone());

        loop {
            let (send, recv) = match conn.accept_bi().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let node = self.clone();
            let rid = rid_str.clone();
            let pname = peer_name.clone();
            let conn_clone = conn.clone();
            tokio::spawn(async move {
                if let Err(err) = node
                    .handle_stream(conn_clone, send, recv, rid, pname)
                    .await
                {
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

        let pair_attempt = {
            let mut guard = self
                .pairing
                .lock()
                .map_err(|_| anyhow!("pairing lock poisoned"))?;
            match &*guard {
                PairingState::Active(win)
                    if constant_time_eq(&win.secret, &req.pair_secret)
                        && win
                            .for_node_id
                            .as_ref()
                            .is_some_and(|id| *id != req.joiner.node_id) =>
                {
                    Err("this pairing ticket was made for another device".to_string())
                }
                PairingState::Active(win) if constant_time_eq(&win.secret, &req.pair_secret) => {
                    if now_unix() <= win.expires_at_unix {
                        let prev = std::mem::replace(
                            &mut *guard,
                            PairingState::Consumed {
                                secret: req.pair_secret.clone(),
                                used_by_name: req.joiner.name.clone(),
                            },
                        );
                        match prev {
                            PairingState::Active(w) => Ok(w.completed_tx),
                            _ => unreachable!(),
                        }
                    } else {
                        *guard = PairingState::Idle;
                        Err(
                            "pairing ticket has expired; run `koyuki pair` to generate a new ticket"
                                .to_string(),
                        )
                    }
                }
                PairingState::Consumed {
                    secret,
                    used_by_name,
                } if constant_time_eq(secret, &req.pair_secret) => Err(format!(
                    "pairing ticket already used by '{used_by_name}' (1 ticket = 1 device; run `koyuki pair` to generate a new ticket)"
                )),
                _ => Err(
                    "no active pairing window or invalid ticket; run `koyuki pair` to generate a new ticket"
                        .to_string(),
                ),
            }
        };

        let completed_tx = match pair_attempt {
            Ok(tx) => tx,
            Err(reason) => {
                let resp = PairResponse {
                    accepted: false,
                    reason: Some(reason),
                    inviter: None,
                    roster: vec![],
                };
                send.write_all(&serde_json::to_vec(&resp)?).await?;
                send.finish()?;
                let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
                return Ok(());
            }
        };

        let record = PeerRecord::trusted_from_meta(req.joiner, req.relay_url, req.direct_addrs);
        self.peers.upsert_trusted(record.clone())?;
        if !req.roster.is_empty() {
            self.peers
                .merge_roster(req.roster, &self.node_id().to_string())?;
        }
        let (path, remote_addr) = describe_connection_path(&conn);
        let _ = self.record_online(&record.node_id, path, None, Some(remote_addr));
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

        // Gossip updated roster to all other existing trusted peers
        let node = self.clone();
        let joiner_id = record.node_id.clone();
        let broadcast_task = tokio::spawn(async move {
            node.broadcast_roster_except(roster, Some(&joiner_id)).await;
        });

        // Wait for the joiner to finish reading PairResponse and close the
        // connection (and give roster gossip a brief window to deliver to online
        // peers) before notifying `completed_tx`, otherwise standalone `koyuki pair`
        // immediately calls `node.shutdown()` and drops packets in flight.
        let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
        let _ = tokio::time::timeout(Duration::from_secs(3), broadcast_task).await;

        if let Some(tx) = completed_tx {
            let _ = tx.send(record);
        }
        Ok(())
    }

    async fn handle_stream(
        &self,
        conn: Connection,
        mut send: SendStream,
        mut recv: RecvStream,
        remote_id: String,
        peer_name: String,
    ) -> Result<()> {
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
                let self_id = self.node_id().to_string();
                let prev_ids: std::collections::HashSet<String> = self
                    .peers
                    .list()
                    .into_iter()
                    .map(|p| p.node_id)
                    .collect();
                let merged = self.peers.merge_roster(records.clone(), &self_id)?;
                let peer_behind = self.peers.has_newer_records_for(&records, &remote_id);
                send.write_all(b"ok").await?;
                send.finish()?;

                if peer_behind {
                    self.spawn_roster_sync_to(remote_id.clone());
                }
                if merged > 0 {
                    info!(merged, from = %peer_name, "merged roster update");
                    let updated_roster = self.peers.list();
                    let newly_added: Vec<String> = updated_roster
                        .iter()
                        .filter(|p| {
                            p.status == PeerStatus::Trusted && !prev_ids.contains(&p.node_id)
                        })
                        .map(|p| p.node_id.clone())
                        .collect();
                    let node = self.clone();
                    let sender_id = remote_id.clone();
                    tokio::spawn(async move {
                        node.broadcast_roster_except(updated_roster, Some(&sender_id))
                            .await;
                        for new_id in newly_added {
                            let _ = tokio::time::timeout(
                                Duration::from_secs(5),
                                node.ping(&new_id),
                            )
                            .await;
                        }
                    });
                }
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
                let stream = PeerByteStream {
                    remote_node_id: remote_id,
                    remote_name: peer_name,
                    channel,
                    meta: payload,
                    send,
                    recv,
                    _conn: conn,
                };
                if let Some(mut refused) = self.streams.deliver(stream) {
                    debug!(channel = %refused.channel, "no consumer for incoming ByteStream");
                    refused.send.finish()?;
                }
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
    let selected = paths
        .iter()
        .find(|p| p.is_selected())
        .or_else(|| paths.iter().next());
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
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            let is_cgnat = oct[0] == 100 && (oct[1] & 0b1100_0000) == 64;
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || is_cgnat
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_or_loopback(IpAddr::V4(v4));
            }
            v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local()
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

#[cfg(test)]
mod tests {
    use super::probe_stride;

    #[test]
    fn silent_peers_and_phones_are_probed_less_often() {
        assert_eq!(probe_stride(false, 0), 1);
        assert_eq!(probe_stride(false, 2), 1);
        assert_eq!(probe_stride(false, 4), 4);
        assert_eq!(probe_stride(false, 1000), 16);
        assert_eq!(probe_stride(true, 0), 4);
        assert_eq!(probe_stride(true, 1000), 16);
    }
}
