//! Kendali DNS Adblock di proses inti: nyalakan server + arahkan adapter, matikan + kembalikan DNS asli.
use super::state::core;
use crate::sys::dns::{self};
use crate::sys::dns_server::{Blocklist, DnsServer};

fn build_blocklist(custom: &[String], use_file: bool) -> Blocklist {
    let path = crate::common::paths::blocklist_path();
    Blocklist::build(
        custom,
        if use_file && path.exists() {
            Some(path.as_path())
        } else {
            None
        },
    )
}

fn set_error(msg: Option<String>) {
    if let Ok(mut e) = core().dns_error.lock() {
        *e = msg;
    }
}

pub fn enable() {
    let c = core();
    let Ok(_busy) = c.dns_busy.lock() else { return };
    if c.dns.lock().map(|d| d.is_some()).unwrap_or(false) {
        return;
    }
    if !c.elevated {
        set_error(Some("DNS Adblock butuh hak Admin".into()));
        c.update_cfg(|cfg| cfg.dns_enabled = false);
        return;
    }
    let adapters = dns::adapters();
    if adapters.is_empty() {
        set_error(Some("Tidak ada adapter jaringan yang aktif".into()));
        c.update_cfg(|cfg| cfg.dns_enabled = false);
        return;
    }
    // Simpan DNS asli setiap adapter (yang belum tersimpan).
    let cfg = c.update_cfg(|cfg| {
        for a in &adapters {
            if !cfg.dns_saved.iter().any(|s| s.guid == a.guid) {
                cfg.dns_saved.push(dns::snapshot(a));
            }
        }
    });
    let blocklist = build_blocklist(&cfg.dns_custom_domains, cfg.dns_use_blocklist_file);
    let size = blocklist.len();
    let server = match DnsServer::start(
        &dns::upstreams(&cfg.dns_saved),
        blocklist,
        c.dns_stats.clone(),
    ) {
        Ok(s) => s,
        Err(e) => {
            c.log(format!("DNS Adblock gagal start: {}", e));
            set_error(Some(e));
            c.update_cfg(|cfg| cfg.dns_enabled = false);
            return;
        }
    };
    let mut ok = 0;
    for s in cfg
        .dns_saved
        .iter()
        .filter(|s| adapters.iter().any(|a| a.guid == s.guid))
    {
        match dns::point_to_local(s, cfg.dns_safe_mode) {
            Ok(()) => ok += 1,
            Err(e) => c.log(format!("DNS {}: {}", s.alias, e)),
        }
    }
    if ok == 0 {
        server.stop();
        let _ = restore_all_saved();
        set_error(Some("Gagal mengubah DNS adapter".into()));
        c.update_cfg(|cfg| cfg.dns_enabled = false);
        return;
    }
    c.log(format!(
        "DNS Adblock aktif: {} adapter, {} domain diblokir, upstream {}{}",
        ok,
        size,
        server.upstreams().join(", "),
        if cfg.dns_safe_mode {
            " (mode aman)"
        } else {
            ""
        }
    ));
    if let Ok(mut k) = c.dns_blocklist_key.lock() {
        *k = (cfg.dns_custom_domains.clone(), cfg.dns_use_blocklist_file);
    }
    set_error(None);
    if let Ok(mut d) = c.dns.lock() {
        *d = Some(server);
    }
    let _ = crate::sys::run_hidden("ipconfig.exe", &["/flushdns"]);
}

/// Kembalikan semua DNS adapter yang tersimpan. Yang berhasil dihapus dari daftar simpanan.
fn restore_all_saved() -> Result<(), String> {
    let c = core();
    let saved = c.cfg().dns_saved;
    let mut failed = Vec::new();
    let mut errs = Vec::new();
    for s in saved {
        if let Err(e) = dns::restore(&s) {
            errs.push(e);
            failed.push(s);
        }
    }
    c.update_cfg(|cfg| cfg.dns_saved = failed.clone());
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("; "))
    }
}

pub fn disable(reason: &str) {
    let c = core();
    let Ok(_busy) = c.dns_busy.lock() else { return };
    let had_saved = !c.cfg().dns_saved.is_empty();
    // Kembalikan DNS adapter dulu, baru matikan server (supaya tidak ada jeda tanpa DNS).
    let res = restore_all_saved();
    if let Some(server) = c.dns.lock().ok().and_then(|mut d| d.take()) {
        server.stop();
    }
    match res {
        Ok(()) if had_saved => c.log(format!("DNS dikembalikan ke pengaturan asli ({})", reason)),
        Ok(()) => {}
        Err(e) => {
            c.log(format!("Sebagian DNS gagal dikembalikan: {}", e));
            set_error(Some(e));
        }
    }
}

/// Dipanggil saat config berubah atau tiap 30 detik.
pub fn sync() {
    let c = core();
    let cfg = c.cfg();
    let running = c.dns.lock().map(|d| d.is_some()).unwrap_or(false);
    if cfg.dns_enabled && !running {
        enable();
        return;
    }
    if !cfg.dns_enabled {
        if running || !cfg.dns_saved.is_empty() {
            disable("dimatikan");
        }
        return;
    }
    // Berjalan: cek server masih hidup, blocklist berubah, adapter baru.
    let alive = c
        .dns
        .lock()
        .ok()
        .and_then(|d| d.as_ref().map(|s| s.is_alive()))
        .unwrap_or(false);
    if !alive {
        c.log("Server DNS berhenti tak terduga - DNS dikembalikan supaya internet tetap jalan");
        disable("server berhenti");
        c.update_cfg(|cfg| cfg.dns_enabled = false);
        return;
    }
    let key = (cfg.dns_custom_domains.clone(), cfg.dns_use_blocklist_file);
    let changed = c
        .dns_blocklist_key
        .lock()
        .map(|k| *k != key)
        .unwrap_or(false);
    if changed {
        let bl = build_blocklist(&key.0, key.1);
        let n = bl.len();
        if let Ok(d) = c.dns.lock() {
            if let Some(s) = d.as_ref() {
                s.set_blocklist(bl);
            }
        }
        if let Ok(mut k) = c.dns_blocklist_key.lock() {
            *k = key;
        }
        c.log(format!("Blocklist DNS dimuat ulang: {} domain", n));
    }
    // Adapter baru (mis. pindah Wi-Fi ke LAN) -> simpan aslinya lalu arahkan.
    for a in dns::adapters() {
        if !dns::points_to_local(&a) && !cfg.dns_saved.iter().any(|s| s.guid == a.guid) {
            let snap = dns::snapshot(&a);
            if dns::point_to_local(&snap, cfg.dns_safe_mode).is_ok() {
                c.log(format!(
                    "DNS Adblock diterapkan ke adapter baru: {}",
                    a.alias
                ));
                c.update_cfg(|cfg| cfg.dns_saved.push(snap.clone()));
            }
        }
    }
}

pub fn status() -> crate::common::ipc::DnsStatus {
    use std::sync::atomic::Ordering;
    let c = core();
    let d = c.dns.lock();
    let (active, size, ups) = match d.as_ref().ok().and_then(|g| g.as_ref()) {
        Some(s) => (true, s.blocklist_len(), s.upstreams()),
        None => (false, 0, Vec::new()),
    };
    crate::common::ipc::DnsStatus {
        active,
        blocked: c.dns_stats.blocked.load(Ordering::Relaxed),
        forwarded: c.dns_stats.forwarded.load(Ordering::Relaxed),
        failed: c.dns_stats.failed.load(Ordering::Relaxed),
        blocklist_size: size,
        upstreams: ups,
        adapters: c.cfg().dns_saved.iter().map(|s| s.alias.clone()).collect(),
        error: c.dns_error.lock().ok().and_then(|e| e.clone()),
    }
}
