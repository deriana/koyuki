//! Local IPC server & typed client SDK for the Koyuki P2P daemon (`koyukid`).

pub mod client;
pub mod server;
pub mod types;

pub use client::IpcClient;
pub use server::{IpcServerHandle, build_router, start_ipc_server};
pub use types::{
    BenchReq, ErrorBody, IpcEvent, JoinReq, PairReq, PairResp, PeerView, SelfInfo, StreamOpenNotice,
};

#[cfg(test)]
mod tests {
    use super::*;
    use koyuki_core::{KoyukiNode, KoyukiPaths, LocalIdentity};
    use std::time::Duration;

    fn temp_paths(tag: &str) -> KoyukiPaths {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "koyuki-ipc-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        KoyukiPaths::from_dir(dir)
    }

    #[tokio::test]
    async fn ipc_auth_pair_ping_and_message_e2e() {
        let paths_a = temp_paths("a");
        let paths_b = temp_paths("b");
        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec!["gpu".into()], true)
            .expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-linux".into()), vec![], true).expect("init b");

        let token_a = paths_a.load_or_create_ipc_token().expect("tok a");
        let token_b = paths_b.load_or_create_ipc_token().expect("tok b");

        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");

        let srv_a = start_ipc_server(node_a.clone(), token_a.clone(), "127.0.0.1:0", None)
            .await
            .expect("ipc a");
        let srv_b = start_ipc_server(node_b.clone(), token_b.clone(), "127.0.0.1:0", None)
            .await
            .expect("ipc b");

        let bad_client = IpcClient::new(format!("http://{}", srv_a.local_addr), "wrong-token");
        assert!(
            bad_client.self_info().await.is_err(),
            "unauthorized IPC request must be rejected"
        );

        let client_a = IpcClient::new(format!("http://{}", srv_a.local_addr), token_a);
        let client_b = IpcClient::new(format!("http://{}", srv_b.local_addr), token_b);

        let self_a = client_a.self_info().await.expect("self a");
        assert_eq!(self_a.meta.name, "pc-win");

        // Pair via IPC
        let pair_resp = client_a.pair(60).await.expect("pair a");
        let joined = client_b.join(&pair_resp.ticket).await.expect("join b");
        assert_eq!(joined.name, "pc-win");

        // Ping via IPC
        let ping = client_b.ping("pc-win").await.expect("ping via ipc");
        assert_eq!(ping.peer_name, "pc-win");
        assert!(matches!(ping.path.as_str(), "lan" | "direct_p2p"));

        // Peers view shows live online status
        let peers_b = client_b.peers().await.expect("peers b");
        assert_eq!(peers_b.len(), 1);
        assert_eq!(peers_b[0].presence.state, "online");

        // Send message via IPC -> received on Node A
        let mut rx_a = node_a.subscribe_messages();
        client_b
            .send_message("pc-win", "koyuki.clip", b"https://koyuki.dev".to_vec())
            .await
            .expect("send via ipc");
        let msg = tokio::time::timeout(Duration::from_secs(5), rx_a.recv())
            .await
            .expect("recv timeout")
            .expect("recv");
        assert_eq!(msg.channel, "koyuki.clip");
        assert_eq!(msg.payload, b"https://koyuki.dev");

        srv_a.shutdown();
        srv_b.shutdown();
        node_a.shutdown().await;
        node_b.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
    }
}
