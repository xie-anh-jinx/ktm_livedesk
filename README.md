# LiveDesk — Reachy Mini Native Windows Live Wallpaper

Aplikasi Windows Live Wallpaper native berbasis **Tauri v2 (Rust + HTML/JS vanilla)** dengan karakter interaktif **Reachy Mini**.

## Fitur Utama
- **Win32 `WorkerW` Wallpaper Engine (`src-tauri/src/wallpaper.rs`)**: Menempelkan WebView2 Tauri tepat di belakang ikon desktop Windows (`SHELLDLL_DefView`) dengan ukuran DPI-aware penuh pada monitor utama dan pembersihan parent + refresh wallpaper saat keluar.
- **Global Desktop Bridge (`src-tauri/src/desktop_bridge.rs`)**:
  - Pelacakan kursor global (~60Hz) melalui `GetCursorPos` -> event `desktop-cursor`.
  - Deteksi klik area desktop (`Progman`, `WorkerW`, `SHELLDLL_DefView`, `SysListView32`) via `WH_MOUSE_LL` -> event `desktop-click`.
  - Deteksi idle sistem via `GetLastInputInfo` -> event `desktop-idle`.
- **WASAPI System Audio Loopback (`src-tauri/src/audio.rs`)**: Menangkap audio sistem Windows secara real-time, menghitung 128 band spektrum FFT (30 FPS), dan mengirimkannya ke `window.livelyAudioListener(audioArray)`.
- **Now Playing Metadata via Windows SMTC (`src-tauri/src/smtc.rs`)**: Memantau lagu dari Spotify, browser, atau pemutar media Windows dan mengirim `{ Title, Artist }` ke `window.livelyCurrentTrack(json)`.
- **System Tray (`src-tauri/src/tray.rs`)**: Menu *Ganti Ekspresi Bot*, *Pause / Resume Animasi*, *Tampilkan / Sembunyikan Kontrol*, *Start with Windows* (Registry `HKCU\...\Run`), *Restart Wallpaper Attachment*, dan *Keluar*.

## Menjalankan & Build (Windows)
Pastikan Rust (`>= 1.92` / `stable`) dan Tauri CLI (`cargo install tauri-cli --version "^2"`) sudah terpasang, lalu jalankan di dalam direktori `livedesk/`:

```bash
# Mode development
cargo tauri dev

# Build executable & installer Windows (.exe / .msi / NSIS)
cargo tauri build
```

Tekan tombol **`H`** (atau gunakan menu System Tray) untuk menampilkan/menyembunyikan dock kontrol bawah.
