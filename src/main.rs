//! WinCore - pengoptimal RAM/CPU Windows 10/11.
//! Satu exe, dua peran:
//!   wincore.exe            -> proses inti (ikon tray, sangat hemat RAM) + buka jendela
//!   wincore.exe --ui       -> jendela UI (proses terpisah, keluar total saat ditutup)
//!   wincore.exe --autostart -> proses inti tanpa membuka jendela (dipakai saat login)
//!   wincore.exe --restore-dns -> darurat: kembalikan DNS asli tanpa menjalankan WinCore
#![windows_subsystem = "windows"]

mod common;
mod core;
mod sys;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    if has("--ui") {
        ui::run();
        return;
    }
    if has("--restore-dns") {
        emergency_restore_dns();
        return;
    }
    let after_update = args
        .iter()
        .position(|a| a == "--after-update")
        .and_then(|i| args.get(i + 1).cloned());
    let special = has("--autostart") || after_update.is_some() || has("--elevated-restart");
    core::run(core::Args {
        open_ui: has("--open-ui") || !special,
        wait_mutex: has("--elevated-restart") || after_update.is_some(),
        after_update,
    });
}

/// Kembalikan DNS adapter yang pernah diubah WinCore (mis. bila WinCore sudah dihapus/rusak).
fn emergency_restore_dns() {
    if !sys::privilege::is_elevated() {
        let _ = core::relaunch_standalone_admin("--restore-dns");
        return;
    }
    let cfg = common::config::AppConfig::load();
    let mut msg = String::new();
    if cfg.dns_saved.is_empty() {
        msg.push_str("Tidak ada DNS yang perlu dikembalikan.");
    } else {
        for s in &cfg.dns_saved {
            match sys::dns::restore(s) {
                Ok(()) => msg.push_str(&format!("{}: dikembalikan\n", s.alias)),
                Err(e) => msg.push_str(&format!("{}: gagal ({})\n", s.alias, e)),
            }
        }
        common::config::AppConfig::update(|c| {
            c.dns_enabled = false;
            c.dns_saved.clear();
        });
    }
    ui::message_box("WinCore - Pulihkan DNS", &msg);
}
