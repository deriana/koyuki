//! Typed Rust client SDK for talking to a running `koyukid` daemon via Local IPC.

use crate::types::{BenchReq, ErrorBody, JoinReq, PairReq, PairResp, PeerView, SelfInfo};
use anyhow::{Context, Result, anyhow};
use koyuki_core::{BenchReport, KoyukiPaths, NodeConfig, PingReport};
use koyuki_proto::PeerRecord;
use reqwest::Client;
use std::time::Duration;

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
