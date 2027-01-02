//! Authenticated Local IPC server (127.0.0.1 HTTP/WS + Unix Domain Socket / Windows Named Pipe).

use crate::types::{
    BenchReq, ErrorBody, IpcEvent, JoinReq, PairReq, PairResp, PeerView, PruneReq, SelfInfo,
    StreamOpenNotice,
};
use anyhow::{Context, Result};
use axum::body::Bytes;
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use koyuki_core::{KoyukiNode, PeerByteStream};
use serde::Deserialize;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tracing::{debug, info, warn};

#[derive(Clone)]
struct AppState {
    node: KoyukiNode,
    token: String,
    ipc_addr: String,
}

#[derive(Debug, Default, Deserialize)]
struct TokenQuery {
    token: Option<String>,
    channels: Option<String>,
    meta_b64: Option<String>,
}

/// Handle to a running Local IPC server.
pub struct IpcServerHandle {
    pub local_addr: SocketAddr,
    pub unix_socket: Option<PathBuf>,
    pub named_pipe: Option<String>,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
}

impl IpcServerHandle {
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(ref sock) = self.unix_socket {
            let _ = std::fs::remove_file(sock);
        }
    }
}

/// Build the Axum router for Koyuki Local IPC.
pub fn build_router(node: KoyukiNode, token: String, ipc_addr: String) -> Router {
    let state = Arc::new(AppState {
        node,
        token,
        ipc_addr,
    });
    Router::new()
        .route("/v1/self", get(get_self))
        .route("/v1/peers", get(get_peers))
        .route("/v1/pair", post(post_pair))
        .route("/v1/join", post(post_join))
        .route("/v1/peers/prune", post(post_prune))
        .route("/v1/peers/{peer}", delete(delete_peer))
        .route("/v1/peers/{peer}/ping", post(post_ping))
        .route("/v1/peers/{peer}/bench", post(post_bench))
        .route("/v1/peers/{peer}/channels/{channel}/msg", post(post_msg))
        .route("/v1/events", get(ws_events))
        .route("/v1/peers/{peer}/channels/{channel}/stream", get(ws_open_stream))
        .route("/v1/channels/{channel}/accept", get(ws_accept_stream))
        .with_state(state)
}

/// Start the Local IPC server on `bind_addr` (e.g. `127.0.0.1:7331`) and optionally a Unix Domain Socket.
pub async fn start_ipc_server(
    node: KoyukiNode,
    token: String,
    bind_addr: &str,
    unix_socket_path: Option<PathBuf>,
) -> Result<IpcServerHandle> {
    let tcp_listener = TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("failed to bind local IPC on {bind_addr}"))?;
    let local_addr = tcp_listener.local_addr()?;
    let router = build_router(node, token, local_addr.to_string());

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);

    let tcp_router = router.clone();
    tokio::spawn(async move {
        let server = axum::serve(tcp_listener, tcp_router).with_graceful_shutdown(async move {
            let _ = shutdown_rx.changed().await;
        });
        if let Err(err) = server.await {
            warn!("local TCP IPC server stopped: {err}");
        }
    });

    #[cfg(unix)]
    let bound_unix = if let Some(sock_path) = unix_socket_path {
        if let Some(parent) = sock_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if sock_path.exists() {
            let _ = std::fs::remove_file(&sock_path);
        }
        match tokio::net::UnixListener::bind(&sock_path) {
            Ok(uds_listener) => {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
                let mut uds_shutdown = shutdown_tx.subscribe();
                let uds_router = router;
                let path_log = sock_path.clone();
                tokio::spawn(async move {
                    let server =
                        axum::serve(uds_listener, uds_router).with_graceful_shutdown(async move {
                            let _ = uds_shutdown.changed().await;
                        });
                    if let Err(err) = server.await {
                        warn!(path = %path_log.display(), "local UDS IPC server stopped: {err}");
                    }
                });
                info!(socket = %sock_path.display(), "local Unix socket IPC listening");
                Some(sock_path)
            }
            Err(err) => {
                warn!(path = %sock_path.display(), "failed to bind Unix socket IPC: {err}");
                None
            }
        }
    } else {
        None
    };

    #[cfg(not(unix))]
    let bound_unix = {
        let _ = &unix_socket_path;
        None
    };

    #[cfg(windows)]
    let bound_pipe = if unix_socket_path.is_some() {
        let pipe_name = r"\\.\pipe\koyukid".to_string();
        match win_pipe::NamedPipeListener::bind(pipe_name.clone()) {
            Ok(pipe_listener) => {
                let mut pipe_shutdown = shutdown_tx.subscribe();
                let pipe_router = router;
                let pipe_log = pipe_name.clone();
                tokio::spawn(async move {
                    let server = axum::serve(pipe_listener, pipe_router).with_graceful_shutdown(
                        async move {
                            let _ = pipe_shutdown.changed().await;
                        },
                    );
                    if let Err(err) = server.await {
                        warn!(pipe = %pipe_log, "local Named Pipe IPC server stopped: {err}");
                    }
                });
                info!(pipe = %pipe_name, "local Windows Named Pipe IPC listening");
                Some(pipe_name)
            }
            Err(err) => {
                warn!(pipe = %pipe_name, "failed to bind Windows Named Pipe IPC: {err}");
                None
            }
        }
    } else {
        None
    };

    #[cfg(not(windows))]
    let bound_pipe: Option<String> = None;

    info!(addr = %local_addr, "local HTTP/WS IPC listening");
    Ok(IpcServerHandle {
        local_addr,
        unix_socket: bound_unix,
        named_pipe: bound_pipe,
        shutdown_tx,
    })
}

#[cfg(windows)]
pub(crate) mod win_pipe {
    use axum::serve::Listener;
    use std::io;
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    /// `axum::serve::Listener` backed by a local-only Windows Named Pipe (`reject_remote_clients`).
    pub struct NamedPipeListener {
        pipe_name: String,
        current: NamedPipeServer,
    }

    impl NamedPipeListener {
        pub fn bind(pipe_name: String) -> io::Result<Self> {
            let current = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&pipe_name)?;
            Ok(Self { pipe_name, current })
        }
    }

    impl Listener for NamedPipeListener {
        type Io = NamedPipeServer;
        type Addr = ();

        async fn accept(&mut self) -> (Self::Io, Self::Addr) {
            loop {
                match self.current.connect().await {
                    Ok(()) => {
                        let next = loop {
                            match ServerOptions::new()
                                .reject_remote_clients(true)
                                .create(&self.pipe_name)
                            {
                                Ok(s) => break s,
                                Err(_) => {
                                    tokio::time::sleep(std::time::Duration::from_millis(50)).await
                                }
                            }
                        };
                        let connected = std::mem::replace(&mut self.current, next);
                        return (connected, ());
                    }
                    Err(_) => {
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                }
            }
        }

        fn local_addr(&self) -> io::Result<Self::Addr> {
            Ok(())
        }
    }
}

fn check_auth(headers: &HeaderMap, query: &TokenQuery, expected: &str) -> Result<(), Response> {
    let header_token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));
    let candidate = header_token.or(query.token.as_deref());
    match candidate {
        Some(tok) if constant_time_eq(tok, expected) => Ok(()),
        _ => Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "missing or invalid local IPC bearer token".into(),
            }),
        )
            .into_response()),
    }
}

fn err_response(status: StatusCode, err: impl std::fmt::Display) -> Response {
    (
        status,
        Json(ErrorBody {
            error: err.to_string(),
        }),
    )
        .into_response()
}

async fn get_self(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    let addr = state.node.endpoint_addr();
    let info = SelfInfo {
        meta: state.node.device_meta(),
        relay_url: addr.relay_urls().next().map(|u| u.to_string()),
        direct_addrs: addr.ip_addrs().map(|a| a.to_string()).collect(),
        trusted_peers: state.node.peers().trusted_peers().len(),
        ipc_addr: state.ipc_addr.clone(),
    };
    Json(info).into_response()
}

async fn get_peers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    let peers: Vec<PeerView> = state
        .node
        .peers()
        .list()
        .into_iter()
        .map(|record| {
            let presence = state.node.peer_presence(&record.node_id);
            PeerView { record, presence }
        })
        .collect();
    Json(peers).into_response()
}

async fn post_pair(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(req): Json<PairReq>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    match state
        .node
        .create_pair_ticket_for(req.ttl_secs, req.for_node_id.clone())
    {
        Ok((ticket, _rx)) => Json(PairResp {
            ticket,
            expires_in_secs: req.ttl_secs,
            for_node_id: req.for_node_id,
        })
        .into_response(),
        Err(err) => err_response(StatusCode::INTERNAL_SERVER_ERROR, err),
    }
}

async fn post_join(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(req): Json<JoinReq>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    match state
        .node
        .join_with_ticket_from(&req.ticket, req.expected_node_id.as_deref())
        .await
    {
        Ok(peer) => Json(peer).into_response(),
        Err(err) => err_response(StatusCode::BAD_REQUEST, err),
    }
}

async fn delete_peer(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    AxumPath(peer): AxumPath<String>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    match state.node.revoke_and_broadcast(&peer).await {
        Ok(rec) => Json(rec).into_response(),
        Err(err) => err_response(StatusCode::NOT_FOUND, err),
    }
}

async fn post_prune(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    body: Bytes,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    let req: PruneReq = if body.is_empty() {
        PruneReq::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(err) => return err_response(StatusCode::BAD_REQUEST, err),
        }
    };
    match state.node.peers().prune_revoked(req.peer.as_deref()) {
        Ok(removed) => Json(removed).into_response(),
        Err(err) => err_response(StatusCode::BAD_REQUEST, err),
    }
}

async fn post_ping(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    AxumPath(peer): AxumPath<String>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    match state.node.ping(&peer).await {
        Ok(rep) => Json(rep).into_response(),
        Err(err) => err_response(StatusCode::BAD_GATEWAY, err),
    }
}

async fn post_bench(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    AxumPath(peer): AxumPath<String>,
    Json(req): Json<BenchReq>,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    match state.node.bench(&peer, req.bytes).await {
        Ok(rep) => Json(rep).into_response(),
        Err(err) => err_response(StatusCode::BAD_GATEWAY, err),
    }
}

async fn post_msg(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    AxumPath((peer, channel)): AxumPath<(String, String)>,
    body: Bytes,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    match state.node.send_message(&peer, &channel, body.to_vec()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => err_response(StatusCode::BAD_GATEWAY, err),
    }
}

async fn ws_events(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    let filter: Option<HashSet<String>> = query.channels.map(|raw| {
        raw.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "*")
            .collect()
    });
    let filter = filter.filter(|set| !set.is_empty());

    ws.on_upgrade(move |socket| handle_events_ws(state.node.clone(), filter, socket))
}

async fn handle_events_ws(
    node: KoyukiNode,
    channel_filter: Option<HashSet<String>>,
    mut socket: WebSocket,
) {
    let mut msg_rx = node.subscribe_messages();
    let mut pres_rx = node.subscribe_presence();

    loop {
        tokio::select! {
            Ok(msg) = msg_rx.recv() => {
                if let Some(ref f) = channel_filter && !f.contains(&msg.channel) {
                    continue;
                }
                let text = std::str::from_utf8(&msg.payload).ok().map(|s| s.to_string());
                let ev = IpcEvent::Message {
                    from_node_id: msg.from_node_id,
                    from_name: msg.from_name,
                    channel: msg.channel,
                    payload_b64: STANDARD.encode(&msg.payload),
                    text,
                };
                if let Ok(json) = serde_json::to_string(&ev)
                    && socket.send(WsMessage::Text(json.into())).await.is_err()
                {
                    break;
                }
            }
            Ok(pres) = pres_rx.recv() => {
                let ev = IpcEvent::Presence(pres);
                if let Ok(json) = serde_json::to_string(&ev)
                    && socket.send(WsMessage::Text(json.into())).await.is_err()
                {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(WsMessage::Close(_))) | None => break,
                    Some(Ok(WsMessage::Ping(p))) => {
                        let _ = socket.send(WsMessage::Pong(p)).await;
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn ws_open_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    AxumPath((peer, channel)): AxumPath<(String, String)>,
    ws: WebSocketUpgrade,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    let meta = match query.meta_b64 {
        Some(ref b64) => match STANDARD.decode(b64) {
            Ok(m) => m,
            Err(err) => return err_response(StatusCode::BAD_REQUEST, err),
        },
        None => Vec::new(),
    };

    ws.on_upgrade(move |socket| async move {
        match state.node.open_byte_stream(&peer, &channel, meta).await {
            Ok(stream) => bridge_ws_and_quic(socket, stream).await,
            Err(err) => {
                debug!("failed to open QUIC byte stream for IPC WS: {err:#}");
            }
        }
    })
}

async fn ws_accept_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    AxumPath(channel): AxumPath<String>,
    ws: WebSocketUpgrade,
) -> Response {
    if let Err(r) = check_auth(&headers, &query, &state.token) {
        return r;
    }
    // Released when dropped, without touching a newer accept on the same channel. It is held
    // while bridging so that streams arriving meanwhile wait for the consumer's next accept.
    let mut registration = match state.node.register_stream_channel(&channel) {
        Ok(registration) => registration,
        Err(err) => return err_response(StatusCode::BAD_REQUEST, err),
    };
    ws.on_upgrade(move |mut socket| async move {
        // Wait for one incoming QUIC ByteStream on this channel, notify consumer, then bridge it.
        tokio::select! {
            Some(stream) = registration.recv() => {
                let notice = StreamOpenNotice {
                    event: "stream_open".into(),
                    from_node_id: stream.remote_node_id.clone(),
                    from_name: stream.remote_name.clone(),
                    channel: stream.channel.clone(),
                    meta_b64: STANDARD.encode(&stream.meta),
                };
                if let Ok(json) = serde_json::to_string(&notice)
                    && socket.send(WsMessage::Text(json.into())).await.is_ok()
                {
                    bridge_ws_and_quic(socket, stream).await;
                }
            }
            _ = socket.recv() => {}
        }
    })
}

async fn bridge_ws_and_quic(socket: WebSocket, stream: PeerByteStream) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let PeerByteStream {
        mut send, mut recv, ..
    } = stream;

    let quic_to_ws = tokio::spawn(async move {
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(Some(n)) = recv.read(&mut buf).await {
            if ws_tx
                .send(WsMessage::Binary(buf[..n].to_vec().into()))
                .await
                .is_err()
            {
                break;
            }
        }
        let _ = ws_tx.send(WsMessage::Close(None)).await;
    });

    let ws_to_quic = tokio::spawn(async move {
        while let Some(Ok(msg)) = ws_rx.next().await {
            match msg {
                WsMessage::Binary(bytes) => {
                    if send.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
                WsMessage::Text(txt) => {
                    if send.write_all(txt.as_bytes()).await.is_err() {
                        break;
                    }
                }
                WsMessage::Close(_) => break,
                _ => {}
            }
        }
        let _ = send.finish();
    });

    let _ = tokio::join!(quic_to_ws, ws_to_quic);
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
