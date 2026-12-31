# PRD — `koyuki` (Core P2P Engine of the Koyuki Ecosystem)

> **Status:** Draft v1.1  
> **Repository:** `github.com/deriana/koyuki`  
> **Binaries:** `koyukid` (daemon) & `koyuki` (CLI)  
> **Owner:** Deryana (`deriana`)  
> **Ecosystem Satellites:** `koyukishell`, `koyukiwatch`, `koyukiplay`, `koyukipet`, `koyukistudy` (+ future consumer repos)  
> **Primary Stack:** Rust (`tokio`, `iroh`, `uniffi`)  
> **Scope:** Personal Multi-Device Mesh — Pure Transport, Identity, Pairing & Channel Multiplexing

---

## 1. Ringkasan Eksekutif & Tujuan

**`koyuki`** adalah repo inti utama (*core foundation*) yang menjadi fondasi jaringan **peer-to-peer (P2P) murni di level aplikasi (non-VPN)** dalam **Rust** untuk menghubungkan seluruh perangkat pribadi dalam **Koyuki Ecosystem** — dimulai dari **PC Windows**, **Laptop Linux (Arch/Hyprland)**, dan **HP Android**, serta mendukung pendaftaran device baru secara dinamis kapan saja.

Repo ini **secara tegas hanya mengurus lapisan inti konektivitas & identitas**:
- Identitas kriptografis device & enrollment/pairing device baru.
- Transport P2P QUIC terenkripsi End-to-End (**Direct LAN → NAT Hole Punching → Encrypted Relay Fallback**).
- Pemantauan status device (*presence*, latency, jalur aktif).
- *Channel & Stream Multiplexing* + **Local IPC** agar seluruh repo satelit (`koyukishell`, `koyukiwatch`, `koyukistudy`, maupun repo fitur baru seperti file/foto/clipboard/remote) tinggal "colok" ke 1 daemon **`koyukid`** tanpa membangun koneksi P2P sendiri.

> [!IMPORTANT]
> **Hard Constraint (Coexistence with NetBird):**  
> Laptop kerja menjalankan **NetBird VPN** yang tidak boleh dihapus atau diubah konfigurasinya. `koyuki` **BUKAN VPN** — tidak membuat virtual network interface (`tun`/`wg`), tidak menyentuh routing table, tidak mengubah DNS OS, dan di Android tidak menggunakan `VpnService`.

---

## 2. Masalah yang Diselesaikan & Batasan Ruang Lingkup

### Masalah Saat Ini
1. Aplikasi Koyuki yang sudah ada (`koyukishell`, `koyukiwatch`, `koyukiplay`, `koyukipet`, `koyukistudy`) masih terisolasi per perangkat.
2. Kebutuhan komunikasi 3 arah (*PC Windows ↔ Laptop Linux ↔ HP Android*) kapanpun dan di manapun (termasuk saat HP di jaringan 4G/5G CGNAT dan Laptop terhubung VPN kerja NetBird) tidak bisa mengandalkan VPN tambahan karena konflik routing/DNS di laptop kerja dan batas 1 slot VPN di Android.
3. Membangun koneksi P2P terpisah di tiap aplikasi akan menyebabkan pemborosan baterai, pairing berulang, dan duplikasi kode jaringan.

### In-Scope (Tanggung Jawab `koyuki`)
- Generasi identitas device (`NodeId` berbasis Ed25519) dan penyimpanan lokal.
- Enrollment / pairing device baru (QR code & invite ticket sekali pakai), sinkronisasi daftar peer (*roster*), dan pencabutan akses (*revoke*).
- Transport P2P non-VPN berbasis **`iroh`** (QUIC + TLS 1.3 E2EE + mDNS LAN discovery + UDP hole punching + encrypted relay fallback).
- Multiplexing **Message Channels** (pesan terstruktur/event) dan **Byte Streams** (transfer data besar/streaming) di atas satu koneksi P2P.
- **Local IPC Bridge** lintas bahasa (Unix Socket, Windows Named Pipe, Localhost WebSocket) + **FFI (`uniffi`)** untuk Android Kotlin.
- Daemon (`koyukid`) dan CLI diagnostik (`koyuki`).

### Non-Goals (Di Luar Repo Ini)
Repo ini **tidak** mengandung logika bisnis fitur pengguna, yaitu:
- ❌ File explorer / photo gallery / thumbnail generator *(masuk ke repo konsumen seperti `koyukidrive`)*.
- ❌ Clipboard sync / notification mirror / app launcher / remote media *(masuk ke repo konsumen seperti `koyukibridge`)*.
- ❌ UI desktop/mobile lengkap *(Android UI masuk ke `koyukimobile` yang meng-embed `koyuki-ffi`)*.
- ❌ Sinkronisasi domain spesifik SRS JLPT / watch history / AI memory *(tetap di `koyukistudy`, `koyukiwatch`, `koyukipet`, yang hanya memakai `koyukid` sebagai transport)*.
- ❌ Multi-tenant user auth / akun publik *(ini ekosistem pribadi)*.

---

## 3. Target Platform & Lingkungan Eksekusi

| Platform | Runtime `koyuki` | Local IPC untuk App Lokal | Auto-Start | Catatan Khusus |
| :--- | :--- | :--- | :--- | :--- |
| **Laptop Linux (Arch / Hyprland)** | `koyukid` binary + `koyuki` CLI | Unix Domain Socket (`$XDG_RUNTIME_DIR/koyukid.sock`) + `127.0.0.1:7331` WS | `systemd --user` | Wajib 100% aman berdampingan dengan **NetBird** |
| **PC Windows (10/11 x86_64)** | `koyukid.exe` binary + `koyuki.exe` CLI | Windows Named Pipe (`\\.\pipe\koyukid`) + `127.0.0.1:7331` WS | Startup / Task Scheduler | Mendukung iklan capability `gpu` & `storage` |
| **HP Android (ARM64)** | `koyuki-ffi` (`.so` via **UniFFI** di dalam `koyukimobile`) | In-process FFI callback ke Kotlin | Android Foreground Service (tanpa `VpnService`) | Idle event-driven agar hemat baterai |
| **Device Masa Depan** | Linux / Windows / Android / macOS / Homelab | Sesuai OS | Sesuai OS | Daftar kapan saja via `koyuki pair` / `join` |

---

## 4. Arsitektur Sistem

### 4.1 Diagram Arsitektur Lapisan

```mermaid
flowchart TB
    subgraph Consumers["Satellite Repos & Existing Koyuki Apps (Independent)"]
        C1["koyukishell (QML)"]
        C2["koyukistudy-be (Go)"]
        C3["koyukiwatch / koyukipet (Rust/Tauri)"]
        C4["Future: koyukidrive (Files/Photos)"]
        C5["Future: koyukibridge (Clip/Remote/Apps)"]
    end

    subgraph LocalNode["koyuki (Main Core Repo — Single koyukid per Device)"]
        IPC["Local IPC Bridge (Unix Socket / Named Pipe / Local WS / UniFFI)"]
        MUX["Channel & Stream Multiplexer (koyuki.* namespaces)"]
        REG["Identity & Peer Registry (Ed25519 + peers.json + Pairing/Revoke)"]
        NET["P2P Transport Engine (iroh QUIC: LAN mDNS -> Hole Punch -> Relay)"]
        IPC --> MUX
        MUX --> REG
        MUX --> NET
        REG --> NET
    end

    C1 & C2 & C3 & C4 & C5 <--> IPC

    NET <== "E2EE QUIC P2P (Non-VPN, NetBird-safe)" ==> P1["PC Windows"]
    NET <== "E2EE QUIC P2P (Non-VPN, NetBird-safe)" ==> P2["Laptop Linux + NetBird"]
    NET <== "E2EE QUIC P2P (Non-VPN, No Android VPN Slot)" ==> P3["HP Android (+ Future Devices)"]
```

### 4.2 Alur Pemilihan Jalur Koneksi (Otomatis)

```mermaid
flowchart LR
    Start["Connect to Peer NodeId"] --> CheckAllow{"NodeId in trusted peers.json?"}
    CheckAllow -- "No" --> Reject["Drop Connection Immediately"]
    CheckAllow -- "Yes" --> LAN["1. Direct LAN (mDNS / Local IP)"]
    LAN -- "Reachable" --> Active["E2EE QUIC Session Active"]
    LAN -- "Different Network" --> Punch["2. Direct Internet P2P (UDP Hole Punching)"]
    Punch -- "Success" --> Active
    Punch -- "Strict NAT / Firewall" --> Relay["3. Encrypted Relay Fallback (HTTPS :443)"]
    Relay --> Active
```

### 4.3 Struktur Cargo Workspace (Rust)

```text
koyuki/
├── Cargo.toml                  # Rust workspace root
├── docs/
│   ├── PRD.md                  # Dokumen ini
│   └── PROTOCOL.md             # Spesifikasi wire protocol & local IPC
├── crates/
│   ├── koyuki-proto/           # Frame codec, ALPN, PairingTicket, Envelope, Error types
│   ├── koyuki-core/            # Identity, PeerStore, iroh Endpoint, Allowlist, Channel Mux, Roster Sync
│   ├── koyuki-ipc/             # Local IPC server (UDS / Named Pipe / WS) + Rust Client SDK
│   ├── koyukid/                # Background daemon binary (Linux & Windows)
│   ├── koyuki-cli/             # Binary `koyuki` (init, pair, join, peers, revoke, ping, bench, send, listen)
│   └── koyuki-ffi/             # UniFFI bindings untuk Android Kotlin (& C-ABI opsional)
└── deploy/
    ├── systemd/koyukid.service
    ├── windows/install-task.ps1
    └── relay/docker-compose.yml # Opsional self-hosted iroh-relay di VPS
```

---

## 5. Kebutuhan Fungsional (Functional Requirements)

### FR-1: Identitas Device (`koyuki init`)
- Pada inisialisasi pertama, setiap device menghasilkan pasangan kunci **Ed25519** permanen; *public key*-nya menjadi `NodeId` unik device.
- Menyimpan metadata device lokal:
  - `name` (mis. `pc-win`, `laptop-hyprland`, `hp-android`)
  - `os` (`windows`, `linux`, `android`, `macos`)
  - `capabilities` (label bebas yang diiklankan ke peer, mis. `["gpu", "storage", "desktop"]`)
- Lokasi file konfigurasi mengikuti standar OS:
  - Linux: `$XDG_CONFIG_HOME/koyuki/` (default `~/.config/koyuki/`)
  - Windows: `%APPDATA%\koyuki\`
  - Android: app private storage (`filesDir/koyuki/`)

### FR-2: Pendaftaran Device Baru, Roster Sync & Revokasi
- **Tidak ada batas hardcoded jumlah device.** Device baru dapat didaftarkan kapan saja.
- **Alur Pairing (`koyuki pair` → `koyuki join <ticket>`):**
  1. Device lama menjalankan `koyuki pair` → menghasilkan **Pairing Ticket** sekali pakai (`koyuki1:...`) + tampilan **QR Code** di terminal, berisi `inviter_node_id`, relay/direct hints, dan `pair_secret` (berlaku default **120 detik**).
  2. Device baru menjalankan `koyuki join <ticket>` (atau scan QR) → membuka sesi QUIC dengan ALPN khusus `/koyuki/pair/1`, mengirim `pair_secret` + identitas & `NodeId` miliknya.
  3. Setelah verifikasi `pair_secret` valid, kedua device saling menyimpan `NodeId` ke `peers.json` (status `trusted`).
  4. Device lama secara otomatis menyiarkan (*gossip*) entri peer baru ke peer lain yang sudah terhubung (*roster sync*) agar device baru langsung muncul di seluruh ekosistem.
- **Pencabutan Akses (`koyuki revoke <device>`):**
  - Menandai `NodeId` sebagai `revoked` dengan timestamp/epoch monotonik (*tombstone*), memutus koneksi aktifnya seketika, dan menyebarkan *tombstone* ke semua peer lain sehingga device yang dicabut tidak bisa bergabung kembali.

### FR-3: Transport P2P Non-VPN (`iroh`)
- Menggunakan **`iroh`** (`Endpoint`) dengan custom ALPN:
  - `/koyuki/v1` untuk trafik operasional antar peer yang sudah terpercaya.
  - `/koyuki/pair/1` khusus jendela pairing aktif (ditutup otomatis jika tidak sedang mode `pair`).
- **Strict Allowlist Enforcement:** Setiap koneksi masuk pada `/koyuki/v1` wajib diverifikasi `remote_node_id`-nya terhadap daftar `trusted` di `peers.json` **sebelum** membaca payload aplikasi apa pun.
- Mendukung **Local Network Discovery (mDNS)** untuk koneksi Direct LAN otomatis, **QUIC Hole Punching** untuk direct internet P2P, dan **Encrypted Relay** sebagai fallback otomatis (default dapat memakai relay `iroh` bawaan saat v0.1, dan dapat diarahkan ke self-hosted `iroh-relay` di VPS lewat `config.toml`).

### FR-4: Presence & Telemetri Koneksi
- Daemon `koyukid` melacak status real-time seluruh peer terdaftar:
  - `state`: `online` | `connecting` | `offline`
  - `path`: `lan` | `direct_p2p` | `relay` | `unknown`
  - `rtt_ms`: latency terakhir (heartbeat adaptif: cepat saat aktif, sangat jarang saat idle).
  - `last_seen_unix` & `capabilities` peer.
- Perubahan status dipancarkan sebagai event ke seluruh consumer lokal lewat Local IPC (mis. agar `koyukishell` bisa menampilkan indikator online/offline).

### FR-5: Channel & Stream Multiplexing
Semua repo fitur lain berkomunikasi di atas 1 koneksi QUIC memakai 2 primitif yang jelas:

1. **Message Channel (Framed Control Message):**
   - Untuk payload kecil–menengah (`<= 4 MB`, konfigurabel): event clipboard, notifikasi, perintah remote, sinyal handoff, ping.
   - Format frame:
     ```text
     [version: u8][kind: u8][channel_len: u16][channel: utf8][payload_len: u32][payload: bytes]
     ```
2. **Byte Stream Channel (Bi-Directional Streaming):**
   - Membuka QUIC bi-directional stream baru dengan header nama channel + metadata kecil, lalu mengalirkan raw bytes dengan *backpressure* native QUIC tanpa memuat seluruh file ke RAM.
   - Ideal untuk transfer file multi-GB, thumbnail foto, dan streaming video/audio.

- **Konvensi Namespace Channel:** `koyuki.<domain>` (contoh: `koyuki.sys`, `koyuki.fs`, `koyuki.photo`, `koyuki.clip`, `koyuki.app`, `koyuki.study`, `koyuki.watch`, `koyuki.shell`). `koyuki` core sendiri hanya mencadangkan namespace `koyuki.core.*` untuk internal (heartbeat, roster sync, ping).

### FR-6: Local IPC API (Antarmuka untuk Repo Lain)
Agar repo lain dalam bahasa apa pun (**Rust, Go, C++, QML/JS, TypeScript, Python**) dapat memakai `koyukid` tanpa memahami detail QUIC/`iroh`:
- **Transport Lokal:**
  - Linux: Unix Domain Socket (`$XDG_RUNTIME_DIR/koyukid.sock`, permission `0600`).
  - Windows: Named Pipe (`\\.\pipe\koyukid`, ACL current user).
  - Cross-language convenience: Localhost HTTP + WebSocket (`127.0.0.1:7331`) dengan autentikasi **local cookie token** (`~/.config/koyuki/ipc.token`, `0600`) — sangat memudahkan QML (`koyukishell`) dan Tauri/web frontend.
- **Operasi IPC Inti:**
  - `GET /v1/self` — info node lokal.
  - `GET /v1/peers` — daftar peer beserta status, path, RTT, dan capabilities.
  - `POST /v1/pair` / `POST /v1/join` / `DELETE /v1/peers/{id}` — kelola enrollment device dari UI mana pun.
  - `WS /v1/events` — subscribe event presence & pesan masuk pada channel tertentu (`?channels=koyuki.clip,koyuki.shell`).
  - `POST /v1/peers/{id}/channels/{channel}/msg` — kirim pesan ke channel peer tertentu.
  - `WS /v1/peers/{id}/channels/{channel}/stream` — buka byte stream bi-directional ke channel peer tertentu.

### FR-7: CLI & Alat Diagnostik (`koyuki`)
Perintah CLI minimum untuk operasional & debugging:
- `koyuki init [--name <name>]` — buat identitas & config awal.
- `koyuki pair [--ttl 120]` — tampilkan QR code & invite ticket untuk device baru.
- `koyuki join <ticket>` — gabungkan device ini ke ekosistem.
- `koyuki peers` — tabel status semua device (ID singkat, nama, OS, online/offline, jalur LAN/P2P/Relay, RTT).
- `koyuki revoke <name-or-id>` — cabut akses device.
- `koyuki ping <name-or-id>` — uji konektivitas P2P, tampilkan RTT & jalur aktif.
- `koyuki bench <name-or-id> [--size 50MB]` — ukur throughput streaming antar device.
- `koyuki listen <channel>` & `koyuki send <peer> <channel> <payload>` — uji kirim/terima pesan lintas device langsung dari terminal.

---

## 6. Model Keamanan

| Lapisan | Mekanisme |
| :--- | :--- |
| **Enkripsi Transport** | TLS 1.3 bawaan QUIC (`iroh`), **End-to-End Encrypted** — relay tidak dapat mendekripsi payload. |
| **Autentikasi Peer** | Mutual Ed25519 `NodeId` verification dengan *strict allowlist* (`peers.json`). Koneksi dari `NodeId` tak dikenal langsung diputus. |
| **Pairing Aman** | `pair_secret` acak 256-bit, sekali pakai (*single-use*), kadaluarsa otomatis (default 120 detik). |
| **Keamanan Revokasi** | Tombstone `revoked` dengan versi monotonik yang di-gossip agar device yang dicabut tidak bisa masuk kembali lewat peer lain. |
| **Isolasi Local IPC** | File socket `chmod 0600` (Linux), current-user ACL (Windows), dan local random bearer token untuk `127.0.0.1` WS agar tab browser/web acak tidak bisa mengakses IPC lokal. |

---

## 7. Kebutuhan Non-Fungsional (NFR)

1. **Coexistence Gate (Wajib Lulus):** Seluruh skenario `pair`, `ping`, `send`, dan `bench` antara **PC Windows** dan **Laptop Linux** harus berjalan 100% normal saat **NetBird aktif**, tanpa menyentuh konfigurasi NetBird.
2. **Efisiensi Resource:**
   - Memory idle `koyukid` `< 25 MB` RSS (Linux & Windows).
   - Zero OOM pada transfer stream besar (`>= 4 GB`) berkat streaming backpressure.
3. **Resiliensi Koneksi:**
   - Auto-reconnect otomatis dengan *exponential backoff* saat pindah jaringan (WiFi rumah → hotspot HP → WiFi kantor + NetBird).
   - Pemulihan sesi dalam `< 5 detik` setelah jaringan kembali tersedia.
4. **Kesiapan Android (Battery-Friendly):**
   - Tidak melakukan polling agresif saat idle; koneksi berbasis event/QUIC keepalive ringan agar konsumsi baterai `< 3%/hari` saat standby.

---

## 8. Roadmap Implementasi & Kriteria Selesai (DoD)

### Fase 1 — v0.1: Core Mesh & CLI *(Target Utama Pertama)*
- **Deliverables:** `koyuki-proto`, `koyuki-core`, `koyukid`, `koyuki-cli` (binary `koyuki`).
- **Fitur:** `init`, `pair` (QR + ticket), `join`, `peers`, `revoke`, `ping`, `bench`, `send`/`listen` via QUIC `iroh` (LAN + Hole Punch + Relay).
- **Definition of Done:**
  - PC Windows dan Laptop Linux (dengan **NetBird nyala**) berhasil melakukan `pair` via kode/QR.
  - `koyuki ping` menunjukkan jalur `lan` saat 1 WiFi dan tetap terhubung (`direct_p2p` atau `relay`) saat berbeda jaringan (mis. laptop pakai hotspot HP).
  - `koyuki revoke` langsung memutus dan memblokir peer yang dicabut.

### Fase 2 — v0.2: Channel Multiplexer, Roster Sync & Local IPC
- **Deliverables:** `koyuki-ipc` (UDS / Named Pipe / Local WS + token auth), Rust client SDK, auto roster gossip saat ada device ke-3 bergabung.
- **Fitur:** Channel Message & Byte Stream multiplexing (`koyuki.*`), event stream `WS /v1/events`.
- **Definition of Done:**
  - Script tes sederhana (mis. 20 baris Python/Go/Rust) dapat subscribe ke `koyuki.test` lewat Local IPC dan mengirim pesan + stream file 100 MB antar PC Windows dan Laptop Linux melalui `koyukid`.
  - Mendaftarkan device ke-3 otomatis menyebarkan informasi peer ke device lainnya.

### Fase 3 — v0.3: Android FFI & Self-Hosted Relay Opsional
- **Deliverables:** `koyuki-ffi` (UniFFI untuk Kotlin Android) + `deploy/relay/docker-compose.yml`.
- **Definition of Done:**
  - Prototype Kotlin Android (Foreground Service, tanpa `VpnService`) berhasil scan QR dari PC/Laptop, muncul di `koyuki peers`, dan merespons `koyuki ping` dari jaringan 4G/5G.

### Fase 4 — Ecosystem Integration *(Di Repo Konsumen Terpisah)*
- Membangun repo fitur di atas `koyuki`:
  - **`koyukidrive`** (storage/file explorer + galeri foto WebP thumbnail lintas device via channel `koyuki.fs` & `koyuki.photo`).
  - **`koyukibridge`** (clipboard, notifikasi, daftar/launch app via `koyuki.clip` & `koyuki.app`).
  - Integrasi ringan ke `koyukishell`, `koyukistudy-be`, `koyukiwatch`, `koyukiplay`, `koyukipet`.

---

## 9. Keputusan Terbuka Sebelum Mulai Coding

1. **Strategi Relay di v0.1:**
   - *(Disarankan)* Pakai relay publik E2EE bawaan `iroh` dulu di v0.1 (gratis, nol setup) + siapkan opsi ganti ke self-hosted relay di `config.toml` kapan saja.
   - Atau langsung self-host `iroh-relay` di VPS sendiri sejak hari pertama?
2. **Lokasi Workspace Repo:** Mau kita buat folder `koyuki` di mana (mis. `~/projects/koyuki` atau langsung di `~/koyuki`)?
