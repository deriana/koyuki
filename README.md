<img src="assets/logo/koyuki.svg" width="96" alt="Koyuki">

# Koyuki (`koyuki`)

**Core P2P Networking & Multi-Device Mesh Engine** untuk **Koyuki Ecosystem** — ditulis dalam **Rust** (`tokio`, `iroh`, `uniffi`).

Menghubungkan **PC Windows**, **Laptop Linux (Arch/Hyprland)**, **HP Android**, dan perangkat baru lainnya secara **peer-to-peer murni di level aplikasi (bukan VPN)** — aman berdampingan dengan VPN kerja (**NetBird**) dan tidak memakai slot VPN Android.

[![License: MIT](https://img.shields.io/badge/License-MIT-5b78b8.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024-22303f.svg)](https://www.rust-lang.org/)
[![Transport](https://img.shields.io/badge/Transport-iroh%20QUIC%20P2P-a9cbee.svg)](https://iroh.computer/)

---

## Ruang Lingkup (Transport-Only Core)

Repo ini **secara tegas hanya mengurus fondasi konektivitas & identitas perangkat**:

- **Identitas & Enrollment Dinamis:** Ed25519 `NodeId`, pairing device baru via QR/ticket sekali pakai (`koyuki pair` / `koyuki join`), sinkronisasi roster otomatis, dan pencabutan akses (`koyuki revoke`).
- **Pure App-Level P2P (Non-VPN):** jalur otomatis **Direct LAN (mDNS) → QUIC UDP Hole Punching → Encrypted Relay Fallback (TLS 1.3 E2EE)** tanpa virtual interface (`tun`/`wg`), tanpa ubah routing/DNS, dan 100% aman bersama **NetBird**.
- **Channel & Stream Multiplexing:** 1 koneksi QUIC untuk banyak channel (`koyuki.fs`, `koyuki.photo`, `koyuki.clip`, `koyuki.app`, `koyuki.study`, `koyuki.watch`, `koyuki.shell`) dengan primitif **Message** dan **Byte Stream**.
- **Local IPC & FFI Bridge:** daemon tunggal **`koyukid`** (Unix Socket / Windows Named Pipe / Local WS + `uniffi` Android) agar repo fitur lain cukup menumpang tanpa membangun networking sendiri.

> Fitur pengguna seperti file/photo browser, clipboard, remote app, dan sinkronisasi domain berada di repo konsumen terpisah yang terhubung ke `koyukid`.  
> Detail lengkap arsitektur & spesifikasi ada di [docs/PRD.md](docs/PRD.md).

---

## Arsitektur Singkat

```text
  [ koyukishell ] [ koyukiwatch ] [ koyukistudy ] [ koyukipet ] [ future consumer repos ]
         │               │               │              │                  │
         └───────────────┴───────┬───────┴──────────────┴──────────────────┘
                                 │  Local IPC (UDS / Named Pipe / Local WS / UniFFI)
                                 ▼
              ┌──────────────────────────────────────┐
              │       koyuki (`koyukid` daemon)      │
              │  • Ed25519 Identity & Device Pairing │
              │  • iroh QUIC P2P (LAN / P2P / Relay) │
              │  • Presence & Channel Multiplexer    │
              └──────────────────┬───────────────────┘
                                 │  E2EE QUIC P2P (Non-VPN)
                                 ▼
            PC Windows  ◄───────► Laptop Linux (+NetBird)  ◄───────► HP Android (+ new devices)
```

---

## Workspace

```text
koyuki/
├── assets/logo/koyuki.svg      # Icon resmi Koyuki Core
├── docs/
│   ├── PRD.md                  # Product Requirements Document (`koyuki` core)
│   ├── ECOSYSTEM.md            # Master Blueprint 10 Produk & Roadmap 6 Bulan
│   ├── PROTOCOL.md             # Spesifikasi P2P wire protocol & Local IPC API
│   └── ANDROID.md              # Panduan build .so & Kotlin bindings (UniFFI)
├── deploy/
│   ├── systemd/koyukid.service # Auto-start systemd --user (Linux / Hyprland)
│   ├── windows/install-task.ps1# Auto-start Scheduled Task (PC Windows)
│   └── relay/                  # Opsional self-hosted iroh-relay (Docker Compose)
├── AGENTS.md                   # Aturan repo (termasuk aturan commit wajib)
└── crates/
    ├── koyuki-proto/           # Wire protocol, frame codec, pairing ticket
    ├── koyuki-core/            # Identity, PeerStore, iroh QUIC P2P, Presence, ByteStream mux
    ├── koyuki-ipc/             # Authenticated Local IPC (HTTP/WS + Unix Socket) & IpcClient SDK
    ├── koyukid/                # Background daemon binary (`koyukid`)
    ├── koyuki-cli/             # Daemon-aware CLI binary (`koyuki`)
    └── koyuki-ffi/             # UniFFI bindings (`KoyukiMobileNode`) untuk Android Kotlin
```

---

## Quick Start (`v0.3`)

```bash
# Build & test seluruh workspace
cargo test --workspace
cargo install --path crates/koyukid --path crates/koyuki-cli

# 1. Inisialisasi identitas di masing-masing device
koyuki init --name laptop-hyprland --cap desktop
# (di PC Windows)
koyuki init --name pc-win --cap gpu --cap storage

# 2. Jalankan daemon di background (atau pasang auto-start dari deploy/)
koyukid

# 3. Cek status daemon & pair device baru (tanpa mematikan koyukid!)
koyuki status
koyuki pair
# (di device lain)
koyuki join 'koyuki1:...'

# 4. Verifikasi koneksi P2P & live presence (aman berdampingan dengan NetBird!)
koyuki peers
koyuki ping pc-win
koyuki bench pc-win --mb 10

# 5. Tes kirim/terima pesan channel
koyuki send pc-win koyuki.test "halo dari laptop"

# 6. Cabut akses device lama
koyuki revoke old-device --broadcast
```

Untuk integrasi dari repo lain (`koyukishell`, `koyukistudy`, `koyukiwatch`, atau repo file/foto/clipboard baru) via Local IPC HTTP/WebSocket & ByteStream, lihat [docs/PROTOCOL.md](docs/PROTOCOL.md).

---

## Koyuki Ecosystem

Lihat blueprint lengkap & roadmap 6 bulan di [docs/ECOSYSTEM.md](docs/ECOSYSTEM.md).

| Project | Description |
| --- | --- |
| **[Koyuki](https://github.com/deriana/koyuki)** | Core Rust P2P multi-device networking & channel multiplexer *(this repo)* |
| **[KoyukiMobile](https://github.com/deriana/koyukimobile)** | Android P2P companion app embedding `koyuki-ffi` |
| **KoyukiBridge** *(planned)* | 24/7 full remote, file/photo explorer, clipboard/Auto-OTP, Koyuki Drop & WoL |
| **[Koyuki Shell](https://github.com/deriana/koyukishell)** | Hyprland desktop shell built with Quickshell |
| **[KoyukiPlay](https://github.com/deriana/koyukiplay)** | Native C++20 media playback & SIMD audio DSP engine |
| **[KoyukiWatch](https://github.com/deriana/koyukiwatch)** | Local & multi-source desktop media app |
| **[KoyukiPet](https://github.com/deriana/koyukipet)** | Live2D AI desktop companion (Ollama, vector memory, TTS & tool plugins) |
| **[KoyukiStudy](https://github.com/deriana/koyukistudy-fe)** · **[API](https://github.com/deriana/koyukistudy-be)** | Offline-first JLPT Japanese study app with Live2D AI sensei & VOICEVOX |
| **KoyukiRead** *(planned)* | Manga, Light Novel & VN reader with MangaOCR & OpenJLPT SRS mining |
| **KoyukiGame** *(planned)* | Unified gaming hub (Steam, Epic, Ubisoft, GOG, local/VN) with P2P save sync & Game Mode |
