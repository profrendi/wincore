//! CPU Governor (event-driven) + Foreground Boost + Auto Trim.
//! - Governor: tiap 15 detik cek nama proses (murah); proses target yang tidak sedang dipakai
//!   dibatasi SEKALI dan kondisi aslinya disimpan. Begitu proses itu dipakai (jadi jendela aktif)
//!   atau fitur dimatikan / WinCore keluar, kondisinya dikembalikan persis.
//! - Foreground Boost: dipicu event Windows saat jendela aktif berganti (bukan polling).
use super::state::core;
use crate::sys::procs::{self, Action};
use std::sync::atomic::Ordering;

pub fn foreground_pid() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        pid
    }
}

fn own_pids() -> [u32; 2] {
    [std::process::id(), core().ui_pid.load(Ordering::Relaxed)]
}

pub fn on_foreground(pid: u32) {
    let c = core();
    let cfg = c.cfg();
    let Ok(mut g) = c.gov.lock() else { return };

    // 1) Proses yang sedang dibatasi lalu dipakai pengguna -> kembalikan penuh.
    if let Some(saved) = g.throttled.remove(&pid) {
        procs::restore(pid, &saved);
        c.log(format!("Governor: {} dipakai, batasan dilepas", saved.name));
    }

    // 2) Kembalikan prioritas jendela aktif sebelumnya (hanya bila masih nilai dari kita).
    if let Some((old_pid, name, orig)) = g.boosted.take() {
        if old_pid != pid {
            if procs::get_priority(old_pid) == Some(procs::PRIO_ABOVE) {
                let _ = procs::set_priority(old_pid, orig);
            }
        } else {
            g.boosted = Some((old_pid, name, orig));
            return;
        }
    }

    // 3) Naikkan prioritas jendela aktif baru (hanya dari Normal -> Di atas normal).
    if cfg.foreground_boost
        && pid > 4
        && !own_pids().contains(&pid)
        && procs::get_priority(pid) == Some(procs::PRIO_NORMAL)
    {
        {
            let name = procs::list()
                .into_iter()
                .find(|e| e.pid == pid)
                .map(|e| e.name)
                .unwrap_or_default();
            if procs::protection_reason(&name, pid, Action::Tune).is_none()
                && procs::set_priority(pid, procs::PRIO_ABOVE)
            {
                g.boosted = Some((pid, name, procs::PRIO_NORMAL));
            }
        }
    }
}

pub fn scan() {
    let c = core();
    let cfg = c.cfg();
    if !cfg.governor_enabled {
        return;
    }
    let targets = cfg.governor_target_set();
    let fg = foreground_pid();
    let list = procs::list();
    let Ok(mut g) = c.gov.lock() else { return };
    // Buang PID yang sudah mati.
    g.throttled.retain(|pid, s| {
        list.iter()
            .any(|e| e.pid == *pid && e.name.eq_ignore_ascii_case(&s.name))
    });
    for e in &list {
        if e.pid == fg || own_pids().contains(&e.pid) || g.throttled.contains_key(&e.pid) {
            continue;
        }
        if targets.contains(&e.name.to_lowercase()) {
            if let Some(saved) = procs::throttle(e.pid, &e.name) {
                c.log(format!("Governor: {} (PID {}) dibatasi", e.name, e.pid));
                g.throttled.insert(e.pid, saved);
            }
        }
    }
}

pub fn restore_all() {
    let c = core();
    if let Ok(mut g) = c.gov.lock() {
        let n = g.throttled.len();
        for (pid, s) in g.throttled.drain() {
            procs::restore(pid, &s);
        }
        if let Some((pid, _, orig)) = g.boosted.take() {
            if procs::get_priority(pid) == Some(procs::PRIO_ABOVE) {
                let _ = procs::set_priority(pid, orig);
            }
        }
        if n > 0 {
            c.log(format!("Governor: {} proses dikembalikan normal", n));
        }
    }
}

/// Lepas Boost saja (dipakai saat Foreground Boost dimatikan).
pub fn release_boost() {
    if let Ok(mut g) = core().gov.lock() {
        if let Some((pid, _, orig)) = g.boosted.take() {
            if procs::get_priority(pid) == Some(procs::PRIO_ABOVE) {
                let _ = procs::set_priority(pid, orig);
            }
        }
    }
}

/// Trim RAM. `auto`=true bila dipicu ambang RAM. Tidak menyentuh jendela aktif & proses sistem.
pub fn trim(auto: bool) {
    let c = core();
    if c.trim_busy.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let c = core();
        let cfg = c.cfg();
        let before = procs::memory();
        let fg = foreground_pid();
        let mut n = 0usize;
        for e in procs::list() {
            if e.pid == fg || own_pids().contains(&e.pid) {
                continue;
            }
            if procs::protection_reason(&e.name, e.pid, Action::Trim).is_some() {
                continue;
            }
            if procs::detail(e.pid).working_set < 20 * 1024 * 1024 {
                continue;
            }
            if procs::trim(e.pid) {
                n += 1;
            }
        }
        let mut standby = String::new();
        if c.elevated && cfg.purge_standby {
            standby = if procs::purge_standby() {
                ", Standby dikosongkan".into()
            } else {
                ", Standby gagal".into()
            };
        }
        let after = procs::memory();
        let msg = format!(
            "{}Trim {} proses{}: terpakai {} -> {} MB (sementara, terisi lagi saat aplikasi dipakai)",
            if auto { "Auto " } else { "" },
            n,
            standby,
            before.used_mb,
            after.used_mb
        );
        c.log(msg.clone());
        if let Ok(mut l) = c.last_trim.lock() {
            *l = msg;
        }
        c.trim_runs.fetch_add(1, Ordering::Relaxed);
        c.trim_busy.store(false, Ordering::SeqCst);
    });
}

pub fn trim_tick() {
    let cfg = core().cfg();
    if cfg.trimmer_enabled && procs::memory().avail_mb < cfg.trim_threshold_mb {
        trim(true);
    }
}
