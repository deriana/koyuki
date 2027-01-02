//! UniFFI bindings for embedding the Koyuki Core P2P engine into Android (Kotlin)
//! and other foreign-language consumers without requiring a VPN or Android `VpnService`.

use koyuki_core::{
    BenchReport, IncomingMessage, KoyukiNode, KoyukiPaths, LocalIdentity, NodeConfig,
    PeerByteStream, PeerPresence, PeerStreamGuard, PingReport, RecvStream, SendStream,
    StreamChannel,
};
use koyuki_proto::{PeerRecord, PeerStatus};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::runtime::{Builder as RuntimeBuilder, Handle, Runtime};
use tokio::sync::{Mutex as AsyncMutex, watch};
use tokio::task::JoinHandle;

uniffi::setup_scaffolding!();

/// Error type bridged cleanly to Kotlin/Swift exceptions.
#[derive(Debug, Error, uniffi::Error)]
pub enum KoyukiFfiError {
    #[error("{msg}")]
    Internal { msg: String },
}

impl From<anyhow::Error> for KoyukiFfiError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal {
            msg: format!("{err:#}"),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPeerRecord {
    pub node_id: String,
    pub name: String,
    pub os: String,
    pub capabilities: Vec<String>,
    pub status: String,
    pub updated_at_unix: u64,
}

impl From<PeerRecord> for FfiPeerRecord {
    fn from(r: PeerRecord) -> Self {
        Self {
            node_id: r.node_id,
            name: r.name,
            os: r.os.as_str().to_string(),
            capabilities: r.capabilities,
            status: match r.status {
                PeerStatus::Trusted => "trusted".into(),
                PeerStatus::Revoked => "revoked".into(),
            },
            updated_at_unix: r.updated_at_unix,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPeerPresence {
    pub node_id: String,
    pub state: String,
    pub path: String,
    pub rtt_ms: Option<f64>,
    pub remote_addr: Option<String>,
    pub last_seen_unix: u64,
}

impl From<PeerPresence> for FfiPeerPresence {
    fn from(p: PeerPresence) -> Self {
        Self {
            node_id: p.node_id,
            state: p.state,
            path: p.path,
            rtt_ms: p.rtt_ms,
            remote_addr: p.remote_addr,
            last_seen_unix: p.last_seen_unix,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPeerView {
    pub record: FfiPeerRecord,
    pub presence: FfiPeerPresence,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPingReport {
    pub peer_name: String,
    pub peer_node_id: String,
    pub rtt_ms: f64,
    pub path: String,
    pub remote_addr: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiBenchReport {
    pub peer_name: String,
    pub bytes_sent: u64,
    pub elapsed_ms: u64,
    pub throughput_mbps: f64,
    pub path: String,
}

impl From<BenchReport> for FfiBenchReport {
    fn from(r: BenchReport) -> Self {
        Self {
            peer_name: r.peer_name,
            bytes_sent: r.bytes_sent,
            elapsed_ms: r.elapsed_ms,
            throughput_mbps: r.throughput_mbps,
            path: r.path,
        }
    }
}

impl From<PingReport> for FfiPingReport {
    fn from(r: PingReport) -> Self {
        Self {
            peer_name: r.peer_name,
            peer_node_id: r.peer_node_id,
            rtt_ms: r.rtt_ms,
            path: r.path,
            remote_addr: r.remote_addr,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiIncomingMessage {
    pub from_node_id: String,
    pub from_name: String,
    pub channel: String,
    pub payload: Vec<u8>,
}

impl From<IncomingMessage> for FfiIncomingMessage {
    fn from(m: IncomingMessage) -> Self {
        Self {
            from_node_id: m.from_node_id,
            from_name: m.from_name,
            channel: m.channel,
            payload: m.payload,
        }
    }
}

/// Callback interface implemented on the Kotlin / Swift side to receive push events with zero polling.
#[uniffi::export(callback_interface)]
pub trait KoyukiEventListener: Send + Sync {
    fn on_message(&self, msg: FfiIncomingMessage);
    fn on_presence(&self, presence: FfiPeerPresence);
}

/// Bi-directional QUIC byte stream exposed to Kotlin/Swift for large transfers (`koyuki.fs`, `koyuki.photo`, etc.).
/// Uses separate send/recv locks so reading and writing can run concurrently on two threads.
#[derive(uniffi::Object)]
pub struct FfiByteStream {
    handle: Handle,
    remote_node_id: String,
    remote_name: String,
    channel: String,
    meta: Vec<u8>,
    send: Arc<AsyncMutex<Option<SendStream>>>,
    recv: Arc<AsyncMutex<Option<RecvStream>>>,
    _conn: PeerStreamGuard,
    cancel_tx: watch::Sender<bool>,
}

impl FfiByteStream {
    fn from_peer_stream(handle: Handle, s: PeerByteStream) -> Arc<Self> {
        let remote_node_id = s.remote_node_id.clone();
        let remote_name = s.remote_name.clone();
        let channel = s.channel.clone();
        let meta = s.meta.clone();
        let (send, recv, conn) = s.into_parts();
        let (cancel_tx, _) = watch::channel(false);
        Arc::new(Self {
            handle,
            remote_node_id,
            remote_name,
            channel,
            meta,
            send: Arc::new(AsyncMutex::new(Some(send))),
            recv: Arc::new(AsyncMutex::new(Some(recv))),
            _conn: conn,
            cancel_tx,
        })
    }
}

#[uniffi::export]
impl FfiByteStream {
    pub fn remote_node_id(&self) -> String {
        self.remote_node_id.clone()
    }

    pub fn remote_name(&self) -> String {
        self.remote_name.clone()
    }

    pub fn channel(&self) -> String {
        self.channel.clone()
    }

    pub fn meta(&self) -> Vec<u8> {
        self.meta.clone()
    }

    /// Read up to `max_bytes` from the peer. Returns an empty `Vec` on clean EOF or `cancel()`.
    pub fn read_chunk(&self, max_bytes: u32) -> Result<Vec<u8>, KoyukiFfiError> {
        let cap = (max_bytes as usize).max(1);
        let mut cancel_rx = self.cancel_tx.subscribe();
        if *cancel_rx.borrow() {
            return Ok(Vec::new());
        }
        self.handle.block_on(async {
            let mut guard = self.recv.lock().await;
            if *cancel_rx.borrow() {
                *guard = None;
                return Ok(Vec::new());
            }
            let Some(recv) = guard.as_mut() else {
                return Ok(Vec::new());
            };
            let mut buf = vec![0u8; cap];
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if let Some(mut r) = guard.take() {
                        let _ = r.stop(0u32.into());
                    }
                    Ok(Vec::new())
                }
                res = recv.read(&mut buf) => {
                    match res.map_err(|e| KoyukiFfiError::Internal {
                        msg: format!("stream read failed: {e}"),
                    })? {
                        Some(n) => {
                            buf.truncate(n);
                            Ok(buf)
                        }
                        None => Ok(Vec::new()),
                    }
                }
            }
        })
    }

    pub fn write_chunk(&self, data: Vec<u8>) -> Result<(), KoyukiFfiError> {
        let mut cancel_rx = self.cancel_tx.subscribe();
        if *cancel_rx.borrow() {
            return Err(KoyukiFfiError::Internal {
                msg: "stream cancelled".into(),
            });
        }
        self.handle.block_on(async {
            let mut guard = self.send.lock().await;
            if *cancel_rx.borrow() {
                *guard = None;
                return Err(KoyukiFfiError::Internal {
                    msg: "stream cancelled".into(),
                });
            }
            let send = guard.as_mut().ok_or_else(|| KoyukiFfiError::Internal {
                msg: "stream closed".into(),
            })?;
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if let Some(mut s) = guard.take() {
                        let _ = s.reset(0u32.into());
                    }
                    Err(KoyukiFfiError::Internal {
                        msg: "stream cancelled".into(),
                    })
                }
                res = send.write_all(&data) => {
                    res.map_err(|e| KoyukiFfiError::Internal {
                        msg: format!("stream write failed: {e}"),
                    })
                }
            }
        })
    }

    pub fn finish(&self) -> Result<(), KoyukiFfiError> {
        self.handle.block_on(async {
            let mut guard = self.send.lock().await;
            let send = guard.as_mut().ok_or_else(|| KoyukiFfiError::Internal {
                msg: "stream closed".into(),
            })?;
            send.finish().map_err(|e| KoyukiFfiError::Internal {
                msg: format!("stream finish failed: {e}"),
            })
        })
    }

    /// Wake any blocked `read_chunk`/`write_chunk` calls and close both halves of the stream.
    pub fn cancel(&self) {
        // Unlike `send`, this is also kept for a read or write that starts only after this.
        self.cancel_tx.send_replace(true);
        let send = self.send.clone();
        let recv = self.recv.clone();
        self.handle.spawn(async move {
            if let Some(mut s) = send.lock().await.take() {
                let _ = s.reset(0u32.into());
            }
            if let Some(mut r) = recv.lock().await.take() {
                let _ = r.stop(0u32.into());
            }
        });
    }
}

/// Embedded P2P Koyuki node designed to live inside an Android Foreground Service.
#[derive(uniffi::Object)]
pub struct KoyukiMobileNode {
    rt: Runtime,
    node: KoyukiNode,
    event_task: Mutex<Option<JoinHandle<()>>>,
    stream_channels: Mutex<HashMap<String, Arc<AsyncMutex<StreamChannel>>>>,
}

impl KoyukiMobileNode {
    fn boot(
        data_dir: String,
        device_name: String,
        capabilities: Vec<String>,
        relay_url: Option<String>,
        local_only: bool,
    ) -> Result<Arc<Self>, KoyukiFfiError> {
        let paths = KoyukiPaths::from_dir(data_dir);
        LocalIdentity::init(&paths, Some(device_name), capabilities, false)?;
        if let Some(url) = relay_url {
            let mut cfg = NodeConfig::load(&paths.config_file())?;
            cfg.relay_url = Some(url);
            cfg.save(&paths.config_file())?;
        }

        let rt = RuntimeBuilder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| KoyukiFfiError::Internal {
                msg: format!("failed to build tokio runtime: {e}"),
            })?;

        let node = rt.block_on(async {
            let node = if local_only {
                KoyukiNode::start_local_only(&paths).await?
            } else {
                KoyukiNode::start(&paths).await?
            };
            if !local_only {
                node.spawn_presence_loop(std::time::Duration::from_secs(30));
            }
            Ok::<_, anyhow::Error>(node)
        })?;

        Ok(Arc::new(Self {
            rt,
            node,
            event_task: Mutex::new(None),
            stream_channels: Mutex::new(HashMap::new()),
        }))
    }
}

#[uniffi::export]
impl KoyukiMobileNode {
    /// Initialize (if needed) and start a P2P Koyuki node storing its state in `data_dir`.
    #[uniffi::constructor]
    pub fn start(
        data_dir: String,
        device_name: String,
        capabilities: Vec<String>,
        relay_url: Option<String>,
    ) -> Result<Arc<Self>, KoyukiFfiError> {
        Self::boot(data_dir, device_name, capabilities, relay_url, false)
    }

    /// Block until the node has discovered its relay / network addresses.
    pub fn wait_online(&self) {
        self.rt.block_on(self.node.wait_online());
    }

    /// Call this from the app's network callback: Android hides network changes from native code.
    pub fn network_changed(&self) {
        self.rt.block_on(self.node.network_changed());
    }

    /// How often peers are probed. Each probe costs battery, so use a long one in the background.
    pub fn set_presence_interval(&self, secs: u64) {
        self.node
            .set_presence_interval(std::time::Duration::from_secs(secs.max(10)));
    }

    pub fn node_id(&self) -> String {
        self.node.node_id().to_string()
    }

    pub fn device_name(&self) -> String {
        self.node.device_meta().name
    }

    /// Open a single-use pairing window and return a `koyuki1:...` ticket string (renderable as QR).
    pub fn create_pair_ticket(&self, ttl_secs: u64) -> Result<String, KoyukiFfiError> {
        let (ticket, _rx) = self.node.create_pair_ticket(ttl_secs)?;
        Ok(ticket)
    }

    /// Like `create_pair_ticket`, but only the device `node_id` can use the ticket.
    pub fn create_pair_ticket_for(
        &self,
        ttl_secs: u64,
        node_id: String,
    ) -> Result<String, KoyukiFfiError> {
        let (ticket, _rx) = self.node.create_pair_ticket_for(ttl_secs, Some(node_id))?;
        Ok(ticket)
    }

    /// Join with a ticket that must come from the device `expected_node_id`.
    pub fn join_with_ticket_from(
        &self,
        ticket: String,
        expected_node_id: String,
    ) -> Result<FfiPeerRecord, KoyukiFfiError> {
        let peer = self.rt.block_on(
            self.node
                .join_with_ticket_from(&ticket, Some(&expected_node_id)),
        )?;
        Ok(peer.into())
    }

    /// Join an inviter device using a scanned `koyuki1:...` QR ticket.
    pub fn join_with_ticket(&self, ticket: String) -> Result<FfiPeerRecord, KoyukiFfiError> {
        let peer = self.rt.block_on(self.node.join_with_ticket(&ticket))?;
        Ok(peer.into())
    }

    /// Return all paired/revoked peers along with their live presence snapshot.
    pub fn list_peers(&self) -> Vec<FfiPeerView> {
        self.node
            .peers()
            .list()
            .into_iter()
            .map(|record| {
                let presence = self.node.peer_presence(&record.node_id).into();
                FfiPeerView {
                    record: record.into(),
                    presence,
                }
            })
            .collect()
    }

    /// Ping a trusted peer by name or NodeId prefix.
    pub fn ping(&self, peer: String) -> Result<FfiPingReport, KoyukiFfiError> {
        let rep = self.rt.block_on(self.node.ping(&peer))?;
        Ok(rep.into())
    }

    /// Benchmark streaming throughput to a trusted peer.
    pub fn bench(&self, peer: String, bytes: u64) -> Result<FfiBenchReport, KoyukiFfiError> {
        let rep = self.rt.block_on(self.node.bench(&peer, bytes))?;
        Ok(rep.into())
    }

    /// Open a bi-directional QUIC `ByteStream` on `channel` to a trusted peer.
    pub fn open_byte_stream(
        &self,
        peer: String,
        channel: String,
        meta: Vec<u8>,
    ) -> Result<Arc<FfiByteStream>, KoyukiFfiError> {
        let s = self
            .rt
            .block_on(self.node.open_byte_stream(&peer, &channel, meta))?;
        Ok(FfiByteStream::from_peer_stream(self.rt.handle().clone(), s))
    }

    /// Accept the next incoming QUIC `ByteStream` on `channel` (blocks until a peer opens one).
    pub fn accept_byte_stream(&self, channel: String) -> Result<Arc<FfiByteStream>, KoyukiFfiError> {
        let rx_arc = {
            let mut map = self
                .stream_channels
                .lock()
                .map_err(|_| KoyukiFfiError::Internal {
                    msg: "stream channel lock poisoned".into(),
                })?;
            if let Some(existing) = map.get(&channel) {
                existing.clone()
            } else {
                let rx = self.node.register_stream_channel(&channel)?;
                let arc = Arc::new(AsyncMutex::new(rx));
                map.insert(channel.clone(), arc.clone());
                arc
            }
        };

        let s = self.rt.block_on(async move {
            let mut rx = rx_arc.lock().await;
            rx.recv().await.ok_or_else(|| KoyukiFfiError::Internal {
                msg: format!("stream channel '{channel}' closed"),
            })
        })?;

        Ok(FfiByteStream::from_peer_stream(self.rt.handle().clone(), s))
    }

    /// Accept one `ByteStream` on a reply channel that is used only once, for at most `timeout_ms`.
    ///
    /// Unlike `accept_byte_stream` this always returns and leaves nothing registered behind.
    pub fn accept_reply_stream(
        &self,
        channel: String,
        timeout_ms: u64,
    ) -> Result<Arc<FfiByteStream>, KoyukiFfiError> {
        let mut rx = self.node.register_stream_channel(&channel)?;
        let wait = std::time::Duration::from_millis(timeout_ms);
        let stream = self
            .rt
            .block_on(async { tokio::time::timeout(wait, rx.recv()).await })
            .map_err(|_| KoyukiFfiError::Internal {
                msg: "no answer from the peer in time".into(),
            })?
            .ok_or_else(|| KoyukiFfiError::Internal {
                msg: format!("stream channel '{channel}' closed"),
            })?;
        Ok(FfiByteStream::from_peer_stream(self.rt.handle().clone(), stream))
    }

    /// Send a framed channel message (e.g. `koyuki.clip`, `koyuki.app`, `koyuki.study`).
    pub fn send_message(
        &self,
        peer: String,
        channel: String,
        payload: Vec<u8>,
    ) -> Result<(), KoyukiFfiError> {
        self.rt
            .block_on(self.node.send_message(&peer, &channel, payload))?;
        Ok(())
    }

    /// Revoke a peer and broadcast the tombstone to other online peers.
    pub fn revoke(&self, peer: String) -> Result<FfiPeerRecord, KoyukiFfiError> {
        let rec = self.rt.block_on(self.node.revoke_and_broadcast(&peer))?;
        Ok(rec.into())
    }

    /// Remove all revoked peers from local `peers.json`.
    pub fn prune_revoked(&self) -> Result<Vec<FfiPeerRecord>, KoyukiFfiError> {
        let removed = self.node.peers().prune_revoked(None)?;
        Ok(removed.into_iter().map(Into::into).collect())
    }

    /// Register a Kotlin/Swift listener for incoming channel messages and peer presence events.
    pub fn set_event_listener(&self, listener: Box<dyn KoyukiEventListener>) {
        let mut msg_rx = self.node.subscribe_messages();
        let mut pres_rx = self.node.subscribe_presence();

        let handle = self.rt.spawn(async move {
            loop {
                tokio::select! {
                    Ok(msg) = msg_rx.recv() => {
                        listener.on_message(msg.into());
                    }
                    Ok(pres) = pres_rx.recv() => {
                        listener.on_presence(pres.into());
                    }
                    else => break,
                }
            }
        });

        if let Ok(mut guard) = self.event_task.lock()
            && let Some(prev) = guard.replace(handle)
        {
            prev.abort();
        }
    }

    /// Gracefully shut down the event task and QUIC endpoint.
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.event_task.lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
        self.rt.block_on(self.node.shutdown());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct TestListener {
        msg_tx: Mutex<mpsc::Sender<FfiIncomingMessage>>,
    }

    impl KoyukiEventListener for TestListener {
        fn on_message(&self, msg: FfiIncomingMessage) {
            if let Ok(tx) = self.msg_tx.lock() {
                let _ = tx.send(msg);
            }
        }

        fn on_presence(&self, _presence: FfiPeerPresence) {}
    }

    fn temp_dir(tag: &str) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!("koyuki-ffi-{tag}-{}-{nanos}", std::process::id()))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn ffi_mobile_node_pair_ping_and_callback_e2e() {
        let dir_a = temp_dir("pc");
        let dir_b = temp_dir("android");

        let node_a = KoyukiMobileNode::boot(
            dir_a.clone(),
            "pc-win".into(),
            vec!["gpu".into()],
            None,
            true,
        )
        .expect("boot a");
        let node_b = KoyukiMobileNode::boot(
            dir_b.clone(),
            "hp-android".into(),
            vec!["mobile".into()],
            None,
            true,
        )
        .expect("boot b");

        let (tx, rx) = mpsc::channel();
        node_b.set_event_listener(Box::new(TestListener {
            msg_tx: Mutex::new(tx),
        }));

        // Pair A -> B
        let ticket = node_a.create_pair_ticket(60).expect("ticket");
        let joined = node_b.join_with_ticket(ticket).expect("join");
        assert_eq!(joined.name, "pc-win");

        // Ping B -> A
        let ping = node_b.ping("pc-win".into()).expect("ping");
        assert_eq!(ping.peer_name, "pc-win");
        assert!(matches!(ping.path.as_str(), "lan" | "direct_p2p"));

        // Send message A -> B and verify FFI callback receives it
        node_a
            .send_message(
                "hp-android".into(),
                "koyuki.clip".into(),
                b"clipboard-from-pc".to_vec(),
            )
            .expect("send");

        let received = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("callback should receive incoming message");
        assert_eq!(received.channel, "koyuki.clip");
        assert_eq!(received.from_name, "pc-win");
        assert_eq!(received.payload, b"clipboard-from-pc");

        assert_eq!(node_b.list_peers().len(), 1);

        // Bench & ByteStream A <-> B
        let bench = node_b.bench("pc-win".into(), 64 * 1024).expect("bench");
        assert_eq!(bench.bytes_sent, 64 * 1024);

        let accept_node = node_a.clone();
        let accept_handle = std::thread::spawn(move || {
            let stream = accept_node
                .accept_byte_stream("koyuki.fs".into())
                .expect("accept stream");
            assert_eq!(stream.meta(), b"img.webp");
            let data = stream.read_chunk(1024).expect("read");
            assert_eq!(data, b"ffi-stream-bytes");
            stream.write_chunk(b"ack".to_vec()).expect("write");
            stream.finish().expect("finish");
        });
        std::thread::sleep(Duration::from_millis(80));
        let out_stream = node_b
            .open_byte_stream("pc-win".into(), "koyuki.fs".into(), b"img.webp".to_vec())
            .expect("open stream");
        out_stream
            .write_chunk(b"ffi-stream-bytes".to_vec())
            .expect("write");
        out_stream.finish().expect("finish");
        let ack = out_stream.read_chunk(1024).expect("read ack");
        assert_eq!(ack, b"ack");
        accept_handle.join().expect("accept thread");

        node_a.shutdown();
        node_b.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    #[test]
    fn ffi_byte_stream_full_duplex_and_cancel() {
        let dir_a = temp_dir("duplex-a");
        let dir_b = temp_dir("duplex-b");

        let node_a = KoyukiMobileNode::boot(
            dir_a.clone(),
            "pc-duplex".into(),
            vec![],
            None,
            true,
        )
        .expect("boot a");
        let node_b = KoyukiMobileNode::boot(
            dir_b.clone(),
            "hp-duplex".into(),
            vec![],
            None,
            true,
        )
        .expect("boot b");

        let ticket = node_a
            .create_pair_ticket_for(60, node_b.node_id())
            .expect("ticket");
        node_b
            .join_with_ticket_from(ticket, node_a.node_id())
            .expect("join");

        let (received_tx, received_rx) = mpsc::channel();
        let accept_node = node_a.clone();
        let accept_handle = std::thread::spawn(move || {
            let stream = accept_node
                .accept_byte_stream("koyuki.term.duplex".into())
                .expect("accept");
            let data = stream.read_chunk(1024).expect("peer read");
            let _ = received_tx.send(data);
            // Keep stream open without writing so the client reader stays blocked until cancel().
            let _ = stream.read_chunk(1024);
        });
        std::thread::sleep(Duration::from_millis(80));

        let client_stream = node_b
            .open_byte_stream("pc-duplex".into(), "koyuki.term.duplex".into(), Vec::new())
            .expect("open");

        let reader_stream = client_stream.clone();
        let (reader_done_tx, reader_done_rx) = mpsc::channel();
        let reader_thread = std::thread::spawn(move || {
            let res = reader_stream.read_chunk(1024);
            let _ = reader_done_tx.send(res);
        });

        // Give reader_thread time to enter and block inside read_chunk().
        std::thread::sleep(Duration::from_millis(120));

        // Writing on the same stream while read_chunk() is blocked must succeed immediately.
        client_stream
            .write_chunk(b"full-duplex-ok".to_vec())
            .expect("write while reading");
        let got = received_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("peer should receive write while client reads");
        assert_eq!(got, b"full-duplex-ok");

        // cancel() must also hold when nothing is being read or written at that moment.
        let idle = node_b
            .open_byte_stream("pc-duplex".into(), "koyuki.term.idle".into(), Vec::new())
            .expect("open idle");
        idle.cancel();
        assert!(*idle.cancel_tx.borrow(), "cancel must be remembered");
        assert!(idle.read_chunk(16).expect("read after cancel").is_empty());

        // A reply that never comes must give the thread back instead of blocking it forever.
        let started = std::time::Instant::now();
        assert!(node_b.accept_reply_stream("koyuki.sys.none".into(), 200).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
        // The same channel can then still be used.
        let waiter = node_b.clone();
        let reply_handle = std::thread::spawn(move || {
            let reply = waiter
                .accept_reply_stream("koyuki.sys.none".into(), 5_000)
                .expect("reply stream");
            reply.read_chunk(64).expect("read reply")
        });
        std::thread::sleep(Duration::from_millis(80));
        let reply = node_a
            .open_byte_stream("hp-duplex".into(), "koyuki.sys.none".into(), Vec::new())
            .expect("open reply");
        reply.write_chunk(b"late but fine".to_vec()).expect("write reply");
        reply.finish().expect("finish reply");
        assert_eq!(reply_handle.join().expect("reply thread"), b"late but fine");

        // A changed network must not break the node or its open streams.
        node_b.network_changed();

        // cancel() must wake up the blocked reader_thread cleanly.
        client_stream.cancel();
        let read_res = reader_done_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("cancel must wake blocked read_chunk")
            .expect("cancelled read returns clean empty vec");
        assert!(read_res.is_empty());

        assert!(
            client_stream.write_chunk(b"after-cancel".to_vec()).is_err(),
            "writes after cancel must fail"
        );

        reader_thread.join().expect("reader join");
        accept_handle.join().expect("accept join");

        node_a.shutdown();
        node_b.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }
}
