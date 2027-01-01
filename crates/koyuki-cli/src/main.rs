//! `koyuki` — CLI for the Koyuki Core P2P engine (daemon-aware with standalone fallback).

use anyhow::{Result, anyhow};
use clap::{Parser, Subcommand};
use koyuki_core::{KoyukiNode, KoyukiPaths, LocalIdentity, PeerStore};
use koyuki_ipc::IpcClient;
use koyuki_proto::PeerStatus;
use qrcode::QrCode;
use qrcode::render::unicode;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "koyuki",
    version,
    about = "Core P2P networking CLI for the Koyuki Ecosystem (non-VPN)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Initialize this device's Ed25519 identity and config.
    Init {
        /// Human-readable device name (e.g. pc-win, laptop-hyprland).
        #[arg(long)]
        name: Option<String>,
        /// Capability tags advertised to peers (repeatable, e.g. --cap gpu --cap storage).
        #[arg(long = "cap")]
        capabilities: Vec<String>,
        /// Overwrite existing identity keypair and config.
        #[arg(long)]
        force: bool,
    },
    /// Show this device's NodeId, name, and config directory.
    Id,
    /// Show live status of the running `koyukid` daemon.
    Status,
    /// Open a temporary pairing window and display a QR code + invite ticket.
    Pair {
        /// Ticket lifetime in seconds.
        #[arg(long, default_value_t = 120)]
        ttl: u64,
    },
    /// Join an existing Koyuki device using an invite ticket (`koyuki1:...`).
    Join {
        /// Encoded invite ticket from `koyuki pair`.
        ticket: String,
    },
    /// List all paired and revoked devices (live status when `koyukid` is running).
    Peers,
    /// Revoke a paired device by name or NodeId prefix.
    Revoke {
        /// Peer name or NodeId prefix.
        peer: String,
        /// Also broadcast revocation tombstone online to other trusted peers.
        #[arg(long)]
        broadcast: bool,
    },
    /// Remove revoked device entries from local `peers.json` so they do not pile up.
    Prune {
        /// Optional revoked peer name or NodeId prefix (omit to remove all revoked peers).
        peer: Option<String>,
    },
    /// Ping a trusted peer over P2P QUIC and show RTT + active path (lan / direct_p2p / relay).
    Ping {
        /// Peer name or NodeId prefix.
        peer: String,
        /// Number of pings to send.
        #[arg(short, long, default_value_t = 4)]
        count: u32,
    },
    /// Benchmark streaming throughput to a trusted peer.
    Bench {
        /// Peer name or NodeId prefix.
        peer: String,
        /// Megabytes to stream.
        #[arg(long, default_value_t = 10)]
        mb: u64,
    },
    /// Send a UTF-8 message on a `koyuki.*` channel to a trusted peer.
    Send {
        /// Peer name or NodeId prefix.
        peer: String,
        /// Channel name (e.g. koyuki.test, koyuki.clip).
        channel: String,
        /// Message text to send.
        message: String,
    },
    /// Run a foreground listener printing incoming messages on a channel (or `*` for all).
    Listen {
        /// Channel name filter, or `*` for all channels.
        #[arg(default_value = "*")]
        channel: String,
    },
    /// Run local diagnostics on identity, peer store, daemon IPC, and network/relay status.
    Doctor,
    /// Export or restore Koyuki identity, config, and peer roster (`peers.json`).
    Backup {
        #[command(subcommand)]
        action: BackupAction,
    },
}

#[derive(Debug, Subcommand)]
enum BackupAction {
    /// Export identity.key, config.toml, peers.json, and ipc.token to a JSON bundle.
    Export {
        /// Destination file path (e.g. koyuki-backup.json).
        output: PathBuf,
    },
    /// Restore identity, config, and peer roster from a backup JSON bundle.
    Import {
        /// Source backup file path.
        input: PathBuf,
        /// Overwrite existing identity.key and config.toml if already initialized.
        #[arg(long)]
        force: bool,
    },
}

/// Try connecting to a running `koyukid` daemon over Local IPC.
async fn try_daemon_client(paths: &KoyukiPaths) -> Option<IpcClient> {
    let client = IpcClient::from_paths(paths).ok()?;
    if client.self_info().await.is_ok() {
        Some(client)
    } else {
        None
    }
}

fn print_qr_and_ticket(ticket: &str, ttl: u64) {
    if let Ok(code) = QrCode::new(ticket.as_bytes()) {
        let rendered = code
            .render::<unicode::Dense1x2>()
            .dark_color(unicode::Dense1x2::Light)
            .light_color(unicode::Dense1x2::Dark)
            .quiet_zone(true)
            .build();
        println!("\n{rendered}\n");
    }
    println!("Invite ticket (valid for {ttl}s, single-use — 1 ticket = 1 device):\n");
    println!("  {ticket}\n");
    println!("Run on the new device:");
    println!("  koyuki join '{ticket}'\n");
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let paths = KoyukiPaths::detect()?;

    match cli.command {
        Commands::Init {
            name,
            capabilities,
            force,
        } => {
            let id = LocalIdentity::init(&paths, name, capabilities, force)?;
            println!("Initialized Koyuki device:");
            println!("  Name      : {}", id.config.name);
            println!("  NodeId    : {}", id.node_id());
            println!("  IPC Addr  : {}", id.config.ipc_addr);
            println!("  Config    : {}", paths.root.display());
        }
        Commands::Id => {
            let id = LocalIdentity::load(&paths)?;
            println!("Name         : {}", id.config.name);
            println!("OS           : {}", id.device_meta().os.as_str());
            println!("NodeId       : {}", id.node_id());
            println!("Capabilities : {:?}", id.config.capabilities);
            println!("IPC Addr     : {}", id.config.ipc_addr);
            println!("Config Dir   : {}", paths.root.display());
        }
        Commands::Status => {
            let client = IpcClient::from_paths(&paths)?;
            match client.self_info().await {
                Ok(info) => {
                    println!("Daemon       : running");
                    println!("Name         : {}", info.meta.name);
                    println!("OS           : {}", info.meta.os.as_str());
                    println!("NodeId       : {}", info.meta.node_id);
                    println!(
                        "Relay        : {}",
                        info.relay_url.as_deref().unwrap_or("none")
                    );
                    println!("IPC Endpoint : http://{}", info.ipc_addr);
                    println!("Trusted Peers: {}", info.trusted_peers);
                    if !info.direct_addrs.is_empty() {
                        println!("Direct Addrs : {}", info.direct_addrs.join(", "));
                    }
                }
                Err(_) => {
                    println!("Daemon       : stopped");
                    println!("Start it with: koyukid");
                }
            }
        }
        Commands::Pair { ttl } => {
            if let Some(client) = try_daemon_client(&paths).await {
                let resp = client.pair(ttl).await?;
                print_qr_and_ticket(&resp.ticket, resp.expires_in_secs);
                println!("Pairing window active in running `koyukid` daemon.");
                return Ok(());
            }

            let node = KoyukiNode::start(&paths).await?;
            println!("Connecting to iroh relay/network...");
            node.wait_online().await;
            let (ticket, paired_rx) = node.create_pair_ticket(ttl)?;
            print_qr_and_ticket(&ticket, ttl);
            println!("Waiting for device to join (Ctrl+C to cancel)...");

            tokio::select! {
                res = tokio::time::timeout(Duration::from_secs(ttl), paired_rx) => {
                    match res {
                        Ok(Ok(peer)) => {
                            println!("Paired successfully: {} ({}) [{}]", peer.name, peer.os.as_str(), short_id(&peer.node_id));
                        }
                        Ok(Err(_)) => return Err(anyhow!("pairing channel closed")),
                        Err(_) => return Err(anyhow!("pairing window timed out after {ttl}s")),
                    }
                }
                _ = tokio::signal::ctrl_c() => {
                    println!("Pairing cancelled.");
                }
            }
            node.shutdown().await;
        }
        Commands::Join { ticket } => {
            if let Some(client) = try_daemon_client(&paths).await {
                let peer = client.join(&ticket).await?;
                println!(
                    "Joined Koyuki ecosystem via '{}' ({}) [{}] (through koyukid)",
                    peer.name,
                    peer.os.as_str(),
                    short_id(&peer.node_id)
                );
                return Ok(());
            }

            let node = KoyukiNode::start(&paths).await?;
            println!("Connecting to inviter over P2P...");
            node.wait_online().await;
            let peer = node.join_with_ticket(&ticket).await?;
            println!(
                "Joined Koyuki ecosystem via '{}' ({}) [{}]",
                peer.name,
                peer.os.as_str(),
                short_id(&peer.node_id)
            );
            node.shutdown().await;
        }
        Commands::Peers => {
            if let Some(client) = try_daemon_client(&paths).await {
                let peers = client.peers().await?;
                if peers.is_empty() {
                    println!("No peers paired yet. Run `koyuki pair` on one device and `koyuki join <ticket>` on another.");
                    return Ok(());
                }
                println!(
                    "{:<18} {:<9} {:<9} {:<9} {:<11} {:<9} NODE_ID",
                    "NAME", "OS", "TRUST", "STATE", "PATH", "RTT"
                );
                println!("{}", "-".repeat(86));
                for view in peers {
                    let trust = match view.record.status {
                        PeerStatus::Trusted => "trusted",
                        PeerStatus::Revoked => "revoked",
                    };
                    let rtt = view
                        .presence
                        .rtt_ms
                        .map(|v| format!("{v:.1}ms"))
                        .unwrap_or_else(|| "-".into());
                    println!(
                        "{:<18} {:<9} {:<9} {:<9} {:<11} {:<9} {}",
                        view.record.name,
                        view.record.os.as_str(),
                        trust,
                        view.presence.state,
                        view.presence.path,
                        rtt,
                        short_id(&view.record.node_id)
                    );
                }
                return Ok(());
            }

            let store = PeerStore::load_or_create(paths.peers_file())?;
            let peers = store.list();
            if peers.is_empty() {
                println!("No peers paired yet. Run `koyuki pair` on one device and `koyuki join <ticket>` on another.");
                return Ok(());
            }
            println!(
                "{:<20} {:<10} {:<10} {:<16} CAPABILITIES",
                "NAME", "OS", "STATUS", "NODE_ID"
            );
            println!("{}", "-".repeat(74));
            for p in peers {
                let status = match p.status {
                    PeerStatus::Trusted => "trusted",
                    PeerStatus::Revoked => "revoked",
                };
                println!(
                    "{:<20} {:<10} {:<10} {:<16} {}",
                    p.name,
                    p.os.as_str(),
                    status,
                    short_id(&p.node_id),
                    p.capabilities.join(",")
                );
            }
        }
        Commands::Revoke { peer, broadcast } => {
            if let Some(client) = try_daemon_client(&paths).await {
                let revoked = client.revoke(&peer).await?;
                println!(
                    "Revoked '{}' [{}] via koyukid and broadcast tombstone.",
                    revoked.name,
                    short_id(&revoked.node_id)
                );
                return Ok(());
            }

            if broadcast {
                let node = KoyukiNode::start(&paths).await?;
                node.wait_online().await;
                let revoked = node.revoke_and_broadcast(&peer).await?;
                println!(
                    "Revoked '{}' [{}] and broadcast tombstone to online peers.",
                    revoked.name,
                    short_id(&revoked.node_id)
                );
                node.shutdown().await;
            } else {
                let store = PeerStore::load_or_create(paths.peers_file())?;
                let revoked = store.revoke(&peer)?;
                println!(
                    "Revoked '{}' [{}] locally.",
                    revoked.name,
                    short_id(&revoked.node_id)
                );
            }
        }
        Commands::Prune { peer } => {
            let removed = if let Some(client) = try_daemon_client(&paths).await {
                client.prune_revoked(peer.as_deref()).await?
            } else {
                let store = PeerStore::load_or_create(paths.peers_file())?;
                store.prune_revoked(peer.as_deref())?
            };
            if removed.is_empty() {
                println!("No revoked peers to remove.");
            } else {
                for rec in &removed {
                    println!("Removed revoked peer '{}' [{}].", rec.name, short_id(&rec.node_id));
                }
                println!("Pruned {} revoked peer(s).", removed.len());
            }
        }
        Commands::Ping { peer, count } => {
            if let Some(client) = try_daemon_client(&paths).await {
                for seq in 1..=count {
                    match client.ping(&peer).await {
                        Ok(rep) => println!(
                            "seq={seq} peer={} rtt={:.2}ms path={} addr={}",
                            rep.peer_name, rep.rtt_ms, rep.path, rep.remote_addr
                        ),
                        Err(err) => println!("seq={seq} error={err:#}"),
                    }
                    if seq < count {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
                return Ok(());
            }

            let node = KoyukiNode::start(&paths).await?;
            node.wait_online().await;
            for seq in 1..=count {
                match node.ping(&peer).await {
                    Ok(rep) => println!(
                        "seq={seq} peer={} rtt={:.2}ms path={} addr={}",
                        rep.peer_name, rep.rtt_ms, rep.path, rep.remote_addr
                    ),
                    Err(err) => println!("seq={seq} error={err:#}"),
                }
                if seq < count {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
            node.shutdown().await;
        }
        Commands::Bench { peer, mb } => {
            let bytes = mb * 1024 * 1024;
            println!("Streaming {mb} MiB to '{peer}'...");
            if let Some(client) = try_daemon_client(&paths).await {
                let rep = client.bench(&peer, bytes).await?;
                println!(
                    "Sent {} MiB to {} in {} ms ({:.2} MiB/s) via {}",
                    rep.bytes_sent / (1024 * 1024),
                    rep.peer_name,
                    rep.elapsed_ms,
                    rep.throughput_mbps,
                    rep.path
                );
                return Ok(());
            }

            let node = KoyukiNode::start(&paths).await?;
            node.wait_online().await;
            let rep = node.bench(&peer, bytes).await?;
            println!(
                "Sent {} MiB to {} in {} ms ({:.2} MiB/s) via {}",
                rep.bytes_sent / (1024 * 1024),
                rep.peer_name,
                rep.elapsed_ms,
                rep.throughput_mbps,
                rep.path
            );
            node.shutdown().await;
        }
        Commands::Send {
            peer,
            channel,
            message,
        } => {
            if let Some(client) = try_daemon_client(&paths).await {
                client
                    .send_message(&peer, &channel, message.into_bytes())
                    .await?;
                println!("Delivered message on channel '{channel}' to '{peer}' (via koyukid).");
                return Ok(());
            }

            let node = KoyukiNode::start(&paths).await?;
            node.wait_online().await;
            node.send_message(&peer, &channel, message.into_bytes())
                .await?;
            println!("Delivered message on channel '{channel}' to '{peer}'.");
            node.shutdown().await;
        }
        Commands::Listen { channel } => {
            let node = KoyukiNode::start(&paths).await?;
            node.wait_online().await;
            println!(
                "Listening as '{}' [{}] on channel '{}' (Ctrl+C to stop)...",
                node.device_meta().name,
                short_id(&node.node_id().to_string()),
                channel
            );
            let mut rx = node.subscribe_messages();
            loop {
                tokio::select! {
                    Ok(msg) = rx.recv() => {
                        if channel == "*" || msg.channel == channel {
                            println!(
                                "[{}] {}: {}",
                                msg.channel,
                                msg.from_name,
                                String::from_utf8_lossy(&msg.payload)
                            );
                        }
                    }
                    _ = tokio::signal::ctrl_c() => {
                        break;
                    }
                }
            }
            node.shutdown().await;
        }
        Commands::Doctor => {
            run_doctor(&paths).await?;
        }
        Commands::Backup { action } => match action {
            BackupAction::Export { output } => {
                export_backup(&paths, &output)?;
                println!("Exported Koyuki backup to {}", output.display());
            }
            BackupAction::Import { input, force } => {
                let id = import_backup(&paths, &input, force)?;
                println!(
                    "Restored Koyuki identity '{}' [{}] into {}",
                    id.config.name,
                    short_id(&id.node_id().to_string()),
                    paths.root.display()
                );
            }
        },
    }

    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
struct BackupBundle {
    version: u8,
    identity_key: String,
    config_toml: String,
    peers_json: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ipc_token: Option<String>,
}

fn export_backup(paths: &KoyukiPaths, output: &std::path::Path) -> Result<()> {
    let _ = LocalIdentity::load(paths)?;
    let identity_key = std::fs::read_to_string(paths.identity_file())?;
    let config_toml = std::fs::read_to_string(paths.config_file())?;
    let peers_json = if paths.peers_file().exists() {
        std::fs::read_to_string(paths.peers_file())?
    } else {
        r#"{"peers":{}}"#.to_string()
    };
    let ipc_token = std::fs::read_to_string(paths.ipc_token_file()).ok();

    let bundle = BackupBundle {
        version: 1,
        identity_key,
        config_toml,
        peers_json,
        ipc_token,
    };
    let raw = serde_json::to_vec_pretty(&bundle)?;
    write_file_restricted(output, &raw, true)?;
    Ok(())
}

fn import_backup(
    paths: &KoyukiPaths,
    input: &std::path::Path,
    force: bool,
) -> Result<LocalIdentity> {
    if paths.identity_file().exists() && !force {
        return Err(anyhow!(
            "identity already exists at {} (pass --force to overwrite)",
            paths.identity_file().display()
        ));
    }
    let raw = std::fs::read_to_string(input)?;
    let bundle: BackupBundle = serde_json::from_str(&raw)?;
    if bundle.version != 1 {
        return Err(anyhow!("unsupported backup version {}", bundle.version));
    }
    if bundle.identity_key.trim().is_empty() || bundle.config_toml.trim().is_empty() {
        return Err(anyhow!("backup bundle is missing identity_key or config_toml"));
    }

    paths.ensure_dir()?;
    write_file_restricted(&paths.identity_file(), bundle.identity_key.as_bytes(), true)?;
    write_file_restricted(&paths.config_file(), bundle.config_toml.as_bytes(), false)?;
    write_file_restricted(&paths.peers_file(), bundle.peers_json.as_bytes(), false)?;
    if let Some(tok) = bundle.ipc_token {
        write_file_restricted(&paths.ipc_token_file(), tok.as_bytes(), true)?;
    }

    LocalIdentity::load(paths)
}

fn write_file_restricted(path: &std::path::Path, data: &[u8], secret: bool) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, data)?;
    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = secret;
    Ok(())
}

async fn run_doctor(paths: &KoyukiPaths) -> Result<()> {
    println!("Koyuki Doctor");
    println!("  Config Dir   : {}", paths.root.display());

    let id = LocalIdentity::load(paths)?;
    println!("  Identity     : OK ({} [{}])", id.config.name, short_id(&id.node_id().to_string()));
    println!("  IPC Token    : {}", if paths.ipc_token_file().exists() { "OK" } else { "missing" });

    let store = PeerStore::load_or_create(paths.peers_file())?;
    let all_peers = store.list();
    let trusted = all_peers.iter().filter(|p| p.status == PeerStatus::Trusted).count();
    let revoked = all_peers.len() - trusted;
    println!("  Peer Store   : OK ({trusted} trusted, {revoked} revoked)");

    if let Some(client) = try_daemon_client(paths).await {
        let info = client.self_info().await?;
        println!("  Daemon IPC   : running (http://{})", info.ipc_addr);
        println!(
            "  Relay        : {}",
            info.relay_url.as_deref().unwrap_or("none (offline or local-only)")
        );
        let has_cgnat = info.direct_addrs.iter().any(|a| a.starts_with("100."));
        println!(
            "  Direct Addrs : {} (NetBird/CGNAT coexistence: {})",
            info.direct_addrs.len(),
            if has_cgnat { "detected, isolated" } else { "clean" }
        );
    } else {
        println!("  Daemon IPC   : stopped (start with `koyukid`)");
    }

    Ok(())
}

fn short_id(id: &str) -> String {
    if id.len() <= 14 {
        id.to_string()
    } else {
        format!("{}..{}", &id[..8], &id[id.len() - 4..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_export_and_import_roundtrip() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!("koyuki-cli-test-{}-{nanos}", std::process::id()));
        let src = KoyukiPaths::from_dir(base.join("src"));
        let dst = KoyukiPaths::from_dir(base.join("dst"));
        let archive = base.join("backup.json");

        let orig = LocalIdentity::init(&src, Some("pc-win".into()), vec!["gpu".into()], true)
            .expect("init");
        export_backup(&src, &archive).expect("export");

        let restored = import_backup(&dst, &archive, false).expect("import");
        assert_eq!(restored.node_id(), orig.node_id());
        assert_eq!(restored.config.name, "pc-win");

        // Second import without --force must fail
        assert!(import_backup(&dst, &archive, false).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}
