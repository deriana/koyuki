# Koyuki Ecosystem — Master Blueprint, Integration Map & Roadmap

> **Owner:** Deryana (`deriana`)  
> **Devices:** **PC Windows** (GPU Compute & Storage Hub) + **Laptop Linux Arch/Hyprland** (Work & Daily Driver, NetBird-safe) + **HP Android** (Active Mobile Node) + unlimited future enrolled devices.  
> **Core Principle:** 100% personal, local-first, **non-VPN pure app-level P2P (`iroh` QUIC)** — zero conflict with NetBird and Android's VPN slot.

---

## 1. Visual Architecture — Bagaimana Semua Repo Saling Terhubung

```mermaid
flowchart TB
    subgraph Transport["Layer 1 — Core P2P & Continuity"]
        KOYUKI["koyuki (koyukid + CLI + Local IPC + UniFFI)"]
        BRIDGE["koyukibridge (24/7 Remote, Files, Photos, Clip/OTP, WoL)"]
        MOBILE["koyukimobile (Android All-in-One Node + UI)"]
        KOYUKI <--> BRIDGE
        KOYUKI <--> MOBILE
    end

    subgraph DesktopAI["Layer 2 — Desktop Shell & AI Companion"]
        SHELL["koyukishell (Hyprland Bar, Notif, Theme Sync)"]
        PET["koyukipet (Live2D, Ollama, Vector Memory, TTS, Tools)"]
        VOICE["koyukivoice (Expansion: GPT-SoVITS + Whisper STT + VOICEVOX)"]
        SHELL <--> KOYUKI
        PET <--> KOYUKI
        VOICE <--> PET
        VOICE <--> KOYUKI
    end

    subgraph MediaImmersion["Layer 3 — Media, Gaming & Japanese Immersion"]
        PLAY["koyukiplay (C++20 Native Media & DSP Engine)"]
        WATCH["koyukiwatch (Anime, Movies, Series, Music)"]
        READ["koyukiread (Manga, LN, VN + MangaOCR)"]
        STUDY["koyukistudy (JLPT SRS + OpenJLPT + Miner)"]
        GAME["koyukigame (Steam, Epic, Ubisoft, GOG, VN Hub + Save Sync)"]
        WATCH <--> PLAY
        WATCH --> STUDY
        READ --> STUDY
        GAME <--> KOYUKI
        STUDY <--> KOYUKI
        WATCH <--> KOYUKI
        READ <--> KOYUKI
    end

    subgraph PersonalOps["Layer 4 — Personal Knowledge, Life & DevOps (Expansion)"]
        VAULT["koyukivault (Notes, Tasks, Snippets, Encrypted .env + RAG)"]
        LIFE["koyukilife (Private Finance & Habit Tracker, Voice-Logged)"]
        OPS["koyukiops (Homelab, VPS, Docker/K8s, Relay & GPU Monitor)"]
        VAULT <--> KOYUKI
        LIFE <--> KOYUKI
        OPS <--> KOYUKI
    end
```

---

## 2. Daftar Lengkap Produk Ekosistem

### A. Core Wave (10 Produk Inti — Eksekusi Bulan 1–6)

| # | Produk / Repo | Status | Stack | Peran Utama |
| :---: | :--- | :---: | :--- | :--- |
| 1 | **[`koyuki`](https://github.com/deriana/koyuki)** | ✅ Live (`v0.3`) | Rust (`iroh`, `axum`, `uniffi`) | **Core P2P Engine** (`koyukid`, `koyuki` CLI, Local IPC, Android FFI) — identitas Ed25519, pairing QR, allowlist, presence, channel/stream mux |
| 2 | **[`koyukimobile`](https://github.com/deriana/koyukimobile)** | ✅ Live (`v0.1`) | Kotlin + Compose + `koyuki-ffi` | **Android Companion App** — embedded P2P node (Foreground Service, non-VPN) + Android native tools + UI mobile semua layanan |
| 3 | **`koyukibridge`** | 🆕 **Core Baru #1** | Rust (headless 24/7 + Web UI) | **Full Remote & Continuity** — Universal Clipboard + Auto-OTP, Koyuki Drop, File & Photo Explorer (+ LAN auto-backup), Remote Screenshot/Live Peek, Virtual Touchpad/Media Remote, App Launcher, System Stats, Notif Mirror, WoL, Theme Sync, Automations |
| 4 | **[`koyukipet`](https://github.com/deriana/koyukipet)** | ✅ Live | Rust + Tauri v2 + Live2D + Ollama | **AI Brain, Vector Memory, TTS & Live2D Companion** — multi-provider AI, `toolLoop`, SQLite + Vector DB, TTS, permission-guarded tools |
| 5 | **[`koyukishell`](https://github.com/deriana/koyukishell)** | ✅ Live | QML (Quickshell) | **Hyprland Desktop Shell** — bar widget status device/baterai/notif/streak JLPT + broadcast palet warna `theme.json` |
| 6 | **[`koyukiplay`](https://github.com/deriana/koyukiplay)** | ✅ Live | C++20, Vulkan, SIMD DSP, C-ABI | **Native Media & Audio DSP Engine** |
| 7 | **[`koyukiwatch`](https://github.com/deriana/koyukiwatch)** | ✅ Live | Rust + Tauri v2 + React | **Desktop Media App** — anime, film, series, musik + handoff nonton & 1-click subtitle mining ke `koyukistudy` |
| 8 | **[`koyukistudy-fe`](https://github.com/deriana/koyukistudy-fe)** · **[`-be`](https://github.com/deriana/koyukistudy-be)** | ✅ Live | React 19 + Go (Gin) + SQLite | **Offline-First JLPT Japanese Study** — SM-2 SRS, OpenJLPT dictionary, anime/song/manga sentence mining hub |
| 9 | **`koyukiread`** | 🆕 **Core Baru #2** | Rust + Tauri v2 + React | **Manga, Light Novel & VN Reader** — `.cbz`/`.epub`/`.pdf` + VN text overlay + GPU MangaOCR + OpenJLPT popup + 1-click SRS mining |
| 10 | **`koyukigame`** | 🆕 **Core Baru #3** | Rust + Tauri v2 + React | **Unified Gaming Hub** — satukan Steam, Epic Games, Ubisoft Connect, GOG, game lokal & VN + P2P save-file sync & auto Game Mode |

### B. Expansion Wave (4 Produk Lanjutan — Eksekusi Setelah Core Stabil)

| # | Produk / Repo | Status | Stack | Peran Utama |
| :---: | :--- | :---: | :--- | :--- |
| 11 | **`koyukivoice`** | 📌 Planned | Python / Rust (GPU PC) | **Local AI Voice Lab (TTS + STT Studio)** — GPT-SoVITS, VOICEVOX, Kokoro, Whisper STT |
| 12 | **`koyukivault`** *(atau `koyukinote`)* | 📌 Planned | Rust + SQLite / Markdown | **Local-First Second Brain & Encrypted Snippets/`.env` Vault** |
| 13 | **`koyukilife`** | 📌 Planned | Rust/Go + SQLite + UI Mobile/Web | **Private Finance & Habit Tracker (Voice-Logged)** |
| 14 | **`koyukiops`** | 📌 Planned | Rust / Go + Web/Shell Widget | **Personal DevOps, Homelab, VPS & GPU Monitor** |

---

## 3. Rincian Ide & Peta Keterkaitan 5 App Ekspansi (Panduan Eksekusi Nanti)

Bagian ini mendokumentasikan secara detail **konsep, arsitektur, channel `koyuki.*`, dan keterkaitan tiap app** agar mudah dilanjutkan kapan saja di masa depan.

### 1. `koyukigame` — Unified Gaming Hub (Steam, Epic, Ubisoft, GOG, Lokal & VN)
- **Masalah yang diselesaikan:** Game tersebar di banyak launcher (Steam, Epic Games, Ubisoft Connect, GOG, EA, game lokal/Visual Novel/emulator) dan game non-Steam/VN tidak punya cloud save antar PC Windows ↔ Laptop Linux.
- **Fitur Utama:**
  - Auto-scan library & manifest lokal dari **Steam**, **Epic Games**, **Ubisoft Connect**, **GOG**, plus folder custom (Visual Novel, emulator, indie lokal).
  - Tampilan galeri gelap ala `koyukiwatch` dengan cover art HD (SteamGridDB / IGDB), filter genre/platform, dan playtime tracker lokal.
  - Launch lintas OS: native URI/`.exe` di Windows (`steam://`, `com.epicgames.launcher://`, `uplay://`) & Steam/Proton/Wine/Heroic di Linux.
  - **P2P Save-File Sync:** sinkronisasi folder *save data* game non-Steam & VN otomatis via `koyuki` ByteStream saat selesai main.
- **Channel:** `koyuki.game`
- **Terkait ke mana saja:**
  - **`koyukishell` (Hyprland):** saat game diluncurkan → otomatis aktifkan **Game Mode** (pause animated wallpaper, aktifkan Do Not Disturb).
  - **`koyukipet`:** saat game berjalan → otomatis sembunyikan overlay atau ubah ke *click-through* penuh biar tidak mengganggu gameplay; saat selesai main, Koyuki bisa berkomentar soal playtime/game yang baru dimainkan.
  - **`koyukimobile` (HP):** lihat library & playtime dari HP, **remote launch / pre-load game di PC rumah** sebelum sampai rumah, dan pantau suhu/FPS GPU PC.
  - **`koyukiread`:** integrasi khusus untuk Visual Novel Jepang (saat VN dibuka dari `koyukigame`, mode VN text overlay + kamus OpenJLPT bisa ikut aktif otomatis).

### 2. `koyukivoice` — Local AI Voice Lab (TTS + STT Studio di GPU PC)
- **Masalah yang diselesaikan:** Aset dataset suara (`nekopara-datasets-builder`, 14k+ clips GPT-SoVITS) dan multi-provider TTS (VOICEVOX, Kokoro, Edge-TTS) masih terpisah-pisah di berbagai repo; belum ada 1 server suara & Speech-to-Text lokal untuk seluruh ekosistem.
- **Fitur Utama:**
  - **Unified Local TTS Server** (OpenAI-compatible `/v1/audio/speech` + stream RMS/viseme untuk lip-sync): menyatukan **GPT-SoVITS** (custom character voices), **VOICEVOX**, dan **Kokoro-82M** + audio caching.
  - **Local STT Engine (`whisper.cpp` / Faster-Whisper):** mengubah suara dari mic Laptop/HP menjadi teks (Indonesia, Inggris, Jepang) secara lokal di GPU PC.
  - **Voice Model & Dataset Manager UI:** manajemen preset karakter, uji coba suara, dan integrasi pipeline dataset dari `nekopara-datasets-builder`.
- **Channel:** `koyuki.voice`
- **Terkait ke mana saja:**
  - **`koyukipet`:** menjadi backend suara + telinga (STT) utama untuk Live2D lip-sync dan mode obrolan suara (*hands-free voice companion*).
  - **`koyukimobile` (HP):** memungkinkan **Voice Mode & latihan *kaiwa* bahasa Jepang real-time** saat di jalan pakai headset HP (audio kirim ke PC GPU → diproses Whisper + Ollama + TTS → suara Koyuki balik ke HP).
  - **`koyukistudy-be`:** menggantikan bridge VOICEVOX terpisah menjadi 1 endpoint suara untuk audio flashcard SRS & contoh kalimat JLPT.
  - **`koyukishell`:** opsional notifikasi bersuara / pengingat jadwal dengan suara Koyuki.

### 3. `koyukivault` *(atau `koyukinote`)* — Local-First Second Brain & Encrypted Snippets/`.env` Vault
- **Masalah yang diselesaikan:** Catatan teknis, todo harian, command snippet DevOps, dan file `.env` / konfigurasi pribadi sering tercecer di banyak mesin atau terpaksa ditaruh di cloud pihak ketiga (Notion/1Password).
- **Fitur Utama:**
  - **Markdown Notes & Daily Tasks / Pomodoro:** 100% file lokal tersinkron P2P (delta event log SQLite / CRDT) antar PC, Laptop, dan HP.
  - **Encrypted Developer Vault (AES-256-GCM / Argon2):** simpan command snippet, SSH config notes, dan `.env` project pribadi secara terenkripsi E2EE antar device milik sendiri.
  - **Full-Text & Semantic Index:** otomatis terindeks untuk pencarian instan lintas device.
- **Channel:** `koyuki.vault`
- **Terkait ke mana saja:**
  - **`koyukipet` (Vector DB / RAG):** seluruh catatan non-rahasia otomatis masuk ke Long-Term Memory/RAG `koyukipet`, sehingga kamu bisa tanya *"Koyuki, kemarin aku catat command kubectl apa buat project X?"* (data brankas `.env` terenkripsi **dikecualikan** dari konteks LLM demi keamanan!).
  - **`koyukishell` (Launcher Hyprland):** *Quick Capture* catatan/todo langsung dari launcher `Ctrl+K` tanpa buka aplikasi penuh, plus widget Pomodoro di top bar.
  - **`koyukibridge`:** 1 klik salin snippet dari vault langsung ke Universal Clipboard (`koyuki.clip`).
  - **`koyukimobile` (HP):** baca & tambah catatan/todo saat di jalan (offline-first, otomatis sync saat online).

### 4. `koyukilife` — Private Finance & Habit Tracker (Voice-Logged)
- **Masalah yang diselesaikan:** Aplikasi pencatat keuangan & habit di Play Store penuh iklan, berbayar langganan, atau menyimpan data finansial pribadi di server luar.
- **Fitur Utama:**
  - Pencatatan pemasukan/pengeluaran, kategori budget bulanan, dan grafik cashflow 100% lokal (SQLite + P2P delta sync).
  - Pelacak habit harian (olahraga, jam tidur, target belajar JLPT, target coding) dengan streak & evaluasi mingguan.
  - **Natural Language & Voice Entry:** tidak perlu isi form rumit — cukup ketik atau ucapkan *"beli kopi 25rb pakai QRIS"* → otomatis ter-parse jadi transaksi terstruktur.
- **Channel:** `koyuki.life`
- **Terkait ke mana saja:**
  - **`koyukipet` & `koyukivoice`:** AI mengekstrak transaksi/habit dari chat atau suara (*"Koyuki, catat makan siang 35rb"*) via tool calling `koyuki.tool`, dan bisa memberi ringkasan pengeluaran mingguan atau pengingat habit dengan ekspresi Live2D.
  - **`koyukimobile` (HP):** input tercepat saat habis bayar di luar (offline-first, langsung sinkron ke PC & Laptop via `koyuki`).
  - **`koyukistudy`:** otomatis menandai habit *"Belajar Jepang 30 menit"* selesai begitu target SRS/immersion harian tercapai!
  - **`koyukishell`:** ringkasan ringan habit hari ini di panel kalender/dashboard Hyprland.

### 5. `koyukiops` — Personal DevOps, Homelab, VPS & GPU Monitor
- **Masalah yang diselesaikan:** Sebagai Backend/DevOps Engineer yang punya VPS, container Docker/K8s pribadi, `iroh-relay` sendiri, dan PC GPU di rumah, memantau kesehatan semua infrastruktur dari satu tempat tanpa setup Grafana/Prometheus yang berat untuk pemakaian personal.
- **Fitur Utama:**
  - Monitoring ringan HTTP/TCP healthcheck, Docker containers, systemd services (`koyukid`, `koyukibridge`, `iroh-relay`), disk usage, dan telemetry GPU PC (suhu, VRAM, utilization saat training/Ollama).
  - **Alert Engine:** kirim peringatan instan saat service mati, disk > 90%, atau suhu GPU terlalu tinggi.
  - **Quick Safe Actions:** restart container/service tertentu (allowlisted) atau cek 50 baris log terakhir dari HP/Laptop.
- **Channel:** `koyuki.ops`
- **Terkait ke mana saja:**
  - **`koyuki` (`koyukid` & `deploy/relay`):** memantau kesehatan `iroh-relay` self-hosted, status mesh 3 device, dan terintegrasi dengan `koyuki doctor` & `koyuki backup`.
  - **`koyukishell` (Hyprland):** indikator status hijau/merah mini di top bar + notifikasi desktop saat ada alert server/homelab.
  - **`koyukimobile` (HP):** push notification alert ke Android saat kamu di luar rumah + panel cek log & restart service darurat.
  - **`koyukipet`:** bisa ditanya lewat chat/suara (*"Koyuki, kondisi server & suhu GPU PC gimana?"*) dan memberi peringatan proaktif kalau training selesai atau ada container error.

---

## 4. Kontrak Namespace Channel (`koyukid`)

| Channel | Producer / Consumer | Tujuan |
| :--- | :--- | :--- |
| `koyuki.core.*` | `koyuki` | Internal ping, bench, roster sync |
| `koyuki.sys` | `koyukibridge`, `koyukimobile`, `koyukishell` | CPU, RAM, GPU, disk, baterai, WoL, power control |
| `koyuki.fs` | `koyukibridge`, `koyukimobile`, `koyukipet` | Browse/upload/download file, Koyuki Drop |
| `koyuki.photo` | `koyukibridge`, `koyukimobile` | Galeri foto, thumbnail WebP, LAN auto-backup |
| `koyuki.clip` | `koyukibridge`, `koyukimobile`, `koyukivault` | Universal clipboard (teks/gambar), history, Auto-OTP |
| `koyuki.remote` | `koyukibridge`, `koyukimobile`, `koyukipet` | Screenshot, live screen peek, virtual touchpad/keyboard, media keys |
| `koyuki.app` | `koyukibridge`, `koyukimobile`, `koyukishell` | App list/launch, URL handoff, notif mirror, ring HP |
| `koyuki.tool` | `koyukipet` ↔ seluruh app | Unified JSON RPC tool execution untuk AI assistant |
| `koyuki.ai` | `koyukimobile` / Laptop ↔ `koyukipet` (PC GPU) | Remote AI chat, shared vector memory, vision |
| `koyuki.voice` | `koyukivoice` ↔ `koyukipet`, `koyukimobile`, `koyukistudy` | Unified local TTS (GPT-SoVITS/VOICEVOX/Kokoro) & Whisper STT |
| `koyuki.theme` | `koyukishell` → semua app | Sinkronisasi palet warna wallpaper (`theme.json`) |
| `koyuki.study` | `koyukistudy`, `koyukiwatch`, `koyukiread`, `koyukimobile`, `koyukilife` | SRS delta sync, immersion tracker & 1-click sentence mining |
| `koyuki.watch` | `koyukiwatch`, `koyukiplay`, `koyukimobile` | Media playback state & timestamp handoff |
| `koyuki.game` | `koyukigame`, `koyukimobile`, `koyukishell`, `koyukipet`, `koyukiread` | Game launch/status, P2P save-file sync, & auto Game Mode |
| `koyuki.vault` | `koyukivault`, `koyukipet`, `koyukishell`, `koyukimobile` | Sync catatan, task, snippet, & encrypted `.env` vault |
| `koyuki.life` | `koyukilife`, `koyukipet`, `koyukimobile`, `koyukistudy` | Sync keuangan, habit tracker & voice-logged entries |
| `koyuki.ops` | `koyukiops`, `koyuki`, `koyukishell`, `koyukimobile`, `koyukipet` | Telemetry VPS/homelab/GPU, alert & safe actions |

---

## 5. High-Impact Upgrades (Di Dalam 10 Produk Inti)

1. **Full Voice Mode & Real-Time Japanese *Kaiwa*:** Local STT (`whisper.cpp`) + TTS (`koyukipet`/`koyukivoice`) untuk ngobrol suara natural dari headset HP maupun hotkey Hyprland.
2. **Screen-Aware Vision Companion:** Remote screenshot (`koyukibridge`) + share screenshot HP → Vision LLM lokal (`qwen2.5-vl` / `gemma3`) untuk baca error terminal, dialog VN, atau manga langsung dari layar.
3. **Unified Immersion Loop (`Watch + Read + Study`):** Progres `koyukiwatch` + `koyukiread` + `koyukistudy` menyatu ke 1 dashboard immersion + widget streak `koyukishell` + universal 1-click sentence mining.
4. **Polished Unified Koyuki Dashboard:** 1 bahasa desain Koyuki (`#16202b`, `#22303f`, `#b3bee2`, `#f3c9d2`) untuk Device Radar, Unified File & Photo Grid, dan Activity Timeline.
5. **Self-Hosted Relay (ID/SG) & `koyuki update`:** Jalankan `deploy/relay/` di VPS terdekat (RTT ~15–30ms) + auto-updater dari GitHub Releases.

---

## 6. Roadmap Eksekusi

### Core Wave — Jalur Standar (6 Bulan) / Jalur Cepat (~12 Minggu saat Waktu Luang)

| Fase (6 Bln) | Fast-Track | Fokus Utama | Target Hasil |
| :--- | :--- | :--- | :--- |
| **Bulan 1** | Minggu 1–2 | `koyuki` permanen + `koyukibridge` v0.1 + `koyukimobile` v0.2 | Auto-start 3 device; Universal Clipboard + Auto-OTP + Koyuki Drop + Remote Screenshot + File/Photo Explorer |
| **Bulan 2** | Minggu 3–4 | `koyukibridge` v0.2 + `koyukimobile` v0.3 | Live Screen Peek, Virtual Touchpad/Media Remote, App Launcher, Notif Mirror, WoL, LAN Auto-Backup Foto HP → PC |
| **Bulan 3** | Minggu 5–6 | `koyukipet` ↔ `koyuki` ↔ `koyukimobile` | AI Brain GPU PC (Ollama + Vector Memory + TTS + Vision + Voice STT) bisa diakses & mengeksekusi tool lintas 3 device |
| **Bulan 4** | Minggu 7–8 | Integrasi `koyukishell`, `watch`, `play`, `study` | Widget bar `koyukishell` + sync `theme.json`, 1-click subtitle mining, mobile SRS, media handoff |
| **Bulan 5** | Minggu 9–10 | `koyukiread` (+ Tab Read `koyukimobile`) | Manga (`.cbz`), LN (`.epub`/`.pdf`), VN overlay, GPU MangaOCR, OpenJLPT popup, 1-click SRS mining |
| **Bulan 6** | Minggu 11–12 | `koyukigame` + Hardening | Unified Steam/Epic/Ubisoft/GOG/VN Hub + P2P save sync + Game Mode + `koyuki backup`, `koyuki doctor`, `koyuki update` |

### Expansion Wave — Setelah Core Wave Stabil (Bulan 7+)
Urutan rekomendasi berdasarkan dampak harian:
1. **`koyukivoice`** (memaksimalkan aset `nekopara-datasets-builder` + membuka Full Voice / Kaiwa Mode di seluruh ekosistem)
2. **`koyukivault`** (second brain + encrypted `.env`/snippet vault + RAG `koyukipet`)
3. **`koyukilife`** (voice-logged private finance & habit tracker terhubung ke `koyukipet` & `koyukistudy`)
4. **`koyukiops`** (homelab, VPS, `iroh-relay` & GPU PC monitor dengan alert ke `koyukishell` & `koyukimobile`)
