//! Koyuki Core — Pure application-level P2P mesh, identity, pairing, and channel multiplexer.

pub mod node;
pub mod storage;

pub use node::{BenchReport, IncomingMessage, KoyukiNode, PingReport};
pub use storage::{KoyukiPaths, LocalIdentity, NodeConfig, PeerStore};

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_paths(tag: &str) -> KoyukiPaths {
        let dir = std::env::temp_dir().join(format!(
            "koyuki-test-{tag}-{}",
            iroh::SecretKey::generate().public()
        ));
        KoyukiPaths::from_dir(dir)
    }

    #[tokio::test]
    async fn pair_ping_send_bench_revoke_e2e() {
        let paths_a = temp_paths("pc-win");
        let paths_b = temp_paths("laptop-linux");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec!["gpu".into()], true)
            .expect("init a");
        LocalIdentity::init(
            &paths_b,
            Some("laptop-linux".into()),
            vec!["desktop".into()],
            true,
        )
        .expect("init b");

        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");

        // 1. Pair A <-> B
        let (ticket, paired_rx) = node_a.create_pair_ticket(60).expect("ticket");
        let joined_a = node_b.join_with_ticket(&ticket).await.expect("join");
        assert_eq!(joined_a.name, "pc-win");
        let paired_b = tokio::time::timeout(Duration::from_secs(5), paired_rx)
            .await
            .expect("pair notify timeout")
            .expect("pair notify");
        assert_eq!(paired_b.name, "laptop-linux");

        // 2. Ping B -> A
        let ping = node_b.ping("pc-win").await.expect("ping");
        assert_eq!(ping.peer_name, "pc-win");
        assert_eq!(ping.path, "lan");

        // 3. Channel message B -> A
        let mut sub_a = node_a.subscribe_messages();
        node_b
            .send_message("pc-win", "koyuki.test", b"hello mesh".to_vec())
            .await
            .expect("send_message");
        let msg = tokio::time::timeout(Duration::from_secs(5), sub_a.recv())
            .await
            .expect("recv timeout")
            .expect("recv msg");
        assert_eq!(msg.channel, "koyuki.test");
        assert_eq!(msg.from_name, "laptop-linux");
        assert_eq!(msg.payload, b"hello mesh");

        // 4. Streaming bench B -> A (1 MiB)
        let bench = node_b.bench("pc-win", 1024 * 1024).await.expect("bench");
        assert_eq!(bench.bytes_sent, 1024 * 1024);

        // 5. Revoke B on A -> subsequent ping from B must fail
        node_a.peers().revoke("laptop-linux").expect("revoke");
        let after_revoke = node_b.ping("pc-win").await;
        assert!(after_revoke.is_err(), "revoked peer must be rejected");

        node_a.shutdown().await;
        node_b.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
    }
}
