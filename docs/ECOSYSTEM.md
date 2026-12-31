# Koyuki Ecosystem — Master Blueprint & 6-Month Roadmap

> **Scope:** Personal Multi-Device Ecosystem (**PC Windows** + **Laptop Linux Arch/Hyprland** + **HP Android** + future enrolled devices)  
> **Core Principle:** 100% local-first, non-VPN pure P2P (`iroh` QUIC, zero conflict with NetBird & Android VPN slot), zero overlap across repositories.

---

## 1. Final Repository Map (9 Products / 10 Git Repositories)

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

### Month 6 — VN Overlay, Hardening & Long-Term Reliability
- Visual Novel text overlay/hooker mode in `koyukiread`.
- **`koyuki backup`** (encrypted scheduled backup of SQLite databases to PC disk) & **`koyuki doctor`** (cross-device health diagnostics).
- Context-aware automation rules (auto-DND when watching, charge+LAN auto-backup/sync, lock-screen media pause).
