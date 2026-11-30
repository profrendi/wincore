pub mod calc;
pub mod clipboard;
pub mod defender;
pub mod dns;
pub mod dns_server;
pub mod firewall;
pub mod http;
pub mod launcher;
pub mod privilege;
pub mod procs;
pub mod screenshot;
pub mod services;
pub mod shell;
pub mod tweaks;
pub mod update;
pub mod wmi;

/// Jalankan program konsol tanpa jendela, kembalikan (sukses, stdout+stderr).
pub fn run_hidden(program: &str, args: &[&str]) -> (bool, String) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    match std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            let e = String::from_utf8_lossy(&o.stderr);
            if !e.trim().is_empty() {
                s.push('\n');
                s.push_str(e.trim());
            }
            (o.status.success(), s.trim().to_string())
        }
        Err(e) => (false, e.to_string()),
    }
}

/// Jalankan PowerShell tersembunyi. Hanya dipakai untuk hal yang tidak punya API native
/// (Memory Compression) atau sebagai cadangan bila WMI gagal - selalu atas klik pengguna.
pub fn run_powershell(script: &str) -> (bool, String) {
    run_hidden(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ],
    )
}
