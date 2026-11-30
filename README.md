# WinCore

Pengoptimal RAM/CPU untuk **Windows 10 dan 11**, ditulis dengan Rust. Portable, satu file `wincore.exe`, tanpa installer, tanpa Visual C++ Redistributable.

## Cara kerja hemat RAM

WinCore memakai sistem yang sama dengan ZFPlus, Outlook Lite, dan Ovner: bagian yang berat hanya hidup saat dibutuhkan.

| Bagian | Kapan hidup | Perkiraan RAM |
|---|---|---|
| **Inti** (ikon tray, Win32 murni, tanpa GPU) | Selalu | ± 2–6 MB |
| **Jendela** (egui) | Hanya saat dibuka | ± 35–60 MB, **dilepas total saat ditutup** |

- Menutup jendela (X) = proses jendela keluar total; yang tersisa hanya inti di tray.
- Inti berbasis event: pergantian jendela aktif (WinEvent), clipboard (WM_CLIPBOARDUPDATE), timer jarang. Tidak ada polling cepat.
- Inti berjalan dengan prioritas CPU dan memori rendah, lalu melepas memorinya sendiri setelah jendela ditutup.
- Angka sebenarnya bisa diukur di tab **Diagnostik & Log**, lewat tombol **Salin laporan performa**.

## Admin atau tanpa Admin

WinCore berjalan **tanpa UAC** (`asInvoker`). Fitur yang butuh hak Admin tetap terlihat, tapi terkunci dengan label 🔒. Tombol **Jalankan sebagai Admin** tersedia kalau akunmu bisa menjadi Admin.

| Fitur | Tanpa Admin | Admin |
|---|---|---|
| Task Manager (CPU, memori private, thread, prioritas) | ✓ | ✓ |
| Trim / Freeze / Batasi / Prioritas / End Task | Proses milikmu saja | Semua proses (kecuali yang dilindungi) |
| CPU Governor + Boost jendela aktif | Proses milikmu saja | ✓ |
| Auto Trim RAM | ✓ | ✓ + kosongkan Standby List |
| Clipboard, Launcher, Kalkulator, Screenshot | ✓ | ✓ |
| Bersihkan Temp | %TEMP% milikmu | + Windows\Temp |
| Autostart | Registry Run (pengguna) | Task Scheduler (hak tertinggi) |
| Power Plan | ✓ (kecuali dikunci kebijakan IT) | ✓ |
| Defender | Lihat status | Lihat + ubah + exclusion |
| Service Guard | Lihat status | Matikan / kembalikan |
| DNS Adblock, Blokir internet per aplikasi, Memory Compression, tweak registry | – | ✓ |

## Pengaman

- **Semua bisa dimatikan.** Setiap perubahan sistem menyimpan nilai aslinya dan bisa dikembalikan dengan satu klik: service, tweak registry, DNS adapter, dan aturan firewall.
- **Keluar dari WinCore mengembalikan semua perubahan sementara:** proses beku dilanjutkan, batasan Governor dilepas, DNS dikembalikan.
- **Proses penting dilindungi.** Windows (csrss, dwm, lsass, svchost, explorer, dll.) tidak bisa di-Freeze atau di-End Task.
- **DNS Adblock punya mode aman.** DNS asli dipasang sebagai cadangan, jadi internet tetap jalan walau WinCore crash. Pemulihan darurat tanpa WinCore berjalan:

  ```
  wincore.exe --restore-dns
  ```

- **Temp Cleaner** hanya menghapus file yang lebih tua dari batas umur, dan tidak pernah mengikuti junction/symlink.
- **Launcher** membuka aplikasi tanpa `cmd.exe`. Saat WinCore berjalan sebagai Admin, aplikasi dibuka lewat Explorer supaya tidak ikut mendapat hak Admin.
- **Defender** dibaca dan diubah lewat WMI, tanpa PowerShell, supaya tidak memicu lonjakan CPU MsMpEng.

## Jujur soal angka

- **Trim RAM / Purge Standby:** angka "terpakai" turun sementara, lalu terisi lagi saat aplikasi dipakai. Berguna saat RAM benar-benar hampir penuh, bukan untuk dipakai terus-menerus.
- **Timer 0,5 ms:** sejak Windows 10 versi 2004 hanya berlaku per proses. Efeknya ke aplikasi lain hampir tidak ada.
- **Mematikan WSearch, SysMain, dan DiagTrack:** hemat sekitar 40–130 MB permanen, dengan konsekuensi yang dijelaskan di aplikasi.

## Pemakaian

1. Unduh `wincore.exe` dari [Releases](https://github.com/profrendi/wincore/releases), taruh di folder mana saja (misalnya `D:\Apps\WinCore`).
2. Jalankan. Ikon muncul di tray. Klik ikon untuk membuka jendela, klik kanan untuk menu.
3. Config tersimpan di `wincore_config.toml` di sebelah exe. Kalau foldernya tidak bisa ditulis, config disimpan di `%LOCALAPPDATA%\WinCore`.

Update otomatis: inti mengecek GitHub Releases sekali sehari, mengunduh `wincore.exe`, mencocokkan SHA-256, lalu memasangnya dan memulai ulang. Fitur ini bisa dimatikan di tab **Tentang & Update**.

| Argumen | Fungsi |
|---|---|
| *(tanpa argumen)* | Jalankan inti + buka jendela |
| `--autostart` | Jalankan inti saja, tanpa jendela (dipakai saat login) |
| `--restore-dns` | Darurat: kembalikan DNS asli |

## Build

GitHub Actions (`.github/workflows/build.yml`) menjalankan clippy, tes, dan build di Windows. Rilis baru otomatis dibuat setiap kali versi di `Cargo.toml` naik.

```
cargo build --release
```
