# Handoff — Memulai `koyukibridge` di Atas `koyuki` Core

> **Status `koyuki` Core:** ✅ Selesai & terverifikasi lapangan di **PC Windows + Laptop Linux (Arch/Hyprland + NetBird) + HP Android (LAN WiFi & data 4G/5G non-VPN)**.

---

## 1. Kondisi Saat Ini (Baseline Terverifikasi)

| Repo | Lokasi Lokal | Commit HEAD | Status |
| :--- | :--- | :---: | :--- |
| **`koyuki`** | `d:\coding\koyuki` | `0343a94` | Live di Windows (`C:\koyuki`, headless Task Scheduler + Win32 System Tray) & Linux (SNI System Tray via `ksni`), 18/18 unit/e2e test lulus, `clippy -D warnings` bersih. |
| **`koyukimobile`** | `d:\coding\koyukimobile` | `ce30286` | APK permanen-signed (GitHub Secrets keystore + auto `versionCode`), tombol **Hapus Peer Revoked**, terverifikasi LAN + data 4G/5G. |
| **6 Repo Satelit Lain** | `d:\coding\koyuki*` | Semua ada | Masing-masing sudah punya `docs/WALKTHROUGH.md` tingkat kode. |

---

## 2. Kontrak Integrasi `koyukibridge` ↔ `koyuki` Core

**Aturan Keras:** `koyukibridge` **TIDAK** boleh membangun networking P2P/VPN sendiri. Semua komunikasi antar-device menumpang daemon `koyukid` lewat `koyuki-ipc`:

- **Local IPC Endpoints (`koyukid`):**
  - TCP HTTP/WS: `http://127.0.0.1:7331` (Bearer token di `ipc.token`)
  - Linux Unix Socket: `$XDG_RUNTIME_DIR/koyukid.sock` (`0600`)
  - Windows Named Pipe: `\\.\pipe\koyukid`
- **Rust SDK siap pakai (`crates/koyuki-ipc/src/client.rs`):**
  - `IpcClient::from_paths(&KoyukiPaths::detect()?)` / `from_unix_socket` / `from_named_pipe`
  - Control: `self_info()`, `peers()`, `ping(peer)`, `bench(peer, bytes)`, `pair(ttl)`, `join(ticket)`, `revoke(peer)`, `prune_revoked(peer)`
  - Pesan kecil (`<= 4 MiB`): `send_message(peer, channel, payload)` + `subscribe_events(&[channels]) -> mpsc::Receiver<IpcEvent>`
  - Transfer besar (file/foto/screenshot/stream): `open_stream(peer, channel, meta) -> IpcWsStream` & `accept_stream(channel) -> (StreamOpenNotice, IpcWsStream)`
- **Android FFI siap pakai (`crates/koyuki-ffi/src/lib.rs`):**
  - `send_message`, `KoyukiEventListener` (`on_message`/`on_presence`), `open_byte_stream`, `accept_byte_stream` (`FfiByteStream`: `read_chunk`, `write_chunk`, `finish`).

### Namespace Channel Resmi (`docs/ECOSYSTEM.md`)
- `koyuki.clip` — Universal Clipboard (teks/gambar), history, Auto-OTP
- `koyuki.fs` — Browse/upload/download file, Koyuki Drop
- `koyuki.photo` — Galeri foto, thumbnail WebP, LAN auto-backup
- `koyuki.remote` — Remote screenshot, live screen peek, virtual touchpad/keyboard, media keys
- `koyuki.app` — App list/launch, URL handoff, notif mirror, ring HP
- `koyuki.sys` — CPU, RAM, GPU, disk, baterai, WoL, power control

---

## 3. Scope Awal `koyukibridge` (`d:\coding\koyukibridge`)

- **Stack:** Rust (headless daemon 24/7 + opsional Web UI ringan), lintas platform **Windows (`x86_64`) + Linux (Arch/Hyprland Wayland)**, kompatibel dengan protokol pesan/stream di **`koyukimobile`**.
- **Target v0.1 (MVP):**
  1. Koneksi persisten + auto-reconnect ke `koyukid` via `IpcClient` (`subscribe_events` + `accept_stream`).
  2. **Universal Clipboard + Auto-OTP** (`koyuki.clip`, anti-loop echo).
  3. **Koyuki Drop & File/Photo Transfer** (`koyuki.fs` / `koyuki.photo` via `ByteStream`).
  4. **Remote Screenshot** (`koyuki.remote`).
- **Target v0.2:** Live Screen Peek, Virtual Touchpad/Media Remote, App Launcher, Notif Mirror, WoL, LAN Auto-Backup Foto HP → PC.

---

## 4. Aturan Kerja untuk Session Baru
1. **Skill `ponytail` wajib dibaca & diterapkan** (`.agents/skills/ponytail/SKILL.md`): perubahan sekecil mungkin yang tuntas, tanpa over-engineering, setiap logika non-trivial wajib punya test.
2. **Git Commit:** Commit atomik memakai Conventional Commits; **JANGAN** pernah menambahkan `Co-Authored-By:` atau `Generated with ...`.
3. **Dokumentasi:** Buat `AGENTS.md` + `docs/WALKTHROUGH.md` (bahasa santai tingkat kode) di repo `koyukibridge` agar mudah dipahami dan dirawat.
4. **Referensi Kode:** Baca `d:\coding\koyuki\docs\PROTOCOL.md`, `d:\coding\koyuki\docs\WALKTHROUGH.md`, dan `d:\coding\koyuki\docs\ECOSYSTEM.md` sebelum menulis kode.
