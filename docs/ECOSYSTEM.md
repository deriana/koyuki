# Koyuki Ecosystem — Master Blueprint & 6-Month Roadmap

> **Scope:** Personal Multi-Device Ecosystem (**PC Windows** + **Laptop Linux Arch/Hyprland** + **HP Android** + future enrolled devices)  
> **Core Principle:** 100% local-first, non-VPN pure P2P (`iroh` QUIC, zero conflict with NetBird & Android VPN slot), zero overlap across repositories.

---

## 1. Final Repository Map (10 Products / 11 Git Repositories)

| # | Product / Repo | Status | Stack | Responsibility |
| :---: | :--- | :---: | :--- | :--- |
| 1 | **[`koyuki`](https://github.com/deriana/koyuki)** | ✅ Live (`v0.3`) | Rust (`iroh`, `axum`, `uniffi`) | **Core P2P Engine** (`koyukid` + `koyuki` CLI + Local IPC + Android FFI) — identity, pairing, allowlist, presence, channel/stream mux |
| 2 | **[`koyukimobile`](https://github.com/deriana/koyukimobile)** | ✅ Live (`v0.1`) | Kotlin + Jetpack Compose + `koyuki-ffi` | **Android Companion App** — embedded P2P node (Foreground Service, no `VpnService`) + Android native tools (storage, `MediaStore` photos, apps, notif/OTP, battery) + mobile UI |
| 3 | **`koyukibridge`** | 🆕 **New Repo #1** | Rust (headless 24/7 + lightweight Web UI) | **Full Remote & Continuity Engine** — Universal Clipboard + Auto-OTP, Koyuki Drop, Cross-Device File & Photo Explorer (+ LAN auto-backup), Remote Screenshot / Live Peek, Virtual Touchpad & Media Remote, App Launcher, System Stats, Notif Mirror, Wake-on-LAN, Theme Sync, & Automations |
| 4 | **[`koyukipet`](https://github.com/deriana/koyukipet)** | ✅ Live | Rust + Tauri v2 + React + Live2D + Ollama | **AI Brain, Memory, TTS & Live2D Companion** — multi-provider AI streaming, `toolLoop`, SQLite + Vector DB long-term memory, TTS, desktop plugins; connects to `koyukid` to control PC/Laptop/HP & serve remote chat from `koyukimobile` |
| 5 | **[`koyukishell`](https://github.com/deriana/koyukishell)** | ✅ Live | QML (Quickshell) | **Hyprland Desktop Shell** — top bar widgets (peer online/offline, HP battery, HP notif, JLPT streak) + wallpaper `theme.json` broadcaster |
| 6 | **[`koyukiplay`](https://github.com/deriana/koyukiplay)** | ✅ Live | C++20, Vulkan, SIMD DSP, C-ABI | **Native Media & Audio DSP Engine** |
| 7 | **[`koyukiwatch`](https://github.com/deriana/koyukiwatch)** | ✅ Live | Rust + Tauri v2 + React | **Desktop Media App** — anime, movies, series, music + cross-device handoff & 1-click subtitle mining to `koyukistudy` |
| 8 | **[`koyukistudy-fe`](https://github.com/deriana/koyukistudy-fe)** · **[`-be`](https://github.com/deriana/koyukistudy-be)** | ✅ Live | React 19 + Go (Gin) + SQLite + OpenJLPT + VOICEVOX | **Offline-First JLPT Japanese Study** — SM-2 SRS, OpenJLPT dictionary, anime/song/manga sentence mining hub |
| 9 | **`koyukiread`** | 🆕 **New Repo #2** | Rust + Tauri v2 + React | **Manga, Light Novel & VN Reader** — `.cbz`/`.epub`/`.pdf` + VN text overlay/hooker + GPU MangaOCR + OpenJLPT popup dictionary + 1-click SRS mining + mobile progress sync |
| 10 | **`koyukigame`** | 🆕 **New Repo #3** | Rust + Tauri v2 + React | **Unified Gaming Hub (ala Playnite/Heroic)** — satukan library **Steam, Epic Games, Ubisoft Connect, GOG, game lokal & VN** di 1 tampilan + cover HD, playtime tracker, P2P save-file sync PC ↔ Laptop, remote launch dari HP, & auto Game Mode |

---

## 2. Channel Namespace Contract (Over `koyukid`)

| Channel | Producer / Consumer | Purpose |
| :--- | :--- | :--- |
| `koyuki.core.*` | `koyuki` | Internal ping, bench, roster sync |
| `koyuki.sys` | `koyukibridge`, `koyukimobile`, `koyukishell` | CPU, RAM, GPU, disk, battery, WoL, power control |
| `koyuki.fs` | `koyukibridge`, `koyukimobile`, `koyukipet` | Browse/upload/download files, Koyuki Drop |
| `koyuki.photo` | `koyukibridge`, `koyukimobile` | Photo gallery listing, WebP thumbnails, LAN auto-backup |
| `koyuki.clip` | `koyukibridge`, `koyukimobile` | Universal clipboard (text/image), history, Auto-OTP |
| `koyuki.remote` | `koyukibridge`, `koyukimobile`, `koyukipet` | Screenshot, live screen peek, virtual touchpad/keyboard, media keys |
| `koyuki.app` | `koyukibridge`, `koyukimobile`, `koyukishell` | App listing/launch, URL handoff, notification mirror, ring phone |
| `koyuki.tool` | `koyukipet` ↔ `koyukibridge` / `koyukimobile` | Unified JSON RPC tool execution for AI assistant |
| `koyuki.ai` | `koyukimobile` / Laptop ↔ `koyukipet` (PC GPU) | Remote AI chat, shared vector memory, & TTS streaming |
| `koyuki.theme` | `koyukishell` → all apps | Wallpaper palette (`theme.json`) synchronization |
| `koyuki.study` | `koyukistudy-be`, `koyukiwatch`, `koyukiread`, `koyukimobile` | SRS delta sync & 1-click sentence mining |
| `koyuki.watch` | `koyukiwatch`, `koyukiplay`, `koyukimobile` | Media playback state & timestamp handoff |
| `koyuki.game` | `koyukigame`, `koyukimobile`, `koyukishell`, `koyukipet` | Game launch/status, P2P save-file sync, & auto Game Mode (DND/click-through) |

---

## 3. 6-Month Execution Roadmap

### Month 1 — Daily Continuity Foundation
- Permanent auto-start `koyukid` on Laptop Linux (`systemd --user`) and PC Windows (Scheduled Task) + 3-device pairing with `koyukimobile`.
- Build **`koyukibridge` v0.1** + **`koyukimobile` v0.2**:
  - Universal Clipboard + **Auto-OTP** (HP → Laptop/PC)
  - **Koyuki Drop** (instant file swap + Android Share Sheet)
  - **Cross-Device File & Photo Explorer** (WebP thumbnails)
  - **Remote Screenshot** & System/Storage Stats

### Month 2 — Full Remote & Smart Background Sync
- **`koyukibridge` v0.2** + **`koyukimobile` v0.3**:
  - Live Screen Peek (2–10 FPS) + remote click/type
  - Virtual Touchpad, Keyboard & Media Remote
  - App List/Launch, URL Handoff, Notification Mirror, Find My Phone (Ring)
  - Wake-on-LAN (PC Windows) & **LAN Auto-Backup** (HP photos → PC disk)

### Month 3 — Cross-Device AI Companion (`koyukipet` + `koyuki`)
- Connect **`koyukipet`** (PC GPU: Ollama + SQLite/Vector Memory + TTS) to `koyukid` Local IPC.
- Allow `koyukipet` `toolLoop` to invoke `koyukibridge` & `koyukimobile` tools across PC, Laptop, and HP (respecting permission guards).
- Add **Koyuki AI** tab in `koyukimobile` to chat/command `koyukipet` from anywhere.

### Month 4 — Existing Ecosystem Integration
- **`koyukishell`:** subscribe to `ws://127.0.0.1:7331/v1/events` for live peer status, HP battery/notifications, JLPT streak, and broadcast `koyuki.theme`.
- **`koyukiwatch` / `koyukiplay` → `koyukistudy`:** 1-click subtitle + audio sentence mining & watch timestamp handoff.
- **`koyukistudy` ↔ `koyukimobile`:** offline-first mobile SRS review synced to PC & Laptop.

### Month 5 — `koyukiread` (Desktop + Mobile Read Tab)
- Build **`koyukiread`** (Rust + Tauri v2 + React): `.cbz`/`.epub`/`.pdf` reader, GPU MangaOCR via `koyuki`, instant OpenJLPT dictionary lookup, 1-click SRS mining, and synced reading progress to `koyukimobile`.

### Month 6 — `koyukigame`, VN Overlay, Hardening & Long-Term Reliability
- Build **`koyukigame`** v0.1: auto-detect & unify Steam, Epic Games, Ubisoft Connect, GOG, and local/VN libraries + cover art + playtime tracker + P2P save-file sync + auto Game Mode (`koyukishell` DND / `koyukipet` click-through).
- Visual Novel text overlay/hooker mode in `koyukiread`.
- **`koyuki backup`** (encrypted scheduled backup of SQLite databases to PC disk) & **`koyuki doctor`** (cross-device health diagnostics).
- Context-aware automation rules (auto-DND when watching/gaming, charge+LAN auto-backup/sync, lock-screen media pause).

---

## 4. High-Impact Upgrades (Within the 10 Core Products)

Upgrade bernilai tinggi yang masuk langsung ke 10 produk inti (tanpa perlu menambah repo baru):

1. **Full Voice Mode & Real-Time Japanese *Kaiwa*:** tambahkan local STT (`whisper.cpp` / Faster-Whisper) di GPU PC berpasangan dengan TTS `koyukipet` (VOICEVOX / GPT-SoVITS) agar bisa ngobrol suara natural dari headset HP (`koyukimobile`) maupun hotkey Hyprland.
2. **Screen-Aware Vision Companion:** hubungkan remote screenshot (`koyukibridge`) + share screenshot HP ke Vision LLM lokal (Ollama `qwen2.5-vl` / `gemma3`) untuk bantu baca error terminal, dialog VN, atau halaman manga langsung dari layar.
3. **Unified Immersion Loop (`Watch + Read + Study`):** progres menonton `koyukiwatch`, membaca `koyukiread`, dan SRS `koyukistudy` menyatu ke 1 statistik immersion harian + widget streak `koyukishell` + universal 1-click sentence mining dari semua sumber.
4. **Polished Unified Koyuki Dashboard:** 1 bahasa desain Koyuki (`#16202b`, `#22303f`, `#b3bee2`, `#f3c9d2`) untuk Device Radar, Unified File & Photo Grid, dan Activity Timeline di `koyukibridge` (PC/Laptop) & `koyukimobile` (HP).
5. **Self-Hosted Relay (ID/SG) & `koyuki update`:** jalankan `deploy/relay/` di VPS terdekat untuk RTT ~15–30ms saat di luar rumah, plus auto-updater dari GitHub Releases.

---

## 5. Fast-Track Sprint Cadence (~12 Weeks when Free Time is Available)

- **Weeks 1–2:** Permanent `koyukid` auto-start (Linux + Windows) + `koyukibridge` v0.1 (Clipboard, Auto-OTP, Koyuki Drop, Remote Screenshot, File/Photo Explorer) + `koyukimobile` v0.2.
- **Weeks 3–4:** Full Remote (`Live Peek`, Virtual Touchpad/Media Remote, App Launcher, Notif Mirror, WoL, LAN Auto-Backup HP → PC).
- **Weeks 5–6:** Connect `koyukipet` (AI + Vector Memory + Voice STT/TTS + Vision) to `koyukid` & `koyukimobile`.
- **Weeks 7–8:** Integrate `koyukishell`, `koyukiwatch`, `koyukiplay`, `koyukistudy` (theme sync, immersion tracker, 1-click mine, mobile SRS).
- **Weeks 9–10:** Build `koyukiread` (Manga/LN/VN + MangaOCR + OpenJLPT).
- **Weeks 11–12:** Build `koyukigame` (Unified Steam/Epic/Ubisoft/GOG/VN Gaming Hub + P2P save sync + Game Mode) + `koyuki backup`, `koyuki doctor`, `koyuki update`, & hardening.

---

## 6. Optional Future Expansion Ideas (Post-Core Backlog)

Hanya dipertimbangkan **setelah 10 produk inti stabil**:
- **`koyukivoice`** — Dedicated local AI Voice Lab (GPT-SoVITS dataset/model manager, Whisper STT, VOICEVOX/Kokoro unified server).
- **`koyukinote` / `koyukivault`** — Local-first encrypted notes, tasks, code snippets & personal `.env` vault ter-sync P2P + RAG `koyukipet`.
- **`koyukilife`** — Personal finance & habit tracker 100% privat (bisa input lewat suara/chat ke Koyuki AI).
- **`koyukiops`** — Personal DevOps/homelab/VPS/Docker monitor dengan alert ke `koyukishell` & `koyukimobile`.

