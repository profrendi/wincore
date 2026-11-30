## WinCore v0.4.0

Rewrite besar dari v0.2/v0.3 (versi Gemini), dibangun di atas sistem hemat RAM yang sama dengan ZFPlus, Outlook Lite, dan Ovner.

### Arsitektur baru
- **Dua proses dalam satu exe.**
  - Inti di tray: Win32 murni tanpa GPU, sekitar 2–6 MB.
  - Jendela UI: keluar total saat ditutup.
  - Ini memperbaiki bug v0.3: setelah tekan X, jendela tidak bisa dibuka lagi dan "Keluar Total" tidak menutup aplikasi.
- **Berbasis event, bukan polling.** Monitor proses hanya berjalan selama jendela terbuka.
- **Jalan tanpa UAC.** Fitur Admin terkunci dengan label saat dijalankan sebagai pengguna biasa, plus ada tombol "Jalankan sebagai Admin". Sekarang juga bisa dipakai di PC kantor.
- **CRT statis.** Tidak butuh VCRUNTIME140.dll.
- **Manifest wajib tertanam.** Kalau gagal, build dihentikan.
- **Update otomatis dari GitHub Releases** dengan verifikasi SHA-256.

### Perbaikan penting
- **Governor:**
  - Tidak lagi menahan semua proses di atas 35% CPU tanpa pernah melepasnya.
  - Kondisi asli (prioritas, EcoQoS, I/O, affinity) disimpan dan dikembalikan saat proses dipakai, saat fitur dimatikan, atau saat WinCore keluar.
- **Boost jendela aktif:** tidak lagi memaksa "EcoQoS OFF" permanen, dan prioritas asli dikembalikan.
- **Freeze/End Task:** proses penting Windows dilindungi. Semua proses beku di-resume saat WinCore keluar.
- **DNS Adblock:**
  - Buffer 4096 byte + dukungan TCP, juga IPv6 (::1).
  - Upstream memakai DNS asli adapter, bukan 1.1.1.1 yang dipaksakan.
  - DNS asli disimpan lalu dikembalikan persis.
  - Ada mode aman (DNS cadangan), pemulihan otomatis bila server mati, dan opsi `--restore-dns`.
- **Service Guard:** lewat SCM API. Start type asli disimpan dan dikembalikan persis, dengan konfirmasi plus peringatan, misalnya "Spooler = tidak bisa print".
- **Defender:** lewat WMI tanpa PowerShell, dengan cadangan PowerShell bila WMI menolak. Status dibaca ulang setelah diterapkan. Peringatan saat menurunkan perlindungan.
- **Autostart Admin:** tidak lagi berhenti setelah 3 hari, dan tetap jalan saat pakai baterai.
- **Temp Cleaner:** tidak mengikuti junction/symlink, dan hanya menghapus file lama.
- **Launcher:** tanpa `cmd.exe` (aman dari nama file berisi `&`). Aplikasi tidak ikut jalan sebagai Admin.
- **Clipboard:**
  - Berbasis event.
  - Menghormati penanda privasi password manager.
  - Batas ukuran per item.
- **Blokir internet** sekarang ada tombol buka blokir dan daftarnya.
- **Kalkulator** memakai parser penuh, jadi `2+3*4`, `5*-2`, dan `(1+2)*3` benar.
- **Screenshot** mencakup semua monitor dan juga disalin ke clipboard.
- **Config** tidak ter-reset saat versi baru menambah setting.

### Default aman
Semua tweak sistem mati secara default. Yang menyala hanya clipboard dan pengecekan update.
