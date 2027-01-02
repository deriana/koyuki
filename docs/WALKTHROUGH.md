# Koyuki Core — Code-Level Walkthrough (`d:\coding\koyuki`)

Panduan ini dibuat supaya kamu bukan cuma paham alur besarnya, tapi benar-benar bisa membaca dan mengikuti **kode Rust-nya** (termasuk file panjang seperti `node.rs`, `server.rs`, `client.rs`, `main.rs`, dan `lib.rs`).

---

## 1. Gambaran Besar (3 Tugas `koyuki`)

`koyuki` adalah **mesin kurir P2P pribadi antar-perangkat** (tanpa VPN, aman bareng NetBird):
1. **Identitas & Allowlist (`storage.rs`)**: KTP digital Ed25519 (`identity.key`) + daftar peer terpercaya (`peers.json`). Device asing langsung ditolak kode `403`.
2. **Jaringan QUIC P2P (`node.rs`)**: Pakai `iroh` — otomatis pilih jalur tercepat (**LAN → Direct P2P → Encrypted Relay**), lalu multiplex pesan (`Message`) dan stream data besar (`ByteStream`) di 1 koneksi.
3. **Pintu untuk App Lain (`server.rs`, `client.rs`, `koyuki-ffi`)**: Membuka Local IPC (`127.0.0.1:7331` + Unix Socket + Windows Named Pipe) untuk desktop (`koyukibridge`, `koyukishell`, dll.) dan UniFFI untuk Android (`koyukimobile`).

---

## 2. Peta Kode Per File (Baca Bagian Ini Saat Membuka File Besar)

### A. `crates/koyuki-proto/src/lib.rs` (~370 baris) — Format Paket & Tiket
- **L1–53**: Konstanta (`ALPN_MAIN = "/koyuki/v1"`, `ALPN_PAIR = "/koyuki/pair/1"`, `MAX_MESSAGE_BYTES = 4 MiB`, prefix `"koyuki1:"`), `ProtoError`, `now_unix()`.
- **L55–134**: Data identitas: `DeviceOs`, `DeviceMeta`, `PeerStatus` (`Trusted` / `Revoked`), `PeerRecord`.
- **L136–197**: Pairing: `PairingTicket` (`encode`/`decode`/`is_expired`), `PairRequest`, `PairResponse` (membawa `roster: Vec<PeerRecord>`).
- **L199–302**: `StreamKind` (`Message=1`, `ByteStream=2`, `Ping=3`, `Bench=4`, `RosterSync=5`), `validate_channel()`, dan `Frame` (`encode`/`decode`) dengan layout biner:
  `[1B version][1B StreamKind][2B chan_len][channel UTF-8][4B payload_len][payload]`.
- **L304–318**: `PongPayload` & `BenchResult`.

### B. `crates/koyuki-core/src/storage.rs` (~415 baris) — File Lokal & `PeerStore`
- **L15–116**: `KoyukiPaths` — menentukan lokasi `config.toml`, `identity.key`, `peers.json`, `ipc.token`, dan `koyukid.sock` (`$XDG_RUNTIME_DIR` jika tanpa `KOYUKI_HOME`).
- **L118–227**: `NodeConfig` (TOML) & `LocalIdentity` (`SecretKey` + `NodeConfig`, method `init`, `load`, `node_id`, `device_meta`).
- **L229–351**: `PeerStore` (`Arc<RwLock<PeerRegistryFile>>`) — thread-safe allowlist:
  - `upsert_trusted`, `revoke` (naikkan `updated_at_unix` secara monotonik), `is_trusted`, `resolve`.
  - `merge_roster`: gabungkan roster berdasarkan timestamp terbaru; **jika timestamp seri, `Revoked` selalu menang** supaya device yang dicabut tidak bisa hidup lagi.
- **L353–415**: `find_peer_key` (cari exact NodeId → nama case-insensitive → prefix NodeId unik) dan `write_atomic` (tulis `.tmp` → chmod `0600` di Unix untuk secret → `fs::rename`).

### C. `crates/koyuki-core/src/node.rs` (~930 baris) — Otak Jaringan P2P (File Terbesar)
- **L25–96**: Struct publik (`IncomingMessage`, `PeerPresence`, `PeerByteStream`, `PingReport`, `BenchReport`) & internal `PairingWindow`.
- **L98–170**: `KoyukiNode` + `start` / `start_local_only` / `start_with_builder` (bangun `iroh::Endpoint`, pasang ALPN, buat `broadcast` channel, jalankan `spawn_accept_loop`).
- **L172–245**: `spawn_presence_loop` (ping berkala tiap peer, timeout 8 detik; HP dan peer yang tidak menjawab di-ping lebih jarang, `set_presence_interval` mengubah jedanya supaya HP hemat baterai saat di background) & getter/subscriber (`subscribe_messages`, `subscribe_presence`, `peer_presence`).
- **L247–291**: ByteStream API: `register_stream_channel` (mengembalikan `StreamChannel`, lepas otomatis saat di-drop), `open_byte_stream`.
- **L293–388**: Pairing API: `create_pair_ticket` (window sekali pakai) & `join_with_ticket`; varian `_for` / `_from` mengikat tiket ke satu device.
- **L390–500**: Outbound `/koyuki/v1`: `connect_trusted`, `ping`, `bench` (kirim chunk 64 KiB tanpa tahan seluruh payload di RAM), `send_message`, `revoke_and_broadcast`.
- **L501–584**: Update status (`record_online`, `mark_offline`), `broadcast_roster` (gossip paralel ke semua trusted peers), dan `shutdown`.
- **L586–653**: Inbound acceptor: `spawn_accept_loop` → `handle_incoming` (routing ALPN + cek allowlist `is_trusted` sebelum baca stream).
- **L655–736**: `handle_pair_connection` (anti-spoof `req.joiner.node_id == remote_id`, cek secret constant-time, konsumsi window via `guard.take()`, simpan peer, kirim roster, spawn `broadcast_roster`).
- **L738–856**: `handle_stream` (baca header frame dari `RecvStream` lalu dispatch 5 cabang `StreamKind`).
- **L859–929**: Helper jalur (`describe_connection_path`: `relay`/`lan`/`direct_p2p`, `is_private_or_loopback` termasuk CGNAT `100.64.0.0/10` untuk NetBird, `constant_time_eq`).

### C2. `crates/koyuki-core/src/streams.rs` - Antrean `ByteStream` per Channel
- `StreamRegistry`: tiap channel punya satu antrean stream. Pendaftar terbaru yang menerima, dan dia mewarisi stream yang belum sempat diambil.
- `StreamChannel`: tanda terima pendaftaran. Saat di-drop, channel ditahan 5 detik supaya app sempat `accept` lagi; kalau tidak ada yang datang, stream yang menunggu ditutup.

### D. `crates/koyuki-ipc/src/server.rs` (~598 baris) — Server Pintu Lokal (`koyukid`)
- **L26–77**: `AppState`, `IpcServerHandle`, dan `build_router` (12 route Axum `/v1/...`, termasuk `POST /v1/peers/prune`).
- **L79–186**: `start_ipc_server` — bind `TcpListener` (`127.0.0.1:7331`) + `UnixListener` (`0600` di Unix) atau `win_pipe::NamedPipeListener` (`\\.\pipe\koyukid`, `reject_remote_clients(true)` di Windows).
- **L188–244**: `win_pipe::NamedPipeListener` — adaptor Windows Named Pipe ke trait `axum::serve::Listener`.
- **L246–403**: `check_auth` (Bearer token / `?token=` constant-time) + 8 REST handlers (`get_self` s/d `post_msg`).
- **L405–468**: `ws_events` & `handle_events_ws` — `tokio::select!` mendorong `IpcEvent::Message` & `IpcEvent::Presence` ke client WebSocket.
- **L470–598**: `ws_open_stream`, `ws_accept_stream`, dan `bridge_ws_and_quic` (pompa dua arah 64 KiB antara WebSocket binary ↔ QUIC `PeerByteStream`).

### E. `crates/koyuki-ipc/src/client.rs` (~386 baris) — SDK Rust untuk App Lokal
- **L27–93**: `LocalIo` enum (`Tcp`, `Unix`, `NamedPipe`) mengimplementasikan `AsyncRead + AsyncWrite` agar satu kode `hyper` HTTP/1.1 dan `tokio-tungstenite` WS jalan di ketiga transport.
- **L95–157**: `IpcClient` (`new`, `from_paths`, `from_unix_socket`, `from_named_pipe`).
- **L159–266**: `connect_local_io`, `send_request` (TCP pakai `reqwest`, UDS/Named Pipe pakai `hyper` HTTP/1.1), `request_json`, `connect_ws`.
- **L268–386**: Method siap pakai: `subscribe_events`, `open_stream`, `accept_stream`, plus `self_info`, `peers`, `pair`, `join`, `revoke`, `ping`, `bench`, `send_message`.

### F. `crates/koyuki-ffi/src/lib.rs` — Jembatan Android (UniFFI)
- **DTO & Event:** `uniffi::Record` (`FfiPeerRecord`, `FfiPeerPresence`, `FfiPingReport`, `FfiBenchReport`, `FfiIncomingMessage`) & callback trait `KoyukiEventListener`.
- **`FfiByteStream`:** memecah `PeerByteStream` lewat `into_parts()` (`SendStream`, `RecvStream`, dan `PeerStreamGuard` agar koneksi QUIC induk tetap hidup) dengan kunci `send` dan `recv` terpisah supaya baca dan tulis bisa jalan bersamaan, plus `cancel()` untuk membangunkan reader/writer dan menutup stream.
- **`KoyukiMobileNode`:** memegang internal Tokio `Runtime` (2 worker thread), `KoyukiNode`, `event_task`, dan cache `stream_channels` untuk `accept_byte_stream`. `accept_reply_stream` menerima satu balasan dengan batas waktu lalu melepas channel-nya; `network_changed` dipanggil Android tiap jaringan berganti.

### G. `crates/koyukid/src/main.rs` + `tray.rs` & `crates/koyuki-cli/src/main.rs`
- `koyukid/src/main.rs`: start `KoyukiNode` → `wait_online` → `start_ipc_server` → `spawn_presence_loop` → jalankan `tray::spawn_tray` (ikon System Tray Windows Win32 & Linux StatusNotifierItem untuk Hyprland/`koyukishell` + tooltip live + tombol *Prune Revoked Peers* & *Quit Koyuki*) → tunggu `Ctrl+C` / Quit → graceful shutdown.
- `koyuki-cli/src/main.rs`: subcommand `init`, `id`, `status`, `pair`, `join`, `peers`, `revoke`, `prune` (hapus peer `revoked`), `ping`, `bench`, `send`, `listen`, `doctor`, `backup`. Perintah operasional cek `try_daemon_client` dulu (lewat IPC); kalau `koyukid` mati, otomatis jatuh ke mode standalone sementara.

---

## 3. Kenapa Struct Penting Ini Dibentuk Seperti Ini?

| Simbol | Trik / Desain Penting di Kode |
|---|---|
| `KoyukiNode` | Murah di-`Clone` karena semua field-nya dibungkus `Arc` atau handle `iroh::Endpoint`. Itu sebabnya bisa dikirim bebas ke banyak `tokio::spawn`. |
| `PeerByteStream` | Menyimpan field privat `_conn: Connection` supaya koneksi QUIC induk tidak otomatis tertutup selama `send`/`recv` masih dipakai. |
| `PeerStore` | Pakai `Arc<RwLock<...>>` + `write_atomic` (`.tmp` → `rename`) agar `peers.json` tidak pernah rusak setengah tulis saat crash. |
| `LocalIo` | Membungkus `TcpStream`, `UnixStream`, dan `NamedPipeClient` dalam 1 enum agar `hyper` dan `tokio-tungstenite` tidak perlu ditulis 3 kali. |
| `FfiByteStream` | Kotlin tidak punya async runtime Tokio, jadi setiap method FFI memanggil `self.handle.block_on(...)` ke runtime milik `KoyukiMobileNode`. |

---

## 4. Trace Kode 4 Alur Utama (Ikuti Fungsi Demi Fungsi)

### 1) Startup `koyukid`
`koyukid::main` → `KoyukiNode::start` → `start_with_builder` (bind `iroh::Endpoint` + `ALPN_MAIN` & `ALPN_PAIR`) → `spawn_accept_loop` → `wait_online` → `start_ipc_server` (TCP + UDS/Named Pipe) → `spawn_presence_loop`.

### 2) Pairing + Auto-Sync Mesh Penuh (termasuk Peer Offline)
1. Inviter: `create_pair_ticket(ttl)` → buat secret 32-byte sekali pakai (`1 ticket = 1 device`) → simpan `PairingState::Active` di `self.pairing` → encode `PairingTicket` (`koyuki1:...`).
2. Joiner: `join_with_ticket` → `endpoint.connect(..., ALPN_PAIR)` → kirim JSON `PairRequest { roster }` (roster dua arah).
3. Inviter: `handle_incoming` (alpn `ALPN_PAIR`) → `handle_pair_connection` → cek `req.joiner.node_id == remote_id` & `constant_time_eq` → konsumsi window (`PairingState::Active` → `Consumed`) → `peers.upsert_trusted` + merge `req.roster` → kirim `PairResponse { roster }` → `broadcast_roster_except` (`StreamKind::RosterSync`) ke semua trusted peer lain.
4. Joiner & peer lain: panggil `peers.merge_roster(...)`, langsung probe peer baru, dan teruskan update ke peer lain. Jika ada peer yang sempat **offline** saat pairing, begitu peer tersebut kembali online dan terhubung ke salah satu device di mesh, anti-entropy `RosterSync` otomatis menyamakan daftar peer secara dua arah tanpa perlu pairing ulang.

### 3) Kirim Pesan & Terima Real-Time di App Lokal (`WS /v1/events`)
1. Pengirim: `IpcClient::send_message` → `POST /v1/peers/{peer}/channels/{ch}/msg` → `node.send_message` → `connect_trusted` (`ALPN_MAIN`) → tulis `Frame { kind: Message, ... }` → tunggu balasan `b"ok"`.
2. Penerima P2P: `handle_incoming` (cek `peers.is_trusted`, tolak `403` jika asing) → `handle_stream` → cabang `StreamKind::Message` → `self.incoming_tx.send(IncomingMessage)`.
3. Penerima Local IPC: `ws_events` → `handle_events_ws` (`tokio::select!` pada `msg_rx` & `pres_rx`) → filter `?channels=` → kirim JSON `IpcEvent::Message` ke `koyukibridge` / consumer.

### 4) Transfer Data Besar (`ByteStream`: QUIC ↔ WebSocket)
1. Penerima lokal: `IpcClient::accept_stream("koyuki.fs")` → `ws_accept_stream` → `node.register_stream_channel("koyuki.fs")` (daftar di `StreamRegistry`).
2. Pengirim lokal: `IpcClient::open_stream("pc-win", "koyuki.fs", meta)` → `ws_open_stream` → `node.open_byte_stream` → tulis `Frame { kind: ByteStream, payload: meta }` **tanpa** `finish()`.
3. Penerima P2P: `handle_stream` cabang `StreamKind::ByteStream` → masukkan `PeerByteStream` ke antrean channel `koyuki.fs`.
4. `ws_accept_stream` mengirim 1 frame JSON `StreamOpenNotice`, lalu kedua sisi memanggil `bridge_ws_and_quic` (2 task paralel buffer 64 KiB: `quic_to_ws` & `ws_to_quic`). Setelah selesai, `StreamChannel` di-drop dan hanya menghapus pendaftarannya sendiri, jadi `accept` baru di channel yang sama tetap aman. Stream yang datang di sela dua `accept` menunggu di antrean.

---

## 5. Status Saat Ini
- **Core engine:** Siap (`v0.3`), `cargo test --workspace` lulus bersih (11 test), `IpcClient` mendukung TCP + Unix Socket + Windows Named Pipe, `koyuki-ffi` mendukung `bench` + `FfiByteStream`, dan paket binary Windows tersedia di `d:\coding\dist\koyuki-windows-x86_64.zip`.
- **Belum dilakukan:** `git push` ke GitHub (untuk memicu build Linux & Android APK di GitHub Actions), `koyuki update`, dan uji lapangan nyata antar 3 device.
