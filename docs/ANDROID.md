# Integrasi Android (`koyuki-ffi` + Kotlin)

`crates/koyuki-ffi` menyediakan binding **UniFFI** agar aplikasi Android **`koyukimobile`** bisa meng-embed engine P2P `koyuki` langsung di dalam proses aplikasi (**tanpa `VpnService`**, sehingga tidak bentrok dengan VPN lain di Android).

## 1. Prasyarat Build Android

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
```

Pastikan `ANDROID_NDK_HOME` sudah mengarah ke Android NDK kamu.

## 2. Compile Shared Library `.so` untuk Android

```bash
# Build native .so ke jniLibs project Android kamu
cargo ndk -t arm64-v8a -t x86_64 -o ../koyukimobile/app/src/main/jniLibs \
  build --release -p koyuki-ffi
```

## 3. Generate Kotlin Bindings

```bash
# Build library host terlebih dahulu untuk ekstraksi metadata UniFFI
cargo build -p koyuki-ffi

cargo run -p koyuki-ffi --bin uniffi-bindgen -- generate \
  --library target/debug/libkoyuki_ffi.so \
  --language kotlin \
  --out-dir ../koyukimobile/app/src/main/java
```

## 4. Pemakaian di Android Foreground Service (Kotlin)

```kotlin
import uniffi.koyuki_ffi.*

val dataDir = File(context.filesDir, "koyuki").absolutePath
val node = KoyukiMobileNode.start(
    dataDir = dataDir,
    deviceName = "hp-android",
    capabilities = listOf("mobile", "photos", "storage"),
    relayUrl = null // atau "https://relay.domainmu.dev"
)

node.setEventListener(object : KoyukiEventListener {
    override fun onMessage(msg: FfiIncomingMessage) {
        // Dispatch ke handler channel: koyuki.fs, koyuki.photo, koyuki.clip, koyuki.app
    }
    override fun onPresence(presence: FfiPeerPresence) {
        // Update status PC Windows & Laptop Linux di UI
    }
})

// Jalankan di background thread / coroutine Dispatchers.IO:
node.waitOnline()
val inviter = node.joinWithTicket(scannedQrTicket)
val ping = node.ping("pc-win")
```

## Catatan Praktis Android (Sideload Pribadi)
- Jalankan `KoyukiMobileNode` di dalam **Foreground Service** (1 notifikasi kecil yang bisa di-minimize) dan masukkan app ke **Unrestricted Battery** agar tetap reachable saat layar mati.
- Karena `koyuki-ffi` berbasis event-driven QUIC (bukan polling), pemakaian baterai saat standby sangat rendah.
