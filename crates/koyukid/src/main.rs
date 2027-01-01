//! `koyukid` — Background P2P daemon + Local IPC server for the Koyuki Ecosystem.

#[cfg(any(windows, target_os = "linux"))]
mod tray;

use anyhow::Result;
use clap::Parser;
use koyuki_core::{KoyukiNode, KoyukiPaths, LocalIdentity};
use koyuki_ipc::start_ipc_server;
use std::time::Duration;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "koyukid", version, about = "Koyuki Core P2P daemon (non-VPN)")]
struct Args {
    /// Automatically initialize device identity if not yet initialized.
    #[arg(long)]
    auto_init: bool,

    /// Optional device name used with --auto-init.
    #[arg(long)]
    name: Option<String>,

    /// Override localhost HTTP/WS IPC bind address (default from config.toml, e.g. 127.0.0.1:7331).
    #[arg(long)]
    ipc_addr: Option<String>,

    /// Presence probe interval in seconds (0 disables periodic probing).
    #[arg(long, default_value_t = 30)]
    presence_interval_secs: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let paths = KoyukiPaths::detect()?;

    if args.auto_init && !paths.identity_file().exists() {
        let id = LocalIdentity::init(&paths, args.name, vec![], false)?;
        info!(name = %id.config.name, node_id = %id.node_id(), "auto-initialized koyuki identity");
    }

    let node = KoyukiNode::start(&paths).await?;
    info!("waiting for iroh relay / address discovery...");
    node.wait_online().await;

    let ipc_token = paths.load_or_create_ipc_token()?;
    let ipc_bind = args
        .ipc_addr
        .unwrap_or_else(|| node.config().ipc_addr.clone());
    let ipc_handle = start_ipc_server(
        node.clone(),
        ipc_token.clone(),
        &ipc_bind,
        Some(paths.ipc_socket_file()),
    )
    .await?;

    if args.presence_interval_secs > 0 {
        node.spawn_presence_loop(Duration::from_secs(args.presence_interval_secs));
    }

    let meta = node.device_meta();
    let addr = node.endpoint_addr();
    let relay = addr
        .relay_urls()
        .next()
        .map(|u| u.to_string())
        .unwrap_or_else(|| "none".into());
    let trusted_count = node.peers().trusted_peers().len();

    info!(
        name = %meta.name,
        os = %meta.os.as_str(),
        node_id = %meta.node_id,
        relay = %relay,
        ipc = %ipc_handle.local_addr,
        trusted_peers = trusted_count,
        "koyukid is online (pure P2P, non-VPN)"
    );

    let mut rx = node.subscribe_messages();
    let log_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            let preview = String::from_utf8_lossy(&msg.payload);
            info!(
                from = %msg.from_name,
                channel = %msg.channel,
                bytes = msg.payload.len(),
                preview = %preview.chars().take(120).collect::<String>(),
                "received channel message"
            );
        }
    });

    #[cfg(feature = "bridge")]
    let (bridge_stop_tx, bridge_task) = {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let bridge_client =
            koyuki_ipc::IpcClient::new(format!("http://{}", ipc_handle.local_addr), ipc_token);
        let task = tokio::spawn(async move {
            if let Err(err) =
                koyukibridge::run_bridge_with_client(bridge_client, Default::default(), rx).await
            {
                tracing::warn!("embedded koyukibridge stopped: {err:#}");
            }
        });
        (tx, task)
    };

    #[cfg(any(windows, target_os = "linux"))]
    let (tray_handle, mut tray_quit_rx) = match tray::spawn_tray(node.clone()).await {
        Some((h, rx)) => (Some(h), Some(rx)),
        None => (None, None),
    };

    #[cfg(any(windows, target_os = "linux"))]
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async {
            if let Some(ref mut rx) = tray_quit_rx {
                let _ = rx.await;
            } else {
                std::future::pending::<()>().await;
            }
        } => {}
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    tokio::signal::ctrl_c().await?;

    info!("shutting down koyukid...");
    #[cfg(feature = "bridge")]
    {
        let _ = bridge_stop_tx.send(true);
        let _ = bridge_task.await;
    }
    #[cfg(any(windows, target_os = "linux"))]
    if let Some(h) = tray_handle {
        h.shutdown().await;
    }
    log_task.abort();
    ipc_handle.shutdown();
    node.shutdown().await;
    Ok(())
}
