//! Lokasi file. Portable: data disimpan di sebelah wincore.exe bila foldernya bisa ditulis,
//! kalau tidak (misal di Program Files) pindah ke %LOCALAPPDATA%\WinCore.
use std::path::PathBuf;
use std::sync::OnceLock;

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("wincore.exe"))
}

pub fn exe_dir() -> PathBuf {
    exe_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn dir_writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(format!(".wincore_write_test_{}", std::process::id()));
    match std::fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn data_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let exe = exe_dir();
        if dir_writable(&exe) {
            return exe;
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let d = base.join("WinCore");
        let _ = std::fs::create_dir_all(&d);
        d
    })
    .clone()
}

pub fn config_path() -> PathBuf {
    data_dir().join("wincore_config.toml")
}

pub fn screenshot_dir() -> PathBuf {
    let d = data_dir().join("screenshots");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn blocklist_path() -> PathBuf {
    data_dir().join("blocklist.txt")
}
