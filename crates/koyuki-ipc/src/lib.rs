//! Local IPC server & typed client SDK for the Koyuki P2P daemon (`koyukid`).

pub mod client;
pub mod server;
pub mod types;

pub use client::IpcClient;
pub use server::{IpcServerHandle, build_router, start_ipc_server};
pub use types::{
    BenchReq, ErrorBody, IpcEvent, JoinReq, PairReq, PairResp, PeerView, PruneReq, SelfInfo,
    StreamOpenNotice,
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
        let id_a = self_a.meta.node_id.clone();
        let id_b = client_b.self_info().await.expect("self b").meta.node_id;
        let pair_resp = client_a.pair_for(60, &id_b).await.expect("pair a");
        assert!(client_b.join_from(&pair_resp.ticket, &id_b).await.is_err());
        let joined = client_b
            .join_from(&pair_resp.ticket, &id_a)
            .await
            .expect("join b");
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

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_named_pipe_ipc_serves_authenticated_self() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::windows::named_pipe::ClientOptions;

        let paths = temp_paths("winpipe");
        LocalIdentity::init(&paths, Some("pc-pipe".into()), vec![], true).expect("init");
        let token = paths.load_or_create_ipc_token().expect("token");
        let node = KoyukiNode::start_local_only(&paths).await.expect("start");

        let pipe_name = format!(r"\\.\pipe\koyukid-test-{}", std::process::id());
        let listener = server::win_pipe::NamedPipeListener::bind(pipe_name.clone())
            .expect("bind named pipe");
        let router = build_router(node.clone(), token.clone(), "127.0.0.1:0".into());
        let (tx, mut rx) = tokio::sync::watch::channel(false);
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = rx.changed().await;
                })
                .await;
        });

        let mut client = ClientOptions::new().open(&pipe_name).expect("open pipe");
        let req = format!(
            "GET /v1/self HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
        );
        client.write_all(req.as_bytes()).await.expect("write");
        let mut buf = Vec::new();
        client.read_to_end(&mut buf).await.expect("read");
        let resp = String::from_utf8_lossy(&buf);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "unexpected resp: {resp}");
        assert!(resp.contains("pc-pipe"), "missing device name in resp: {resp}");

        let ipc_client = IpcClient::from_named_pipe(&pipe_name, &token);
        let self_info = ipc_client.self_info().await.expect("named pipe self_info");
        assert_eq!(self_info.meta.name, "pc-pipe");

        let _ = tx.send(true);
        let _ = srv.await;
        node.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_socket_ipc_serves_authenticated_self() {
        let paths = temp_paths("uds");
        LocalIdentity::init(&paths, Some("pc-uds".into()), vec![], true).expect("init");
        let token = paths.load_or_create_ipc_token().expect("token");
        let node = KoyukiNode::start_local_only(&paths).await.expect("start");
        let sock_path = paths.root.join("koyukid-test.sock");
        let srv = start_ipc_server(node.clone(), token.clone(), "127.0.0.1:0", Some(sock_path.clone()))
            .await
            .expect("ipc");

        let ipc_client = IpcClient::from_unix_socket(&sock_path, &token);
        let self_info = ipc_client.self_info().await.expect("uds self_info");
        assert_eq!(self_info.meta.name, "pc-uds");

        srv.shutdown();
        node.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[tokio::test]
    async fn ipc_ws_events_and_stream_e2e() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as WsMessage;

        let paths_a = temp_paths("ws-a");
        let paths_b = temp_paths("ws-b");
        LocalIdentity::init(&paths_a, Some("pc-ws".into()), vec![], true).expect("init a");
        LocalIdentity::init(&paths_b, Some("laptop-ws".into()), vec![], true).expect("init b");

        let tok_a = paths_a.load_or_create_ipc_token().expect("tok a");
        let tok_b = paths_b.load_or_create_ipc_token().expect("tok b");
        let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
        let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");

        let srv_a = start_ipc_server(node_a.clone(), tok_a.clone(), "127.0.0.1:0", None)
            .await
            .expect("ipc a");
        let srv_b = start_ipc_server(node_b.clone(), tok_b.clone(), "127.0.0.1:0", None)
            .await
            .expect("ipc b");

        let client_a = IpcClient::new(format!("http://{}", srv_a.local_addr), tok_a);
        let client_b = IpcClient::new(format!("http://{}", srv_b.local_addr), tok_b);

        let ticket = client_a.pair(60).await.expect("pair").ticket;
        client_b.join(&ticket).await.expect("join");

        // 1. Subscribe to events on A and send a message from B
        let mut events_a = client_a
            .subscribe_events(&["koyuki.clip"])
            .await
            .expect("subscribe");
        client_b
            .send_message("pc-ws", "koyuki.clip", b"ws-event-ok".to_vec())
            .await
            .expect("send");

        let mut got_msg = false;
        for _ in 0..10 {
            if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(3), events_a.recv()).await
                && let IpcEvent::Message { channel, text, .. } = ev
            {
                assert_eq!(channel, "koyuki.clip");
                assert_eq!(text.as_deref(), Some("ws-event-ok"));
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "expected IpcEvent::Message on WS /v1/events");

        // 2. Bi-directional ByteStream via accept_stream + open_stream
        let accept_task = tokio::spawn(async move {
            let (notice, mut ws) = client_a.accept_stream("koyuki.fs").await.expect("accept");
            assert_eq!(notice.channel, "koyuki.fs");
            assert_eq!(notice.from_name, "laptop-ws");
            while let Some(Ok(frame)) = ws.next().await {
                if let WsMessage::Binary(data) = frame {
                    ws.send(WsMessage::Binary(data)).await.expect("echo");
                    break;
                }
            }
        });

        // Give accept_stream a moment to register `koyuki.fs` on node_a
        tokio::time::sleep(Duration::from_millis(80)).await;
        let mut stream_b = client_b
            .open_stream("pc-ws", "koyuki.fs", b"hello.bin")
            .await
            .expect("open_stream");
        stream_b
            .send(WsMessage::Binary(b"stream-payload".to_vec().into()))
            .await
            .expect("send bin");
        let echoed = tokio::time::timeout(Duration::from_secs(3), stream_b.next())
            .await
            .expect("echo timeout")
            .expect("frame")
            .expect("ok");
        assert_eq!(echoed, WsMessage::Binary(b"stream-payload".to_vec().into()));
        accept_task.await.expect("accept task");

        srv_a.shutdown();
        srv_b.shutdown();
        node_a.shutdown().await;
        node_b.shutdown().await;
        let _ = std::fs::remove_dir_all(&paths_a.root);
        let _ = std::fs::remove_dir_all(&paths_b.root);
    }

    /// Node A (`pc-ws`) behind a local IPC server, paired with node B, which opens streams to it.
    struct StreamRig {
        paths: [KoyukiPaths; 2],
        node_a: KoyukiNode,
        node_b: KoyukiNode,
        srv_a: IpcServerHandle,
        client_a: IpcClient,
    }

    type AcceptTask = tokio::task::JoinHandle<anyhow::Result<(StreamOpenNotice, client::IpcWsStream)>>;

    impl StreamRig {
        async fn start(tag: &str) -> Self {
            let paths_a = temp_paths(&format!("{tag}-a"));
            let paths_b = temp_paths(&format!("{tag}-b"));
            LocalIdentity::init(&paths_a, Some("pc-ws".into()), vec![], true).expect("init a");
            LocalIdentity::init(&paths_b, Some("laptop-ws".into()), vec![], true).expect("init b");

            let tok_a = paths_a.load_or_create_ipc_token().expect("tok a");
            let node_a = KoyukiNode::start_local_only(&paths_a).await.expect("start a");
            let node_b = KoyukiNode::start_local_only(&paths_b).await.expect("start b");
            let srv_a = start_ipc_server(node_a.clone(), tok_a.clone(), "127.0.0.1:0", None)
                .await
                .expect("ipc a");
            let client_a = IpcClient::new(format!("http://{}", srv_a.local_addr), tok_a);

            let (ticket, _rx) = node_a.create_pair_ticket(60).expect("ticket");
            node_b.join_with_ticket(&ticket).await.expect("join");
            Self {
                paths: [paths_a, paths_b],
                node_a,
                node_b,
                srv_a,
                client_a,
            }
        }

        /// Start accepting on A and give the server a moment to register the channel.
        async fn accept(&self) -> AcceptTask {
            let client = self.client_a.clone();
            let task = tokio::spawn(async move { client.accept_stream("koyuki.fs").await });
            settle().await;
            task
        }

        async fn open(&self, meta: &str) -> koyuki_core::PeerByteStream {
            self.node_b
                .open_byte_stream("pc-ws", "koyuki.fs", meta.as_bytes().to_vec())
                .await
                .expect("open stream")
        }

        async fn stop(self) {
            self.srv_a.shutdown();
            self.node_a.shutdown().await;
            self.node_b.shutdown().await;
            for paths in &self.paths {
                let _ = std::fs::remove_dir_all(&paths.root);
            }
        }
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    /// Wait for an accept to yield its stream; returns the sender's meta and the live socket.
    async fn accepted(task: AcceptTask) -> (String, client::IpcWsStream) {
        use base64::Engine as _;
        let (notice, ws) = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("accept never received a stream")
            .expect("accept task")
            .expect("accept");
        let meta = base64::engine::general_purpose::STANDARD
            .decode(notice.meta_b64)
            .expect("meta base64");
        (String::from_utf8(meta).expect("meta utf8"), ws)
    }

    /// End a bridged stream from both sides and wait until the server has let go of it.
    async fn end_stream(mut out: koyuki_core::PeerByteStream, mut ws: client::IpcWsStream) {
        use futures_util::StreamExt;
        out.send.finish().expect("finish");
        ws.close(None).await.expect("close ws");
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(_)) = ws.next().await {}
        })
        .await
        .expect("stream did not end");
        settle().await;
    }

    /// A consumer may accept again while its previous stream is still bridged. When that
    /// previous stream ends, the newer accept must stay registered.
    #[tokio::test]
    async fn ending_old_stream_keeps_newer_accept_registered() {
        let rig = StreamRig::start("reaccept").await;

        let first_accept = rig.accept().await;
        let first_out = rig.open("first").await;
        let (meta, first_ws) = accepted(first_accept).await;
        assert_eq!(meta, "first");

        let second_accept = rig.accept().await;
        end_stream(first_out, first_ws).await;

        let _second_out = rig.open("second").await;
        let (meta, _second_ws) = accepted(second_accept).await;
        assert_eq!(meta, "second");

        rig.stop().await;
    }

    /// Streams that arrive while nobody is waiting, either during the previous stream or
    /// just after it, must go to the accepts that follow, in order.
    #[tokio::test]
    async fn streams_opened_between_accepts_reach_the_next_accepts() {
        let rig = StreamRig::start("between").await;

        let first_accept = rig.accept().await;
        let first_out = rig.open("first").await;
        let (_, first_ws) = accepted(first_accept).await;

        let _during_out = rig.open("during").await;
        settle().await;
        end_stream(first_out, first_ws).await;
        let _after_out = rig.open("after").await;
        settle().await;

        let (meta, _during_ws) = accepted(rig.accept().await).await;
        assert_eq!(meta, "during");
        let (meta, _after_ws) = accepted(rig.accept().await).await;
        assert_eq!(meta, "after");

        rig.stop().await;
    }
}
