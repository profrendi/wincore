//! Membuka file/aplikasi dengan aman (tanpa cmd.exe, jadi nama file berisi `&` tidak bisa
//! menjalankan perintah lain). Bila WinCore berjalan sebagai Admin, aplikasi dibuka lewat
//! Explorer supaya TIDAK ikut berjalan dengan hak Admin.
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub fn open(path: &str, elevated: bool) -> Result<(), String> {
    if elevated {
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let explorer = format!(r"{}\explorer.exe", windir);
        return std::process::Command::new(explorer)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let p = crate::common::wide(path);
    let verb = crate::common::wide("open");
    let r = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(p.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err(format!("Gagal membuka (kode {})", r.0 as isize))
    }
}

/// Buka folder di Explorer.
pub fn open_folder(path: &std::path::Path) {
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}
