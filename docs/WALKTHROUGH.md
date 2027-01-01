# Koyuki Walkthrough (Panduan Santai Memahami Kode)

Dokumen ini menjelaskan cara kerja `koyuki` dengan bahasa sehari-hari supaya kamu tidak perlu membaca file ratusan baris satu per satu.

---

## 1. Gambaran Besar: Apa yang Dilakukan `koyuki`?

Bayangkan `koyuki` itu seperti **kurir pribadi antar-perangkatmu** (PC Windows, Laptop Linux, HP Android).

Ia cuma punya **3 tugas**:
1. **Kenalan & Cek Keamanan:** Tiap device punya KTP digital (`identity.key`) dan daftar teman terpercaya (`peers.json`). Device asing langsung ditolak.
2. **Cari Jalan Tercepat:** Kalau lagi 1 WiFi, kirim langsung lewat LAN. Kalau beda jaringan, coba tembus langsung lewat internet. Kalau mentok firewall, lewat relay terenkripsi. Semua otomatis, tanpa bikin VPN baru (jadi aman bareng NetBird).
3. **Buka Pintu untuk App Lain (`koyukid`):** App lain (`koyukibridge`, `koyukishell`, `koyukipet`, dll.) tidak perlu pusing soal jaringan. Mereka cukup ngobrol ke `koyukid` di komputer yang sama lewat alamat lokal (`127.0.0.1:7331` / Unix Socket / Windows Named Pipe), atau lewat `koyuki-ffi` di Android.

---

## 2. Peta Folder & File (Mana yang Besar & Apa Isinya)

Ada beberapa file di repo ini yang memang panjang ("all-in-one" untuk satu tugas). Ini panduan cepatnya supaya kamu tahu harus buka yang mana:

| Folder / File | Ukuran | Isinya (Bahasa Simpel) |
| :--- | :---: | :--- |
| `crates/koyuki-proto/src/lib.rs` | ~370 baris | **Format Surat:** Bentuk data pesan, tiket pairing `koyuki1:...`, dan info device. |
| `crates/koyuki-core/src/storage.rs` | ~415 baris | **Laci Penyimpanan:** Baca/tulis `identity.key`, `config.toml`, `peers.json`, dan `ipc.token`. |
| `crates/koyuki-core/src/node.rs` | ~930 baris | **Otak Jaringan (file terbesar):** Menghidupkan `iroh`, terima/tolak koneksi, pairing, ping, bench, kirim pesan, kirim stream file, dan sebar daftar teman. |
| `crates/koyuki-ipc/src/server.rs` | ~600 baris | **Pintu Lokal (`koyukid`):** Server HTTP/WebSocket lokal + Unix Socket + Windows Named Pipe agar app lain bisa numpang. |
| `crates/koyuki-ipc/src/client.rs` | ~240 baris | **SDK Pembantu (Rust):** Dipakai oleh `koyuki` CLI dan nanti `koyukibridge` untuk ngobrol ke `koyukid`. |
| `crates/koyukid/src/main.rs` | ~106 baris | **Program Background:** Menyalakan `node.rs` + `server.rs` dan menunggu sampai dimatikan. |
| `crates/koyuki-cli/src/main.rs` | ~640 baris | **Perintah Terminal (`koyuki`):** Semua subcommand (`init`, `pair`, `join`, `peers`, `ping`, `doctor`, `backup`, dll.). |
| `crates/koyuki-ffi/src/lib.rs` | ~580 baris | **Jembatan Android:** Membungkus `node.rs` supaya bisa dipanggil dari Kotlin di `koyukimobile`. |

---

## 3. Alur Kerja Sehari-hari (Step-by-Step)

### A. Pertama Kali Nyalakan Device
1. Kamu jalankan `koyuki init --name pc-win`.
2. `storage.rs` membuat kunci unik (`identity.key`), config (`config.toml`), daftar teman kosong (`peers.json`), dan token lokal (`ipc.token`).
3. Kamu jalankan `koyukid` -> ia menyalakan mesin jaringan (`node.rs`) dan membuka pintu lokal (`server.rs`).

### B. Menghubungkan Device Baru (`pair` → `join`)
1. Di PC: `koyuki pair` -> membuat tiket sekali pakai (`koyuki1:...`) + QR code yang berlaku 120 detik.
2. Di Laptop/HP: `koyuki join koyuki1:...` -> menyambung ke PC, tukar identitas, lalu dua-duanya saling simpan ke `peers.json`.
3. Kalau sudah ada device ke-3, `node.rs` otomatis menyebarkan info device baru itu ke teman-teman lain (*roster sync*).

### C. Bagaimana `koyukibridge` / App Lain Numpang di Atasnya
1. `koyukibridge` jalan di device yang sama dengan `koyukid`.
2. Ia baca token dari `ipc.token`, lalu pakai `IpcClient` (`koyuki-ipc/src/client.rs`):
   - **Kirim pesan kecil** (clipboard, notif, perintah): `send_message()` -> `POST /v1/peers/{peer}/channels/{channel}/msg`.
   - **Dengar pesan & status online masuk**: `subscribe_events()` -> `WS /v1/events`.
   - **Kirim file/foto/stream besar**: `open_stream()` / `accept_stream()` -> langsung dialirkan lewat QUIC tanpa memenuhi RAM.
3. Di Android (`koyukimobile`), alurnya sama, bedanya ia memanggil `KoyukiMobileNode` lewat `koyuki-ffi` langsung di dalam proses aplikasi.

---

## 4. Status Saat Ini
- **Core engine:** Siap (`v0.3`), test lokal (`cargo test --workspace`) lulus semua, `IpcClient` sudah mendukung `127.0.0.1:7331` + Unix Socket (`from_unix_socket`) + Windows Named Pipe (`from_named_pipe`), dan paket binary Windows sudah ada di `d:\coding\dist\koyuki-windows-x86_64.zip`.
- **Belum dilakukan:** `git push` ke GitHub (untuk trigger build Linux & Android APK di GitHub Actions), `koyuki update`, serta uji koneksi nyata antar 3 device.
