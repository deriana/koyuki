//! Typed Rust client SDK for talking to a running `koyukid` daemon via Local IPC.

use crate::types::{
    BenchReq, ErrorBody, IpcEvent, JoinReq, PairReq, PairResp, PeerView, SelfInfo, StreamOpenNotice,
};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::StreamExt;
use koyuki_core::{BenchReport, KoyukiPaths, NodeConfig, PingReport};
use koyuki_proto::PeerRecord;
use reqwest::Client;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tokio_tungstenite::tungstenite::Message as WsMessage;

pub type IpcWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone)]
pub struct IpcClient {
    base_url: String,
    token: String,
    http: Client,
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
            base_url: base_url.into().trim_end_matches('/').to_string(),
            token: token.into(),
            http,
        }
    }

    /// Construct a client using the local Koyuki config (`ipc_addr`) and `ipc.token`.
    pub fn from_paths(paths: &KoyukiPaths) -> Result<Self> {
        let cfg = NodeConfig::load(&paths.config_file())?;
        let token = paths.load_ipc_token()?;
        Ok(Self::new(format!("http://{}", cfg.ipc_addr), token))
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn ws_url(&self, path_and_query: &str) -> String {
        let base = if let Some(rest) = self.base_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            format!("ws://{}", self.base_url)
        };
        format!("{base}{path_and_query}")
    }

    /// Subscribe to real-time `IpcEvent`s (`presence` & incoming `message`) over `WS /v1/events`.
    pub async fn subscribe_events(&self, channels: &[&str]) -> Result<mpsc::Receiver<IpcEvent>> {
        let chan_param = if channels.is_empty() {
            "*".to_string()
        } else {
            channels.join(",")
        };
        let url = self.ws_url(&format!(
            "/v1/events?token={}&channels={chan_param}",
            self.token
        ));
        let (ws, _) = connect_async(&url)
            .await
            .with_context(|| format!("failed to connect WS {url}"))?;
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
        let (ws, _) = connect_async(self.ws_url(&path)).await?;
        Ok(ws)
    }

    /// Accept the next incoming P2P QUIC `ByteStream` on `channel` over binary WebSocket.
    pub async fn accept_stream(&self, channel: &str) -> Result<(StreamOpenNotice, IpcWsStream)> {
        let url = self.ws_url(&format!("/v1/channels/{channel}/accept?token={}", self.token));
        let (mut ws, _) = connect_async(&url).await?;
        while let Some(frame) = ws.next().await {
            if let WsMessage::Text(txt) = frame? {
                let notice: StreamOpenNotice = serde_json::from_str(&txt)?;
                return Ok((notice, ws));
            }
        }
        Err(anyhow!("IPC stream accept WebSocket closed before StreamOpenNotice"))
    }

    pub async fn self_info(&self) -> Result<SelfInfo> {
        let resp = self
            .http
            .get(format!("{}/v1/self", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await
            .context("unable to reach koyukid local IPC")?;
        parse_json(resp).await
    }

    pub async fn peers(&self) -> Result<Vec<PeerView>> {
        let resp = self
            .http
            .get(format!("{}/v1/peers", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn pair(&self, ttl_secs: u64) -> Result<PairResp> {
        let resp = self
            .http
            .post(format!("{}/v1/pair", self.base_url))
            .bearer_auth(&self.token)
            .json(&PairReq { ttl_secs })
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn join(&self, ticket: &str) -> Result<PeerRecord> {
        let resp = self
            .http
            .post(format!("{}/v1/join", self.base_url))
            .bearer_auth(&self.token)
            .json(&JoinReq {
                ticket: ticket.to_string(),
            })
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn revoke(&self, peer: &str) -> Result<PeerRecord> {
        let resp = self
            .http
            .delete(format!("{}/v1/peers/{peer}", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn ping(&self, peer: &str) -> Result<PingReport> {
        let resp = self
            .http
            .post(format!("{}/v1/peers/{peer}/ping", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn bench(&self, peer: &str, bytes: u64) -> Result<BenchReport> {
        let resp = self
            .http
            .post(format!("{}/v1/peers/{peer}/bench", self.base_url))
            .bearer_auth(&self.token)
            .json(&BenchReq { bytes })
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn send_message(&self, peer: &str, channel: &str, payload: Vec<u8>) -> Result<()> {
        let resp = self
            .http
            .post(format!(
                "{}/v1/peers/{peer}/channels/{channel}/msg",
                self.base_url
            ))
            .bearer_auth(&self.token)
            .body(payload)
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status();
            let err = resp
                .json::<ErrorBody>()
                .await
                .map(|b| b.error)
                .unwrap_or_else(|_| status.to_string());
            Err(anyhow!("IPC error ({status}): {err}"))
        }
    }
}

async fn parse_json<T: serde::de::DeserializeOwned>(resp: reqwest::Response) -> Result<T> {
    let status = resp.status();
    if status.is_success() {
        Ok(resp.json::<T>().await?)
    } else {
        let err = resp
            .json::<ErrorBody>()
            .await
            .map(|b| b.error)
            .unwrap_or_else(|_| status.to_string());
        Err(anyhow!("IPC error ({status}): {err}"))
    }
}
