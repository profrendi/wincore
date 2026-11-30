// Menanamkan ikon, manifest (asInvoker, DPI, Win10/11) dan info versi ke wincore.exe.
// Build di Windows (GitHub Actions) WAJIB berhasil: kalau resource gagal dikompilasi,
// build dihentikan supaya manifest tidak hilang diam-diam seperti di v0.2/v0.3.
fn main() {
    println!("cargo:rerun-if-changed=assets/wincore.rc");
    println!("cargo:rerun-if-changed=assets/wincore.manifest");
    println!("cargo:rerun-if-changed=assets/wincore.ico");
    let target_windows = std::env::var("CARGO_CFG_TARGET_OS")
        .map(|t| t == "windows")
        .unwrap_or(false);
    // Hanya kompilasi resource bila host juga Windows (rc.exe tersedia).
    if target_windows && cfg!(windows) {
        embed_resource::compile("assets/wincore.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Gagal menanamkan resource/manifest WinCore");
    }
}
