//! Koyuki Core — Pure application-level P2P mesh, identity, pairing, presence, and channel multiplexer.

pub mod node;
pub mod storage;
mod streams;

pub use iroh::endpoint::{RecvStream, SendStream};
pub use node::{
    BenchReport, IncomingMessage, KoyukiNode, PeerByteStream, PeerPresence, PeerStreamGuard,
    PingReport,
};
pub use storage::{DEFAULT_IPC_ADDR, KoyukiPaths, LocalIdentity, NodeConfig, PeerStore};
pub use streams::StreamChannel;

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

    /// A phone opens its app again: a loop that hardly runs has to look at every peer at once.
    #[tokio::test]
    async fn changing_presence_interval_probes_right_away() {
        let paths_a = temp_paths("presence-a");
        let paths_b = temp_paths("presence-b");
        LocalIdentity::init(&paths_a, Some("a".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("b".into()), vec![], true).expect("init b");
        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");
        let (ticket, _rx) = node_a.create_pair_ticket(60).expect("ticket");
        node_b.join_with_ticket(&ticket).await.expect("join");
        let id_b = node_b.node_id().to_string();

        node_a.spawn_presence_loop(Duration::from_secs(3600));
        let mut presence = node_a.subscribe_presence();
        let first = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let p = presence.recv().await.expect("presence");
                if p.node_id == id_b && p.rtt_ms.is_some() {
                    break p;
                }
            }
        })
        .await
        .expect("first probe");
        assert_eq!(first.state, "online");

        node_b.shutdown().await;
        node_a.set_presence_interval(Duration::from_secs(1800));
        tokio::time::timeout(Duration::from_secs(20), async {
            while node_a.peer_presence(&id_b).state != "offline" {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the change probes at once and finds the peer gone");

        node_a.shutdown().await;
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
    async fn releasing_old_stream_registration_keeps_newer_one() {
        let paths_a = temp_paths("reregister-a");
        let paths_b = temp_paths("reregister-b");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("hp-android".into()), vec![], true).expect("init b");

        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");

        let (ticket, _rx) = node_a.create_pair_ticket(60).expect("ticket");
        node_b.join_with_ticket(&ticket).await.expect("join");

        let first = node_a.register_stream_channel("koyuki.fs").expect("first");
        let mut second = node_a.register_stream_channel("koyuki.fs").expect("second");
        drop(first);

        let _out = node_b
            .open_byte_stream("pc-win", "koyuki.fs", b"after-release".to_vec())
            .await
            .expect("open_byte_stream");
        let stream = tokio::time::timeout(Duration::from_secs(5), second.recv())
            .await
            .expect("second registration never received the stream")
            .expect("second registration was removed");
        assert_eq!(stream.meta, b"after-release");

        // Once the current registration is released too and nobody accepts again, a waiting
        // peer sees its stream end instead of hanging. An unknown channel ends at once.
        drop(second);
        for (channel, limit_secs) in [("koyuki.fs", 15), ("koyuki.unknown", 3)] {
            let mut orphan = node_b
                .open_byte_stream("pc-win", channel, Vec::new())
                .await
                .expect("open orphan");
            let reply = tokio::time::timeout(
                Duration::from_secs(limit_secs),
                orphan.recv.read_to_end(16),
            )
            .await
            .expect("a stream without a consumer must end")
            .expect("read orphan");
            assert!(reply.is_empty());
        }

        // Shutting down releases a consumer that is still waiting.
        let mut pending = node_a.register_stream_channel("koyuki.fs").expect("pending");
        node_a.shutdown().await;
        let after_shutdown = tokio::time::timeout(Duration::from_secs(5), pending.recv())
            .await
            .expect("recv must end on shutdown");
        assert!(after_shutdown.is_none());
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
    async fn bound_ticket_works_only_between_the_two_expected_devices() {
        let paths_a = temp_paths("bound-a");
        let paths_b = temp_paths("bound-b");
        let paths_c = temp_paths("bound-c");
        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-linux".into()), vec![], true).expect("init b");
        LocalIdentity::init(&paths_c, Some("stranger".into()), vec![], true).expect("init c");
        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");
        let node_c = KoyukiNode::start_local_only(&paths_c).await.expect("start c");

        let (ticket, _rx) = node_a
            .create_pair_ticket_for(60, Some(node_b.node_id().to_string()))
            .expect("ticket");

        // A device that saw the ticket on the way can't use it, and doesn't use it up either.
        assert!(node_c.join_with_ticket(&ticket).await.is_err());
        assert!(node_a.peers().resolve("stranger").is_none());

        // The joiner refuses a ticket that isn't from the device it talked to.
        let wrong = node_c.node_id().to_string();
        assert!(node_b.join_with_ticket_from(&ticket, Some(&wrong)).await.is_err());

        let right = node_a.node_id().to_string();
        node_b
            .join_with_ticket_from(&ticket, Some(&right))
            .await
            .expect("expected device joins");
        assert!(node_a.peers().resolve("laptop-linux").is_some());

        node_a.shutdown().await;
        node_b.shutdown().await;
        node_c.shutdown().await;
        for paths in [paths_a, paths_b, paths_c] {
            let _ = std::fs::remove_dir_all(&paths.root);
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

    #[tokio::test]
    async fn four_node_mesh_auto_sync_including_offline_peer() {
        let paths_a = temp_paths("mesh4-pc");
        let paths_b = temp_paths("mesh4-laptop");
        let paths_c = temp_paths("mesh4-phone");
        let paths_d = temp_paths("mesh4-tablet");

        LocalIdentity::init(&paths_a, Some("pc-win".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-linux".into()), vec![], true).expect("init b");
        LocalIdentity::init(&paths_c, Some("hp-android".into()), vec![], true).expect("init c");
        LocalIdentity::init(&paths_d, Some("tablet".into()), vec![], true).expect("init d");

        let node_a = KoyukiNode::start_local_only(&paths_a)
            .await
            .expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b)
            .await
            .expect("start b");
        let node_c = KoyukiNode::start_local_only(&paths_c)
            .await
            .expect("start c");

        // 1. Pair 3 initial devices: A <-> B and A <-> C (mesh of 3)
        let (t1, rx1) = node_a.create_pair_ticket(60).expect("t1");
        node_b.join_with_ticket(&t1).await.expect("b join a");
        let _ = rx1.await;

        let (t2, rx2) = node_a.create_pair_ticket(60).expect("t2");
        node_c.join_with_ticket(&t2).await.expect("c join a");
        let _ = rx2.await;

        // Wait until B knows C
        for _ in 0..30 {
            if node_b.peers().resolve("hp-android").is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(node_b.peers().resolve("hp-android").is_some());

        // 2. Simulate phone (C) going OFFLINE before tablet (D) joins
        node_c.shutdown().await;

        // 3. Tablet (D) pairs ONLY ONCE with PC (A)
        let node_d = KoyukiNode::start_local_only(&paths_d)
            .await
            .expect("start d");
        let (t3, rx3) = node_a.create_pair_ticket(60).expect("t3");
        node_d.join_with_ticket(&t3).await.expect("d join a");
        let _ = rx3.await;

        // Tablet immediately knows all 3 prior devices (A, B, C)
        assert!(node_d.peers().resolve("pc-win").is_some());
        assert!(node_d.peers().resolve("laptop-linux").is_some());
        assert!(node_d.peers().resolve("hp-android").is_some());

        // Online laptop (B) automatically learns about Tablet (D) and can ping directly
        for _ in 0..40 {
            if node_b.peers().resolve("tablet").is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            node_b.peers().resolve("tablet").is_some(),
            "online peer B must receive D automatically"
        );
        node_d
            .ping("laptop-linux")
            .await
            .expect("tablet pings laptop directly without re-pairing");

        // 4. Phone (C) comes back ONLINE later and reconnects to A (or B):
        // anti-entropy RosterSync MUST automatically deliver Tablet (D) to Phone (C)!
        let node_c_restarted = KoyukiNode::start_local_only(&paths_c)
            .await
            .expect("restart c");
        node_c_restarted
            .ping("pc-win")
            .await
            .expect("phone reconnects to pc");

        for _ in 0..40 {
            if node_c_restarted.peers().resolve("tablet").is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            node_c_restarted.peers().resolve("tablet").is_some(),
            "previously-offline phone C must learn about tablet D on reconnect"
        );

        // Phone (C) and Tablet (D) can now ping each other directly without ever pairing!
        let ping_cd = node_c_restarted
            .ping("tablet")
            .await
            .expect("phone pings tablet directly after reconnect sync");
        assert_eq!(ping_cd.peer_name, "tablet");

        node_a.shutdown().await;
        node_b.shutdown().await;
        node_c_restarted.shutdown().await;
        node_d.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
        let _ = std::fs::remove_dir_all(&paths_c.root);
        let _ = std::fs::remove_dir_all(&paths_d.root);
    }

    #[tokio::test]
    async fn bidirectional_pair_merges_joiner_roster() {
        let paths_a = temp_paths("bidir-a");
        let paths_b = temp_paths("bidir-b");
        let paths_c = temp_paths("bidir-c");
        let paths_d = temp_paths("bidir-d");

        LocalIdentity::init(&paths_a, Some("dev-a".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("dev-b".into()), vec![], true).expect("init b");
        LocalIdentity::init(&paths_c, Some("dev-c".into()), vec![], true).expect("init c");
        LocalIdentity::init(&paths_d, Some("dev-d".into()), vec![], true).expect("init d");

        let node_a = KoyukiNode::start_local_only(&paths_a)
            .await
            .expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b)
            .await
            .expect("start b");
        let node_c = KoyukiNode::start_local_only(&paths_c)
            .await
            .expect("start c");
        let node_d = KoyukiNode::start_local_only(&paths_d)
            .await
            .expect("start d");

        // Cluster 1: A <-> B
        let (t1, rx1) = node_a.create_pair_ticket(60).expect("t1");
        node_b.join_with_ticket(&t1).await.expect("b join a");
        let _ = rx1.await;

        // Cluster 2: C <-> D
        let (t2, rx2) = node_c.create_pair_ticket(60).expect("t2");
        node_d.join_with_ticket(&t2).await.expect("d join c");
        let _ = rx2.await;

        // Bridge clusters with a single pair: B joins C
        let (t3, rx3) = node_c.create_pair_ticket(60).expect("t3");
        node_b.join_with_ticket(&t3).await.expect("b join c");
        let _ = rx3.await;

        // All 4 devices should now know each other transitively
        for _ in 0..40 {
            let a_knows_d = node_a.peers().resolve("dev-d").is_some();
            let d_knows_a = node_d.peers().resolve("dev-a").is_some();
            if a_knows_d && d_knows_a {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(node_c.peers().resolve("dev-a").is_some());
        assert!(node_b.peers().resolve("dev-d").is_some());
        assert!(node_a.peers().resolve("dev-d").is_some());
        assert!(node_d.peers().resolve("dev-a").is_some());

        node_a
            .ping("dev-d")
            .await
            .expect("dev-a pings dev-d across merged clusters");

        node_a.shutdown().await;
        node_b.shutdown().await;
        node_c.shutdown().await;
        node_d.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
        let _ = std::fs::remove_dir_all(&paths_c.root);
        let _ = std::fs::remove_dir_all(&paths_d.root);
    }
}
