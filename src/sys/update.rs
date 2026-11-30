//! Pembaruan dari GitHub Releases: unduh wincore.exe + wincore.exe.sha256, cek SHA-256, lalu tukar file.
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize, Debug, Clone)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize, Debug, Clone)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Default)]
pub struct Available {
    pub version: String,
    pub notes: String,
    exe_url: String,
    sha_url: String,
}

/// Cek rilis terbaru. Ok(None) bila sudah versi terbaru.
pub fn check() -> Result<Option<Available>, String> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        crate::common::REPO
    );
    let body = super::http::get(&url, 2 * 1024 * 1024)?;
    let rel: Release =
        serde_json::from_slice(&body).map_err(|e| format!("Format rilis tidak dikenal: {}", e))?;
    let ver = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    if !crate::common::version_newer(&ver, crate::common::VERSION) {
        return Ok(None);
    }
    let find = |n: &str| {
        rel.assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(n))
            .map(|a| a.browser_download_url.clone())
    };
    let exe_url = find("wincore.exe").ok_or("Rilis tidak berisi wincore.exe")?;
    let sha_url = find("wincore.exe.sha256").ok_or("Rilis tidak berisi wincore.exe.sha256")?;
    Ok(Some(Available {
        version: ver,
        notes: rel.body,
        exe_url,
        sha_url,
    }))
}

/// Unduh dan verifikasi. Hasilnya `wincore.new.exe` di folder exe.
pub fn download(av: &Available) -> Result<std::path::PathBuf, String> {
    let dir = crate::common::paths::exe_dir();
    if !crate::common::paths::dir_writable(&dir) {
        return Err("Folder WinCore tidak bisa ditulis (butuh Admin untuk update)".into());
    }
    let sha_txt = String::from_utf8_lossy(&super::http::get(&av.sha_url, 4096)?).to_string();
    let expected = sha_txt
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    if expected.len() != 64 {
        return Err("File SHA-256 tidak valid".into());
    }
    let data = super::http::get(&av.exe_url, 64 * 1024 * 1024)?;
    let got = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>();
    if got != expected {
        return Err("SHA-256 tidak cocok - unduhan dibatalkan".into());
    }
    if data.len() < 2 || &data[..2] != b"MZ" {
        return Err("File unduhan bukan program Windows".into());
    }
    let path = dir.join("wincore.new.exe");
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Tukar exe yang sedang berjalan dengan versi baru (exe yang berjalan boleh di-rename di Windows).
pub fn swap_in(new_exe: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let cur = crate::common::paths::exe_path();
    let old = cur.with_file_name("wincore.old.exe");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&cur, &old).map_err(|e| format!("Gagal memindah exe lama: {}", e))?;
    if let Err(e) = std::fs::rename(new_exe, &cur) {
        let _ = std::fs::rename(&old, &cur);
        return Err(format!("Gagal memasang exe baru: {}", e));
    }
    Ok(cur)
}

/// Hapus sisa exe lama setelah update (dipanggil saat start).
pub fn cleanup_old() {
    let old = crate::common::paths::exe_path().with_file_name("wincore.old.exe");
    for _ in 0..5 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}
