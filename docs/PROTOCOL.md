# Koyuki Core Protocol & Local IPC Specification (`v0.2`)

Dokumen ini mendefinisikan protokol jaringan P2P (**QUIC / `iroh`**) dan **Local IPC API** milik `koyukid` sehingga repo konsumen mana pun (Rust, Go, QML, C++, TypeScript, Python, Kotlin) dapat terhubung dengan mudah.

---

## 1. P2P Wire Protocol (Antar Device)

### ALPN
- `/koyuki/v1` — sesi operasional antar peer yang `status == "trusted"` di `peers.json`. Koneksi dari `NodeId` tak dikenal langsung ditutup dengan kode error `403`.
- `/koyuki/pair/1` — sesi khusus pendaftaran device baru selama jendela `pair` aktif (default 120 detik, sekali pakai).

### Stream Framing (`/koyuki/v1`)
Setiap bi-directional QUIC stream diawali header:

```text
+------------+---------+--------------+------------------+------------------+---------------+
| version:u8 | kind:u8 | chan_len:u16 | channel (UTF-8)  | payload_len:u32  | payload bytes |
+------------+---------+--------------+------------------+------------------+---------------+
```

| `kind` | Nama | Perilaku |
| :---: | :--- | :--- |
| `1` | `Message` | Pesan terstruktur / event (maks `4 MiB`), dibalas `ok`. |
| `2` | `ByteStream` | `payload` berisi metadata opsional; sisa stream QUIC mengalir raw bytes bi-directional tanpa buffering RAM. |
| `3` | `Ping` | Dibalas JSON `PongPayload` untuk mengukur RTT & jalur (`lan` / `direct_p2p` / `relay`). |
| `4` | `Bench` | Mengalirkan byte mentah sampai EOF, dibalas JSON `BenchResult`. |
| `5` | `RosterSync` | Gossip `Vec<PeerRecord>` untuk sinkronisasi device baru & tombstone revokasi. |

### Konvensi Namespace Channel
- `koyuki.core.*` — dicadangkan untuk internal `koyukid`.
- `koyuki.sys` — info storage, CPU, RAM, GPU, baterai.
- `koyuki.fs` — browse/upload/download file lintas device.
- `koyuki.photo` — galeri foto & streaming thumbnail WebP.
- `koyuki.clip` — sinkronisasi clipboard.
- `koyuki.app` — daftar & launch aplikasi / notifikasi.
- `koyuki.shell`, `koyuki.study`, `koyuki.watch`, `koyuki.play`, `koyuki.pet` — kanal satelit ekosistem Koyuki.

---

## 2. Local IPC API (Untuk App Lokal di Device yang Sama)

Saat `koyukid` berjalan, ia membuka:
- **HTTP/WebSocket lokal:** `http://127.0.0.1:7331` (bisa diubah via `ipc_addr` di `config.toml`).
- **Unix Domain Socket (Linux/macOS):** `$XDG_RUNTIME_DIR/koyukid.sock` (`chmod 0600`).

### Autentikasi
Setiap request wajib menyertakan bearer token lokal yang disimpan di `~/.config/koyuki/ipc.token` (Linux) atau `%APPDATA%\koyuki\ipc.token` (Windows):
- HTTP Header: `Authorization: Bearer <token>`
- WebSocket Query (untuk client QML/browser): `?token=<token>`

### Daftar Endpoint

| Method | Path | Deskripsi |
| :--- | :--- | :--- |
| `GET` | `/v1/self` | Metadata node lokal, relay, direct addrs, jumlah peer |
| `GET` | `/v1/peers` | Daftar semua peer + live `PeerPresence` (`online`/`offline`, `path`, `rtt_ms`) |
| `POST` | `/v1/pair` | Body `{"ttl_secs": 120}` (opsional `"for_node_id"`: hanya device itu yang bisa memakai tiketnya) → kembalikan `{"ticket": "koyuki1:...", "expires_in_secs": 120}` |
| `POST` | `/v1/join` | Body `{"ticket": "koyuki1:..."}` (opsional `"expected_node_id"`: tolak tiket dari device lain) → gabungkan device ke ekosistem |
| `DELETE` | `/v1/peers/{peer}` | Cabut akses peer & sebarkan tombstone |
| `POST` | `/v1/peers/{peer}/ping` | Ping peer secara P2P |
| `POST` | `/v1/peers/{peer}/bench` | Body `{"bytes": 10485760}` → benchmark throughput |
| `POST` | `/v1/peers/{peer}/channels/{channel}/msg` | Body raw bytes → kirim `StreamKind::Message` |
| `WS` | `/v1/events?token=<tok>&channels=koyuki.clip,koyuki.shell` | Stream JSON real-time event `presence` & `message` |
| `WS` | `/v1/peers/{peer}/channels/{channel}/stream?token=<tok>&meta_b64=...` | Bridge bi-directional binary WebSocket ↔ QUIC `ByteStream` |
| `WS` | `/v1/channels/{channel}/accept?token=<tok>` | Terima incoming QUIC `ByteStream` pada `channel` sebagai binary WebSocket |

### Contoh Pemakaian Cepat (`curl`)

```bash
TOKEN=$(cat ~/.config/koyuki/ipc.token)

# Cek status daemon & live peers
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7331/v1/self
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7331/v1/peers

# Kirim pesan ke channel koyuki.clip di PC Windows
curl -X POST -H "Authorization: Bearer $TOKEN" \
  --data-binary "https://github.com/deriana/koyuki" \
  http://127.0.0.1:7331/v1/peers/pc-win/channels/koyuki.clip/msg
```
