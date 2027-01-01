//! Local identity, configuration, IPC token, and peer registry storage for Koyuki.

use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use directories::ProjectDirs;
use iroh::{EndpointId, SecretKey};
use koyuki_proto::{DeviceMeta, DeviceOs, PeerRecord, PeerStatus, now_unix};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Default localhost HTTP/WS IPC bind address for `koyukid`.
pub const DEFAULT_IPC_ADDR: &str = "127.0.0.1:7331";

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

    pub fn ipc_token_file(&self) -> PathBuf {
        self.root.join("ipc.token")
    }

    /// Unix domain socket path on Linux/macOS (`$XDG_RUNTIME_DIR/koyukid.sock` when no custom KOYUKI_HOME).
    pub fn ipc_socket_file(&self) -> PathBuf {
        if std::env::var("KOYUKI_HOME")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
        {
            return self.root.join("koyukid.sock");
        }
        if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
            && !runtime_dir.trim().is_empty()
        {
            return PathBuf::from(runtime_dir).join("koyukid.sock");
        }
        self.root.join("koyukid.sock")
    }

    /// Load existing local IPC bearer token or generate a new 32-byte secret (`0600` on Unix).
    pub fn load_or_create_ipc_token(&self) -> Result<String> {
        self.ensure_dir()?;
        let path = self.ipc_token_file();
        if path.exists() {
            let token = fs::read_to_string(&path)?.trim().to_string();
            if !token.is_empty() {
                return Ok(token);
            }
        }
        let token = URL_SAFE_NO_PAD.encode(SecretKey::generate().to_bytes());
        write_atomic(&path, token.as_bytes(), true)?;
        Ok(token)
    }

    pub fn load_ipc_token(&self) -> Result<String> {
        let path = self.ipc_token_file();
        let token = fs::read_to_string(&path)
            .with_context(|| format!("failed to read IPC token {}", path.display()))?
            .trim()
            .to_string();
        if token.is_empty() {
            return Err(anyhow!("IPC token file is empty"));
        }
        Ok(token)
    }
}

fn default_ipc_addr() -> String {
    DEFAULT_IPC_ADDR.to_string()
}

/// Local node configuration persisted in `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeConfig {
    pub name: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default = "default_ipc_addr")]
    pub ipc_addr: String,
}

impl NodeConfig {
    pub fn default_for_host(name: Option<String>, capabilities: Vec<String>) -> Self {
        let resolved_name = name.unwrap_or_else(default_device_name);
        Self {
            name: resolved_name,
            capabilities,
            relay_url: None,
            ipc_addr: default_ipc_addr(),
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

        // Ensure peers.json and ipc.token exist
        let peers = PeerStore::load_or_create(paths.peers_file())?;
        peers.save()?;
        let _ = paths.load_or_create_ipc_token()?;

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

    /// Permanently delete revoked peer records (`query = None` removes all revoked peers).
    /// shortcut: if an offline peer still holds a stale `Trusted` record for a pruned ID, reconnecting could re-introduce it; keep revoked until all devices sync.
    pub fn prune_revoked(&self, query: Option<&str>) -> Result<Vec<PeerRecord>> {
        let removed = {
            let mut guard = self.inner.write().map_err(|_| anyhow!("peer store poisoned"))?;
            match query {
                Some(q) => {
                    let key = find_revoked_peer_key(&guard.peers, q)
                        .or_else(|| find_peer_key(&guard.peers, q))
                        .ok_or_else(|| anyhow!("peer not found: {q}"))?;
                    let rec = guard.peers.get(&key).expect("key exists");
                    if rec.status != PeerStatus::Revoked {
                        return Err(anyhow!(
                            "peer '{}' is still trusted — run `koyuki revoke` first",
                            rec.name
                        ));
                    }
                    vec![guard.peers.remove(&key).expect("key exists")]
                }
                None => {
                    let keys: Vec<String> = guard
                        .peers
                        .iter()
                        .filter(|(_, v)| v.status == PeerStatus::Revoked)
                        .map(|(k, _)| k.clone())
                        .collect();
                    keys.into_iter()
                        .filter_map(|k| guard.peers.remove(&k))
                        .collect()
                }
            }
        };
        if !removed.is_empty() {
            self.save()?;
        }
        Ok(removed)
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
                    // Don't re-add revoked tombstones for peers we no longer store (already rejected by allowlist).
                    None => rec.status == PeerStatus::Trusted,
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

    /// Return true if `self` holds any peer record (excluding `remote_node_id`)
    /// that is absent from `remote_records` or strictly fresher than the remote copy.
    pub fn has_newer_records_for(
        &self,
        remote_records: &[PeerRecord],
        remote_node_id: &str,
    ) -> bool {
        let Ok(guard) = self.inner.read() else {
            return false;
        };
        let remote_map: HashMap<&str, &PeerRecord> = remote_records
            .iter()
            .map(|r| (r.node_id.as_str(), r))
            .collect();
        for (id, local_rec) in &guard.peers {
            if id == remote_node_id {
                continue;
            }
            match remote_map.get(id.as_str()) {
                None => {
                    if local_rec.status == PeerStatus::Trusted {
                        return true;
                    }
                }
                Some(remote_rec) => {
                    if local_rec.updated_at_unix > remote_rec.updated_at_unix
                        || (local_rec.updated_at_unix == remote_rec.updated_at_unix
                            && local_rec.status == PeerStatus::Revoked
                            && remote_rec.status != PeerStatus::Revoked)
                    {
                        return true;
                    }
                }
            }
        }
        false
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

fn find_revoked_peer_key(peers: &BTreeMap<String, PeerRecord>, query: &str) -> Option<String> {
    let q = query.trim();
    if let Some(rec) = peers.get(q)
        && rec.status == PeerStatus::Revoked
    {
        return Some(q.to_string());
    }
    if let Some((k, _)) = peers
        .iter()
        .find(|(_, v)| v.status == PeerStatus::Revoked && v.name.eq_ignore_ascii_case(q))
    {
        return Some(k.clone());
    }
    let matches: Vec<&String> = peers
        .iter()
        .filter(|(k, v)| v.status == PeerStatus::Revoked && k.starts_with(q))
        .map(|(k, _)| k)
        .collect();
    if matches.len() == 1 {
        return Some(matches[0].clone());
    }
    None
}

fn find_peer_key(peers: &BTreeMap<String, PeerRecord>, query: &str) -> Option<String> {
    let q = query.trim();
    if peers.contains_key(q) {
        return Some(q.to_string());
    }
    // Prefer a trusted peer when multiple devices share the same name (e.g. after reinstall).
    if let Some((k, _)) = peers
        .iter()
        .find(|(_, v)| v.status == PeerStatus::Trusted && v.name.eq_ignore_ascii_case(q))
    {
        return Some(k.clone());
    }
    if let Some((k, _)) = peers
        .iter()
        .find(|(_, v)| v.name.eq_ignore_ascii_case(q))
    {
        return Some(k.clone());
    }
    let matches: Vec<&String> = peers.keys().filter(|k| k.starts_with(q)).collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_peer_key_prefers_trusted_over_revoked_same_name() {
        let mut peers = BTreeMap::new();
        peers.insert(
            "53ebc9bc-old".into(),
            PeerRecord {
                node_id: "53ebc9bc-old".into(),
                name: "infinix-x6812b".into(),
                os: DeviceOs::Android,
                capabilities: vec![],
                status: PeerStatus::Revoked,
                updated_at_unix: 10,
                relay_url: None,
                direct_addrs: vec![],
            },
        );
        peers.insert(
            "6160c4a8-new".into(),
            PeerRecord {
                node_id: "6160c4a8-new".into(),
                name: "infinix-x6812b".into(),
                os: DeviceOs::Android,
                capabilities: vec![],
                status: PeerStatus::Trusted,
                updated_at_unix: 20,
                relay_url: None,
                direct_addrs: vec![],
            },
        );

        assert_eq!(
            find_peer_key(&peers, "infinix-x6812b").as_deref(),
            Some("6160c4a8-new")
        );
        assert_eq!(
            find_peer_key(&peers, "53ebc9bc").as_deref(),
            Some("53ebc9bc-old")
        );
    }

    #[test]
    fn prune_revoked_removes_only_revoked_and_ignores_remote_revoked_readd() {
        let dir = std::env::temp_dir().join(format!("koyuki-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let store = PeerStore::load_or_create(dir.join("peers.json")).expect("store");

        let trusted = PeerRecord {
            node_id: "node-good".into(),
            name: "laptop".into(),
            os: DeviceOs::Linux,
            capabilities: vec![],
            status: PeerStatus::Trusted,
            updated_at_unix: 10,
            relay_url: None,
            direct_addrs: vec![],
        };
        let old = PeerRecord {
            node_id: "node-old".into(),
            name: "phone".into(),
            os: DeviceOs::Android,
            capabilities: vec![],
            status: PeerStatus::Trusted,
            updated_at_unix: 10,
            relay_url: None,
            direct_addrs: vec![],
        };
        store.upsert_trusted(trusted).expect("upsert good");
        store.upsert_trusted(old).expect("upsert old");
        let revoked_rec = store.revoke("node-old").expect("revoke");

        assert!(store.prune_revoked(Some("laptop")).is_err());
        let removed = store.prune_revoked(None).expect("prune all");
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].node_id, "node-old");
        assert_eq!(store.list().len(), 1);

        // Remote roster still carrying the revoked tombstone must not re-add it
        let merged = store.merge_roster(vec![revoked_rec], "self-node").expect("merge");
        assert_eq!(merged, 0);
        assert_eq!(store.list().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
