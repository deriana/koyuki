//! Local identity, configuration, and peer registry storage for Koyuki.

use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use directories::ProjectDirs;
use iroh::{EndpointId, SecretKey};
use koyuki_proto::{DeviceMeta, DeviceOs, PeerRecord, PeerStatus, now_unix};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Resolved filesystem paths for local Koyuki state.
#[derive(Debug, Clone)]
pub struct KoyukiPaths {
    pub root: PathBuf,
}

impl KoyukiPaths {
    /// Resolve default storage directory (`KOYUKI_HOME` env var or OS config dir).
    pub fn detect() -> Result<Self> {
        if let Ok(custom) = std::env::var("KOYUKI_HOME")
            && !custom.trim().is_empty()
        {
            return Ok(Self {
                root: PathBuf::from(custom),
            });
        }
        let dirs = ProjectDirs::from("dev", "deryana", "koyuki")
            .ok_or_else(|| anyhow!("unable to determine OS config directory"))?;
        Ok(Self {
            root: dirs.config_dir().to_path_buf(),
        })
    }

    pub fn from_dir(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn ensure_dir(&self) -> Result<()> {
        fs::create_dir_all(&self.root)
            .with_context(|| format!("failed to create directory {}", self.root.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }

    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn identity_file(&self) -> PathBuf {
        self.root.join("identity.key")
    }

    pub fn peers_file(&self) -> PathBuf {
        self.root.join("peers.json")
    }
}

/// Local node configuration persisted in `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeConfig {
    pub name: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
}

impl NodeConfig {
    pub fn default_for_host(name: Option<String>, capabilities: Vec<String>) -> Self {
        let resolved_name = name.unwrap_or_else(default_device_name);
        Self {
            name: resolved_name,
            capabilities,
            relay_url: None,
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse TOML {}", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let raw = toml::to_string_pretty(self)?;
        write_atomic(path, raw.as_bytes(), false)
    }
}

/// Local cryptographic identity (`SecretKey`) paired with `NodeConfig`.
#[derive(Debug, Clone)]
pub struct LocalIdentity {
    pub secret_key: SecretKey,
    pub config: NodeConfig,
}

impl LocalIdentity {
    pub fn init(
        paths: &KoyukiPaths,
        name: Option<String>,
        capabilities: Vec<String>,
        force: bool,
    ) -> Result<Self> {
        paths.ensure_dir()?;
        let key_path = paths.identity_file();
        let cfg_path = paths.config_file();

        let secret_key = if key_path.exists() && !force {
            load_secret_key(&key_path)?
        } else {
            let key = SecretKey::generate();
            save_secret_key(&key_path, &key)?;
            key
        };

        let config = if cfg_path.exists() && !force {
            let mut existing = NodeConfig::load(&cfg_path)?;
            if let Some(new_name) = name {
                existing.name = new_name;
            }
            if !capabilities.is_empty() {
                existing.capabilities = capabilities;
            }
            existing.save(&cfg_path)?;
            existing
        } else {
            let cfg = NodeConfig::default_for_host(name, capabilities);
            cfg.save(&cfg_path)?;
            cfg
        };

        // Ensure peers.json exists
        let peers = PeerStore::load_or_create(paths.peers_file())?;
        peers.save()?;

        Ok(Self { secret_key, config })
    }

    pub fn load(paths: &KoyukiPaths) -> Result<Self> {
        let key_path = paths.identity_file();
        let cfg_path = paths.config_file();
        if !key_path.exists() || !cfg_path.exists() {
            return Err(anyhow!(
                "koyuki is not initialized in {} — run `koyuki init` first",
                paths.root.display()
            ));
        }
        let secret_key = load_secret_key(&key_path)?;
        let config = NodeConfig::load(&cfg_path)?;
        Ok(Self { secret_key, config })
    }

    pub fn node_id(&self) -> EndpointId {
        self.secret_key.public()
    }

    pub fn device_meta(&self) -> DeviceMeta {
        DeviceMeta {
            node_id: self.node_id().to_string(),
            name: self.config.name.clone(),
            os: DeviceOs::current(),
            capabilities: self.config.capabilities.clone(),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct PeerRegistryFile {
    peers: BTreeMap<String, PeerRecord>,
}

/// Thread-safe persistent peer registry (`peers.json`).
#[derive(Debug, Clone)]
pub struct PeerStore {
    path: PathBuf,
    inner: Arc<RwLock<PeerRegistryFile>>,
}

impl PeerStore {
    pub fn load_or_create(path: PathBuf) -> Result<Self> {
        let registry = if path.exists() {
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            serde_json::from_str::<PeerRegistryFile>(&raw)
                .with_context(|| format!("failed to parse {}", path.display()))?
        } else {
            PeerRegistryFile::default()
        };
        Ok(Self {
            path,
            inner: Arc::new(RwLock::new(registry)),
        })
    }

    pub fn save(&self) -> Result<()> {
        let guard = self.inner.read().map_err(|_| anyhow!("peer store poisoned"))?;
        let json = serde_json::to_vec_pretty(&*guard)?;
        drop(guard);
        write_atomic(&self.path, &json, false)
    }

    pub fn upsert_trusted(&self, mut record: PeerRecord) -> Result<()> {
        record.status = PeerStatus::Trusted;
        record.updated_at_unix = now_unix();
        {
            let mut guard = self.inner.write().map_err(|_| anyhow!("peer store poisoned"))?;
            guard.peers.insert(record.node_id.clone(), record);
        }
        self.save()
    }

    pub fn revoke(&self, query: &str) -> Result<PeerRecord> {
        let updated = {
            let mut guard = self.inner.write().map_err(|_| anyhow!("peer store poisoned"))?;
            let key = find_peer_key(&guard.peers, query)
                .ok_or_else(|| anyhow!("peer not found: {query}"))?;
            let entry = guard.peers.get_mut(&key).expect("key exists");
            entry.status = PeerStatus::Revoked;
            entry.updated_at_unix = now_unix().max(entry.updated_at_unix.saturating_add(1));
            entry.clone()
        };
        self.save()?;
        Ok(updated)
    }

    /// Merge remote peer records using monotonic `updated_at_unix` (revocation wins ties).
    pub fn merge_roster(&self, records: Vec<PeerRecord>, self_node_id: &str) -> Result<usize> {
        let mut changed = 0usize;
        {
            let mut guard = self.inner.write().map_err(|_| anyhow!("peer store poisoned"))?;
            for rec in records {
                if rec.node_id == self_node_id {
                    continue;
                }
                let should_replace = match guard.peers.get(&rec.node_id) {
                    None => true,
                    Some(existing) => {
                        rec.updated_at_unix > existing.updated_at_unix
                            || (rec.updated_at_unix == existing.updated_at_unix
                                && rec.status == PeerStatus::Revoked
                                && existing.status != PeerStatus::Revoked)
                    }
                };
                if should_replace {
                    guard.peers.insert(rec.node_id.clone(), rec);
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.save()?;
        }
        Ok(changed)
    }

    pub fn is_trusted(&self, id: &EndpointId) -> bool {
        let id_str = id.to_string();
        self.inner
            .read()
            .ok()
            .and_then(|g| g.peers.get(&id_str).map(|p| p.status == PeerStatus::Trusted))
            .unwrap_or(false)
    }

    pub fn resolve(&self, query: &str) -> Option<PeerRecord> {
        let guard = self.inner.read().ok()?;
        let key = find_peer_key(&guard.peers, query)?;
        guard.peers.get(&key).cloned()
    }

    pub fn list(&self) -> Vec<PeerRecord> {
        self.inner
            .read()
            .map(|g| g.peers.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn trusted_peers(&self) -> Vec<PeerRecord> {
        self.list()
            .into_iter()
            .filter(|p| p.status == PeerStatus::Trusted)
            .collect()
    }
}

fn find_peer_key(peers: &BTreeMap<String, PeerRecord>, query: &str) -> Option<String> {
    let q = query.trim();
    if peers.contains_key(q) {
        return Some(q.to_string());
    }
    // Exact name match (case-insensitive)
    if let Some((k, _)) = peers
        .iter()
        .find(|(_, v)| v.name.eq_ignore_ascii_case(q))
    {
        return Some(k.clone());
    }
    // Unique NodeId prefix match
    let matches: Vec<&String> = peers
        .keys()
        .filter(|k| k.starts_with(q))
        .collect();
    if matches.len() == 1 {
        return Some(matches[0].clone());
    }
    None
}

fn load_secret_key(path: &Path) -> Result<SecretKey> {
    let encoded = fs::read_to_string(path)
        .with_context(|| format!("failed to read identity key {}", path.display()))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded.trim())
        .context("corrupted identity.key base64")?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow!("identity.key must be exactly 32 bytes"))?;
    Ok(SecretKey::from_bytes(&arr))
}

fn save_secret_key(path: &Path, key: &SecretKey) -> Result<()> {
    let encoded = URL_SAFE_NO_PAD.encode(key.to_bytes());
    write_atomic(path, encoded.as_bytes(), true)
}

fn write_atomic(path: &Path, data: &[u8], secret: bool) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)
        .with_context(|| format!("failed to write temp file {}", tmp.display()))?;
    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = secret;
    fs::rename(&tmp, path)
        .with_context(|| format!("failed to move {} to {}", tmp.display(), path.display()))?;
    Ok(())
}

fn default_device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .unwrap_or_else(|| format!("koyuki-{}", DeviceOs::current().as_str()))
}
