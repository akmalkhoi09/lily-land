# Lily-Land

Dynamic Island dan Floating Dock bergaya macOS native untuk Windows 11, ditulis penuh dengan Rust menggunakan Direct2D dan `Windows.UI.Composition` (ukuran binary sekitar 3 MB, penggunaan RAM ringan).

## Fitur Utama

- **Dynamic Island**
  - Dua pilihan gaya: `Dynamic Pill` dan `Flush Notch`.
  - Mode tampilan `Kaca` (HostBackdrop Gaussian blur) atau `Solid`.
  - Otomatis mengecil menjadi strip jam `74x22` saat browser dalam mode maximize, dan sembunyi otomatis saat fullscreen.
  - Tombol bisukan mikrofon terpisah di samping Island saat panggilan aktif (Zoom, WhatsApp, Discord, dll.).
- **Musik & Lirik**
  - Deteksi pemutar media lewat Windows SMTC (Spotify, browser, dan pemutar lain).
  - Equalizer live dan lirik sinkron dari LRCLIB dengan cache lokal.
  - Menampilkan `"Lirik tidak ditemukan"` saat lirik belum tersedia atau gagal dimuat.
- **Jadwal Sholat & Cuaca**
  - Jadwal sholat Kemenag (MyQuran API dengan fallback hitungan offline) beserta pengingat dan animasi langit bergerak.
  - Prakiraan cuaca lokal lewat Open-Meteo.
- **Kalender, Fokus & Notifikasi**
  - Kalender Indonesia dengan penanda libur nasional (muncul label `"Libur Nasional: <nama>"` pada tanggal libur) dan catatan tugas harian.
  - Timer Pomodoro di tab Fokus.
  - Banner notifikasi Windows via registrasi Sparse Package.
- **Dock macOS & Kapsul Status**
  - Ikon aplikasi bergaya squircle macOS (Finder, Terminal `>_`, Notes, dan bingkai squircle kaca untuk aplikasi lain) dengan efek zoom hover.
  - Switcher multi-jendela: klik kiri ikon dengan lebih dari 1 jendela untuk memilih jendela lewat popup.
  - Opsi sembunyikan taskbar Windows otomatis memperluas desktop work area ke layar penuh dan memulihkannya kembali saat keluar, panic, toggle off, atau lewat `--restore-taskbar`.
  - Kapsul status kaca di sebelah kanan Dock (`^` tray tersembunyi, Wi-Fi, Bluetooth, Volume, Baterai, Jam & Tanggal) yang membuka System Tray Overflow dan Quick Settings asli Windows 11 tepat di atas kapsul.
- **Dashboard Pengaturan**
  - Jendela pengaturan native Direct2D mengikuti spesifikasi [DESIGN.md](DESIGN.md) (Clearday).

## Cara Install (Windows 11)

Unduh versi terbaru dari [GitHub Releases](https://github.com/akmalkhoi09/lily-land/releases/latest):

- **Installer (direkomendasikan):** unduh `Lily-Land-Setup-v*.exe`, jalankan, lalu ikuti wizard sampai selesai. Tidak memerlukan hak administrator atau VC++ Redistributable.
- **Portable:** unduh `Lily-Land-Portable-v*-win64.zip`, ekstrak ke folder pilihan, lalu jalankan `lily-land.exe`.

> Catatan: jika Windows SmartScreen muncul karena aplikasi belum ditandatangani sertifikat komersial, klik **More info** lalu **Run anyway**.

## Kebutuhan Sistem (Build dari Source)

- Windows 11 (x64)
- Rust toolchain (`cargo`) dan Visual Studio Build Tools (MSVC)

## Cara Build & Jalankan

```powershell
cargo build --release
.\target\release\lily-land.exe
```

## Cara Membuat Release Baru di GitHub

Workflow [release.yml](.github/workflows/release.yml) otomatis menjalankan unit test, build binary static CRT, membuat installer Inno Setup `.exe`, arsip portable `.zip`, dan `SHA256SUMS.txt` saat tag `v*` di-push:

```powershell
git tag v0.1.0
git push origin v0.1.0
```

Bisa juga dipicu manual lewat tab **Actions > Release > Run workflow** di GitHub.

### Flag CLI

| Flag | Fungsi |
|------|--------|
| `--minimized` | Menjalankan Lily-Land di background tray tanpa membuka Dashboard |
| `--restore-taskbar` | Memulihkan taskbar Windows dan desktop work area secara instan jika proses pernah ditutup paksa |

### Shortcut Keyboard

- `Win + Alt + I`: buka atau tutup Dynamic Island
- `Esc`: tutup Island atau batalkan fokus input

## Izin Notifikasi Windows (Opsional)

Agar Lily-Land dapat membaca banner notifikasi Windows, jalankan salah satu skrip berikut sekali, lalu tutup dan buka ulang `lily-land.exe`:

- `packaging\Daftar-Notifikasi.cmd`
- atau `packaging\register-sparse-package.ps1`

## Lokasi Konfigurasi & Cache

- Konfigurasi: `%APPDATA%\LilyLand\config.toml`
- Tugas kalender: `%APPDATA%\LilyLand\tasks.json`
- Cache lirik, jadwal sholat, dan cuaca: `%LOCALAPPDATA%\LilyLand\cache\`

## Struktur Proyek

```text
src/
  main.rs          Entry point, single-instance guard, panic hook pemulih taskbar
  config.rs        Konfigurasi TOML dan file watcher
  events.rs        Tipe event dan command antar service & UI
  services/        SMTC, lirik, jadwal sholat, cuaca, kalender, notifikasi, kontrol, dock, fullscreen
  state/           State Dynamic Island, Dock, dan animasi spring
  ui/              Direct2D renderer, Windows.UI.Composition glass backdrop, Dock, Dashboard, tray
packaging/         Manifest MSIX/Sparse Package dan skrip registrasi notifikasi
```

## Pengujian

```powershell
cargo test
```

## Lisensi

MIT
