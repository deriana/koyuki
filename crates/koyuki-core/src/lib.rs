//! Koyuki Core — Pure application-level P2P mesh, identity, pairing, presence, and channel multiplexer.

pub mod node;
pub mod storage;

pub use node::{
    BenchReport, IncomingMessage, KoyukiNode, PeerByteStream, PeerPresence, PingReport,
};
pub use storage::{DEFAULT_IPC_ADDR, KoyukiPaths, LocalIdentity, NodeConfig, PeerStore};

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

        // 2. Ping B -> A + check presence updated
        let ping = node_b.ping("pc-win").await.expect("ping");
        assert_eq!(ping.peer_name, "pc-win");
        assert!(matches!(ping.path.as_str(), "lan" | "direct_p2p"));
        assert_eq!(node_b.peer_presence(&joined_a.node_id).state, "online");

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

    #[tokio::test]
    async fn byte_stream_bidirectional_e2e() {
        let paths_a = temp_paths("stream-a");
        let paths_b = temp_paths("stream-b");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("hp-android".into()), vec![], true).expect("init b");

        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");

        let (ticket, _rx) = node_a.create_pair_ticket(60).expect("ticket");
        node_b.join_with_ticket(&ticket).await.expect("join");

        // Register a bi-directional ByteStream handler on Node A for `koyuki.fs`
        let mut incoming_streams = node_a
            .register_stream_channel("koyuki.fs")
            .expect("register");
        let server_task = tokio::spawn(async move {
            let mut stream = incoming_streams.recv().await.expect("incoming stream");
            assert_eq!(stream.channel, "koyuki.fs");
            assert_eq!(stream.meta, b"photo.webp");
            let data = stream.recv.read_to_end(1024 * 1024).await.expect("read");
            let summary = format!("received:{}", data.len());
            stream.send.write_all(summary.as_bytes()).await.expect("write");
            stream.send.finish().expect("finish");
        });

        let mut client_stream = node_b
            .open_byte_stream("pc-win", "koyuki.fs", b"photo.webp".to_vec())
            .await
            .expect("open_byte_stream");
        let payload = vec![0x42u8; 256 * 1024];
        client_stream.send.write_all(&payload).await.expect("send");
        client_stream.send.finish().expect("finish");

        let reply = client_stream
            .recv
            .read_to_end(1024)
            .await
            .expect("read reply");
        assert_eq!(reply, b"received:262144");
        server_task.await.expect("server task");

        node_a.shutdown().await;
        node_b.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
    }

    #[tokio::test]
    async fn three_node_roster_sync_e2e() {
        let paths_a = temp_paths("roster-a");
        let paths_b = temp_paths("roster-b");
        let paths_c = temp_paths("roster-c");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-linux".into()), vec![], true).expect("init b");
        LocalIdentity::init(&paths_c, Some("hp-android".into()), vec![], true).expect("init c");

        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");
        let node_c = KoyukiNode::start_local_only(&paths_c).await.expect("start c");

        // Pair A <-> B
        let (t1, rx1) = node_a.create_pair_ticket(60).expect("t1");
        node_b.join_with_ticket(&t1).await.expect("b join a");
        let _ = rx1.await;

        // Pair A <-> C -> C receives B in roster, and A gossips C to B
        let (t2, rx2) = node_a.create_pair_ticket(60).expect("t2");
        node_c.join_with_ticket(&t2).await.expect("c join a");
        let _ = rx2.await;

        // Wait briefly for background roster gossip A -> B
        let mut synced = false;
        for _ in 0..30 {
            if node_b.peers().resolve("hp-android").is_some() {
                synced = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(synced, "node B should receive node C via roster gossip");
        assert!(
            node_c.peers().resolve("laptop-linux").is_some(),
            "node C should receive node B in initial join roster"
        );

        // Now B can ping C directly without ever pairing B <-> C!
        let ping_bc = node_b.ping("hp-android").await.expect("b ping c");
        assert_eq!(ping_bc.peer_name, "hp-android");

        node_a.shutdown().await;
        node_b.shutdown().await;
        node_c.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
        let _ = std::fs::remove_dir_all(&paths_c.root);
    }

    #[tokio::test]
    async fn standalone_pair_shutdown_does_not_drop_pair_response() {
        for iter in 0..5 {
            let paths_a = temp_paths(&format!("standalone-a-{iter}"));
            let paths_b = temp_paths(&format!("standalone-b-{iter}"));

            LocalIdentity::init(&paths_a, Some("pc-win".into()), vec!["gpu".into()], true)
                .expect("init a");
            LocalIdentity::init(
                &paths_b,
                Some("laptop-linux".into()),
                vec!["desktop".into()],
                true,
            )
            .expect("init b");

            let node_a = KoyukiNode::start_local_only(&paths_a)
                .await
                .expect("start a");
            let node_b = KoyukiNode::start_local_only(&paths_b)
                .await
                .expect("start b");

            let (ticket, paired_rx) = node_a.create_pair_ticket(60).expect("ticket");

            // Simulate standalone `koyuki pair`: immediately shut down the inviter
            // node as soon as `paired_rx` fires.
            let inviter_node = node_a.clone();
            let inviter_task = tokio::spawn(async move {
                let peer = tokio::time::timeout(Duration::from_secs(5), paired_rx)
                    .await
                    .expect("pair notify timeout")
                    .expect("pair notify");
                inviter_node.shutdown().await;
                peer
            });

            let joined = node_b
                .join_with_ticket(&ticket)
                .await
                .expect("join must receive PairResponse before inviter shuts down");
            assert_eq!(joined.name, "pc-win");

            let paired = inviter_task.await.expect("inviter task");
            assert_eq!(paired.name, "laptop-linux");
            assert!(node_b.peers().resolve("pc-win").is_some());
            assert!(node_a.peers().resolve("laptop-linux").is_some());

            node_b.shutdown().await;
            let _ = std::fs::remove_dir_all(&paths_a.root);
            let _ = std::fs::remove_dir_all(&paths_b.root);
        }
    }

    #[tokio::test]
    async fn pair_ticket_is_single_use_one_device_only() {
        let paths_a = temp_paths("single-use-a");
        let paths_b = temp_paths("single-use-b");
        let paths_c = temp_paths("single-use-c");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-linux".into()), vec![], true).expect("init b");
        LocalIdentity::init(&paths_c, Some("hp-android".into()), vec![], true).expect("init c");

        let node_a = KoyukiNode::start_local_only(&paths_a)
            .await
            .expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b)
            .await
            .expect("start b");
        let node_c = KoyukiNode::start_local_only(&paths_c)
            .await
            .expect("start c");

        // 1. Ticket t1 succeeds for the first device (B)
        let (t1, rx1) = node_a.create_pair_ticket(60).expect("t1");
        node_b.join_with_ticket(&t1).await.expect("b join with t1");
        let _ = rx1.await;

        // 2. Reusing t1 on a second device (C) MUST be rejected with a clear single-use reason
        let err = node_c
            .join_with_ticket(&t1)
            .await
            .expect_err("second device must not reuse consumed ticket");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("already used") && msg.contains("1 ticket = 1 device"),
            "unexpected rejection message: {msg}"
        );
        assert!(node_a.peers().resolve("hp-android").is_none());
        assert!(node_c.peers().resolve("pc-win").is_none());

        // 3. Generating a newer ticket invalidates an earlier unused ticket
        let (t_stale, _rx_stale) = node_a.create_pair_ticket(60).expect("t_stale");
        let (t2, rx2) = node_a.create_pair_ticket(60).expect("t2");
        assert!(
            node_c.join_with_ticket(&t_stale).await.is_err(),
            "stale unused ticket must be invalidated by a newer ticket"
        );

        // 4. Device C succeeds only after using the newly generated ticket t2
        node_c.join_with_ticket(&t2).await.expect("c join with t2");
        let _ = rx2.await;
        assert!(node_a.peers().resolve("hp-android").is_some());
        assert!(node_c.peers().resolve("pc-win").is_some());

        node_a.shutdown().await;
        node_b.shutdown().await;
        node_c.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
        let _ = std::fs::remove_dir_all(&paths_c.root);
    }

    #[tokio::test]
    async fn concurrent_joins_with_same_ticket_allow_only_one_device() {
        let paths_a = temp_paths("concurrent-a");
        let paths_b = temp_paths("concurrent-b");
        let paths_c = temp_paths("concurrent-c");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-linux".into()), vec![], true).expect("init b");
        LocalIdentity::init(&paths_c, Some("hp-android".into()), vec![], true).expect("init c");

        let node_a = KoyukiNode::start_local_only(&paths_a)
            .await
            .expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b)
            .await
            .expect("start b");
        let node_c = KoyukiNode::start_local_only(&paths_c)
            .await
            .expect("start c");

        let (ticket, _rx) = node_a.create_pair_ticket(60).expect("ticket");
        let (res_b, res_c) = tokio::join!(
            node_b.join_with_ticket(&ticket),
            node_c.join_with_ticket(&ticket),
        );

        let successes = usize::from(res_b.is_ok()) + usize::from(res_c.is_ok());
        assert_eq!(
            successes, 1,
            "strictly one device may succeed per ticket (b={res_b:?}, c={res_c:?})"
        );
        assert_eq!(node_a.peers().trusted_peers().len(), 1);

        node_a.shutdown().await;
        node_b.shutdown().await;
        node_c.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
        let _ = std::fs::remove_dir_all(&paths_c.root);
    }
}
