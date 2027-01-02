//! Typed Rust client SDK for talking to a running `koyukid` daemon via Local IPC
//! (HTTP/WS on `127.0.0.1`, Unix Domain Socket on Unix, or Named Pipe on Windows).

use crate::types::{
    BenchReq, ErrorBody, IpcEvent, JoinReq, PairReq, PairResp, PeerView, PruneReq, SelfInfo,
    StreamOpenNotice,
};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::StreamExt;
use http::Method;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use koyuki_core::{BenchReport, KoyukiPaths, NodeConfig, PingReport};
use koyuki_proto::PeerRecord;
use reqwest::Client;
use std::io;
#[cfg(unix)]
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{WebSocketStream, client_async};

/// Unified WebSocket stream over TCP, Unix Domain Socket, or Windows Named Pipe.
pub type IpcWsStream = WebSocketStream<LocalIo>;

/// Underlying local transport stream for HTTP/1.1 and WebSocket IPC.
pub enum LocalIo {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
    #[cfg(windows)]
    NamedPipe(tokio::net::windows::named_pipe::NamedPipeClient),
}

impl AsyncRead for LocalIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(windows)]
            Self::NamedPipe(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for LocalIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(windows)]
            Self::NamedPipe(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_flush(cx),
            #[cfg(windows)]
            Self::NamedPipe(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(windows)]
            Self::NamedPipe(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

#[derive(Debug, Clone)]
enum IpcTransport {
    Tcp { base_url: String, http: Client },
    #[cfg(unix)]
    UnixSocket(PathBuf),
    #[cfg(windows)]
    NamedPipe(String),
}

#[derive(Debug, Clone)]
pub struct IpcClient {
    transport: IpcTransport,
    token: String,
}

impl IpcClient {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        // Install ring crypto provider once so reqwest does not panic under unified rustls-no-provider.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = Client::builder()
            .connect_timeout(Duration::from_millis(800))
            .build()
            .expect("reqwest client");
        Self {
            transport: IpcTransport::Tcp {
                base_url: base_url.into().trim_end_matches('/').to_string(),
                http,
            },
            token: token.into(),
        }
    }

    /// Construct a client using the local Koyuki config (`ipc_addr`) and `ipc.token`.
    pub fn from_paths(paths: &KoyukiPaths) -> Result<Self> {
        let cfg = NodeConfig::load(&paths.config_file())?;
        let token = paths.load_ipc_token()?;
        Ok(Self::new(format!("http://{}", cfg.ipc_addr), token))
    }

    /// Construct a client talking over a Unix Domain Socket (`$XDG_RUNTIME_DIR/koyukid.sock`).
    #[cfg(unix)]
    pub fn from_unix_socket(socket_path: impl Into<PathBuf>, token: impl Into<String>) -> Self {
        Self {
            transport: IpcTransport::UnixSocket(socket_path.into()),
            token: token.into(),
        }
    }

    /// Construct a client talking over a Windows Named Pipe (e.g. `\\.\pipe\koyukid`).
    #[cfg(windows)]
    pub fn from_named_pipe(pipe_name: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            transport: IpcTransport::NamedPipe(pipe_name.into()),
            token: token.into(),
        }
    }

    pub fn base_url(&self) -> &str {
        match &self.transport {
            IpcTransport::Tcp { base_url, .. } => base_url,
            #[cfg(unix)]
            IpcTransport::UnixSocket(_) => "http://localhost",
            #[cfg(windows)]
            IpcTransport::NamedPipe(_) => "http://localhost",
        }
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    async fn connect_local_io(&self) -> Result<LocalIo> {
        match &self.transport {
            IpcTransport::Tcp { base_url, .. } => {
                let host_port = base_url
                    .strip_prefix("http://")
                    .or_else(|| base_url.strip_prefix("https://"))
                    .unwrap_or(base_url);
                let stream = TcpStream::connect(host_port)
                    .await
                    .with_context(|| format!("unable to reach koyukid local IPC at {host_port}"))?;
                Ok(LocalIo::Tcp(stream))
            }
            #[cfg(unix)]
            IpcTransport::UnixSocket(path) => {
                let stream = tokio::net::UnixStream::connect(path)
                    .await
                    .with_context(|| format!("unable to connect Unix socket {}", path.display()))?;
                Ok(LocalIo::Unix(stream))
            }
            #[cfg(windows)]
            IpcTransport::NamedPipe(pipe) => {
                let client = tokio::net::windows::named_pipe::ClientOptions::new()
                    .open(pipe)
                    .with_context(|| format!("unable to open Named Pipe {pipe}"))?;
                Ok(LocalIo::NamedPipe(client))
            }
        }
    }

    async fn send_request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
    ) -> Result<(u16, Vec<u8>)> {
        if let IpcTransport::Tcp { base_url, http } = &self.transport {
            let mut req = http
                .request(method, format!("{base_url}{path}"))
                .bearer_auth(&self.token);
            if let Some(ct) = content_type {
                req = req.header("Content-Type", ct);
            }
            if let Some(bytes) = body {
                req = req.body(bytes);
            }
            let resp = req
                .send()
                .await
                .context("unable to reach koyukid local IPC")?;
            let status = resp.status().as_u16();
            let bytes = resp.bytes().await?.to_vec();
            return Ok((status, bytes));
        }

        let io = self.connect_local_io().await?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = hyper::Request::builder()
            .method(method)
            .uri(path)
            .header("Host", "localhost")
            .header("Authorization", format!("Bearer {}", self.token));
        if let Some(ct) = content_type {
            builder = builder.header("Content-Type", ct);
        }
        let req = builder.body(Full::new(Bytes::from(body.unwrap_or_default())))?;
        let resp = sender.send_request(req).await?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await?.to_bytes().to_vec();
        Ok((status, bytes))
    }

    async fn request_json<T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<T> {
        let ct = body.as_ref().map(|_| "application/json");
        let (status, bytes) = self.send_request(method, path, body, ct).await?;
        if (200..300).contains(&status) {
            Ok(serde_json::from_slice(&bytes)?)
        } else {
            let err = serde_json::from_slice::<ErrorBody>(&bytes)
                .map(|b| b.error)
                .unwrap_or_else(|_| format!("HTTP {status}"));
            Err(anyhow!("IPC error ({status}): {err}"))
        }
    }

    async fn connect_ws(&self, path_and_query: &str) -> Result<IpcWsStream> {
        let io = self.connect_local_io().await?;
        let ws_uri = match &self.transport {
            IpcTransport::Tcp { base_url, .. } => {
                let rest = base_url
                    .strip_prefix("http://")
                    .or_else(|| base_url.strip_prefix("https://"))
                    .unwrap_or(base_url);
                format!("ws://{rest}{path_and_query}")
            }
            _ => format!("ws://localhost{path_and_query}"),
        };
        let (ws, _) = client_async(&ws_uri, io)
            .await
            .with_context(|| format!("failed to connect WS {ws_uri}"))?;
        Ok(ws)
    }

    /// Subscribe to real-time `IpcEvent`s (`presence` & incoming `message`) over `WS /v1/events`.
    pub async fn subscribe_events(&self, channels: &[&str]) -> Result<mpsc::Receiver<IpcEvent>> {
        let chan_param = if channels.is_empty() {
            "*".to_string()
        } else {
            channels.join(",")
        };
        let ws = self
            .connect_ws(&format!(
                "/v1/events?token={}&channels={chan_param}",
                self.token
            ))
            .await?;
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(async move {
            let (_, mut read) = ws.split();
            while let Some(Ok(msg)) = read.next().await {
                if let WsMessage::Text(txt) = msg
                    && let Ok(ev) = serde_json::from_str::<IpcEvent>(&txt)
                    && tx.send(ev).await.is_err()
                {
                    break;
                }
            }
        });
        Ok(rx)
    }

    /// Open a bi-directional binary WebSocket bridged to a P2P QUIC `ByteStream` on `channel`.
    pub async fn open_stream(&self, peer: &str, channel: &str, meta: &[u8]) -> Result<IpcWsStream> {
        let mut path = format!("/v1/peers/{peer}/channels/{channel}/stream?token={}", self.token);
        if !meta.is_empty() {
            let encoded = STANDARD
                .encode(meta)
                .replace('+', "%2B")
                .replace('/', "%2F")
                .replace('=', "%3D");
            path.push_str(&format!("&meta_b64={encoded}"));
        }
        self.connect_ws(&path).await
    }

    /// Accept the next incoming P2P QUIC `ByteStream` on `channel` over binary WebSocket.
    pub async fn accept_stream(&self, channel: &str) -> Result<(StreamOpenNotice, IpcWsStream)> {
        let mut ws = self
            .connect_ws(&format!("/v1/channels/{channel}/accept?token={}", self.token))
            .await?;
        while let Some(frame) = ws.next().await {
            if let WsMessage::Text(txt) = frame? {
                let notice: StreamOpenNotice = serde_json::from_str(&txt)?;
                return Ok((notice, ws));
            }
        }
        Err(anyhow!("IPC stream accept WebSocket closed before StreamOpenNotice"))
    }

    pub async fn self_info(&self) -> Result<SelfInfo> {
        self.request_json(Method::GET, "/v1/self", None).await
    }

    pub async fn peers(&self) -> Result<Vec<PeerView>> {
        self.request_json(Method::GET, "/v1/peers", None).await
    }

    pub async fn pair(&self, ttl_secs: u64) -> Result<PairResp> {
        let body = serde_json::to_vec(&PairReq {
            ttl_secs,
            for_node_id: None,
        })?;
        self.request_json(Method::POST, "/v1/pair", Some(body)).await
    }

    /// A ticket that only the device `node_id` can use.
    pub async fn pair_for(&self, ttl_secs: u64, node_id: &str) -> Result<PairResp> {
        let body = serde_json::to_vec(&PairReq {
            ttl_secs,
            for_node_id: Some(node_id.to_string()),
        })?;
        let resp: PairResp = self.request_json(Method::POST, "/v1/pair", Some(body)).await?;
        if resp.for_node_id.as_deref() != Some(node_id) {
            return Err(anyhow!("koyukid is too old for this; update it and try again"));
        }
        Ok(resp)
    }

    pub async fn join(&self, ticket: &str) -> Result<PeerRecord> {
        let body = serde_json::to_vec(&JoinReq {
            ticket: ticket.to_string(),
            expected_node_id: None,
        })?;
        self.request_json(Method::POST, "/v1/join", Some(body)).await
    }

    /// Join with a ticket that must come from the device `node_id`.
    pub async fn join_from(&self, ticket: &str, node_id: &str) -> Result<PeerRecord> {
        let body = serde_json::to_vec(&JoinReq {
            ticket: ticket.to_string(),
            expected_node_id: Some(node_id.to_string()),
        })?;
        self.request_json(Method::POST, "/v1/join", Some(body)).await
    }

    pub async fn revoke(&self, peer: &str) -> Result<PeerRecord> {
        self.request_json(Method::DELETE, &format!("/v1/peers/{peer}"), None)
            .await
    }

    pub async fn prune_revoked(&self, peer: Option<&str>) -> Result<Vec<PeerRecord>> {
        let body = serde_json::to_vec(&PruneReq {
            peer: peer.map(|s| s.to_string()),
        })?;
        self.request_json(Method::POST, "/v1/peers/prune", Some(body))
            .await
    }

    pub async fn ping(&self, peer: &str) -> Result<PingReport> {
        self.request_json(Method::POST, &format!("/v1/peers/{peer}/ping"), None)
            .await
    }

    pub async fn bench(&self, peer: &str, bytes: u64) -> Result<BenchReport> {
        let body = serde_json::to_vec(&BenchReq { bytes })?;
        self.request_json(Method::POST, &format!("/v1/peers/{peer}/bench"), Some(body))
            .await
    }

    pub async fn send_message(&self, peer: &str, channel: &str, payload: Vec<u8>) -> Result<()> {
        let (status, bytes) = self
            .send_request(
                Method::POST,
                &format!("/v1/peers/{peer}/channels/{channel}/msg"),
                Some(payload),
                None,
            )
            .await?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            let err = serde_json::from_slice::<ErrorBody>(&bytes)
                .map(|b| b.error)
                .unwrap_or_else(|_| format!("HTTP {status}"));
            Err(anyhow!("IPC error ({status}): {err}"))
        }
    }
}
