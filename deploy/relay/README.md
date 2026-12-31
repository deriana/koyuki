# Optional Self-Hosted `iroh-relay` for Koyuki

Secara default, `koyuki` menggunakan relay publik E2EE milik `iroh` sehingga langsung jalan tanpa VPS.
Jika kamu ingin 100% self-hosted relay di VPS sendiri (mis. region Indonesia/Singapura agar RTT makin rendah):

1. Buat `deploy/relay/relay.toml` di VPS kamu:
   ```toml
   enable_relay = true
   http_bind_addr = "[::]:80"
   https_bind_addr = "[::]:443"

   [tls]
   cert_mode = "LetsEncrypt"
   hostname = "relay.domainmu.dev"
   contact = "email@domainmu.dev"
   prod_tls = true
   cert_dir = "/var/lib/iroh-relay/certs"
   ```
2. Jalankan:
   ```bash
   docker compose up -d
   ```
3. Arahkan tiap device Koyuki ke relay milikmu di `config.toml` (`~/.config/koyuki/config.toml` atau `%APPDATA%\koyuki\config.toml`):
   ```toml
   relay_url = "https://relay.domainmu.dev"
   ```

Semua trafik tetap **End-to-End Encrypted (TLS 1.3 + Ed25519)** — relay tidak bisa membaca isi pesan maupun file.
