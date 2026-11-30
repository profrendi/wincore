//! Server named pipe proses inti.
use super::state::core;
use super::{post, WM_APP_QUIT, WM_APP_RELOAD};
use crate::common::ipc::{pipe_name, CoreStatus, Request, Response};
use crate::sys::procs::{self, Action};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::Ordering;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

pub fn spawn() {
    std::thread::spawn(|| {
        let name = crate::common::wide(&pipe_name());
        loop {
            if core().quitting.load(Ordering::Relaxed) {
                return;
            }
            let h = unsafe {
                CreateNamedPipeW(
                    PCWSTR(name.as_ptr()),
                    FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_DUPLEX.0),
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    64 * 1024,
                    64 * 1024,
                    0,
                    None,
                )
            };
            if h == INVALID_HANDLE_VALUE || h.is_invalid() {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
            let connected = unsafe {
                ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
            };
            // File mengambil alih handle dan menutupnya saat di-drop.
            let file = unsafe { std::fs::File::from_raw_handle(h.0 as _) };
            if connected {
                serve(file);
            }
        }
    });
}

fn serve(file: std::fs::File) {
    let Ok(clone) = file.try_clone() else { return };
    let mut reader = BufReader::new(clone).take(1024 * 1024);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let (resp, after) = match serde_json::from_str::<Request>(line.trim()) {
        Ok(req) => handle(req),
        Err(e) => (
            Response::Err {
                msg: format!("Permintaan tidak valid: {}", e),
            },
            None,
        ),
    };
    let mut out = serde_json::to_string(&resp)
        .unwrap_or_else(|_| "{\"res\":\"Err\",\"msg\":\"serialisasi\"}".into());
    out.push('\n');
    let mut f = file;
    let _ = f.write_all(out.as_bytes());
    // Tunggu klien selesai membaca sebelum pipe ditutup.
    let _ = f.sync_all();
    if let Some(msg) = after {
        post(msg);
    }
}

fn ok(msg: impl Into<String>) -> Response {
    Response::Ok { msg: msg.into() }
}
fn err(msg: impl Into<String>) -> Response {
    Response::Err { msg: msg.into() }
}

fn handle(req: Request) -> (Response, Option<u32>) {
    let c = core();
    match req {
        Request::Status {
            log_since,
            want_diag,
        } => (
            Response::Status(Box::new(status(log_since, want_diag))),
            None,
        ),
        Request::Log { msg } => {
            c.log(msg);
            (ok(""), None)
        }
        Request::ReloadConfig => (ok("Config dimuat ulang"), Some(WM_APP_RELOAD)),
        Request::TrimNow => {
            super::governor::trim(false);
            (ok("Trim RAM dijalankan"), None)
        }
        Request::Freeze { pid, name } => {
            if let Some(r) = procs::protection_reason(&name, pid, Action::Freeze) {
                return (err(format!("{} tidak dibekukan: {}", name, r)), None);
            }
            if pid == c.ui_pid.load(Ordering::Relaxed) {
                return (err("Tidak bisa membekukan UI WinCore"), None);
            }
            if procs::suspend(pid) {
                if let Ok(mut f) = c.frozen.lock() {
                    f.insert(pid, name.clone());
                }
                c.log(format!("Freeze: {} (PID {})", name, pid));
                (ok(format!("{} dibekukan", name)), None)
            } else {
                (
                    err(format!(
                        "Gagal membekukan {} (butuh Admin / proses dilindungi)",
                        name
                    )),
                    None,
                )
            }
        }
        Request::Resume { pid } => {
            let name = c
                .frozen
                .lock()
                .ok()
                .and_then(|mut f| f.remove(&pid))
                .unwrap_or_else(|| format!("PID {}", pid));
            if procs::resume(pid) {
                c.log(format!("Resume: {}", name));
                (ok(format!("{} dilanjutkan", name)), None)
            } else {
                (err(format!("Gagal melanjutkan {}", name)), None)
            }
        }
        Request::ResumeAll => {
            super::resume_all_frozen();
            (ok("Semua proses beku dilanjutkan"), None)
        }
        Request::ClipCopy { index } => {
            let text = c.clip.lock().ok().and_then(|h| h.get(index).cloned());
            match text {
                Some(t) if crate::sys::clipboard::set_text(&t) => {
                    (ok("Disalin ke clipboard"), None)
                }
                _ => (err("Gagal menyalin"), None),
            }
        }
        Request::ClipDelete { index } => {
            if let Ok(mut h) = c.clip.lock() {
                h.remove(index);
            }
            (ok(""), None)
        }
        Request::ClipClear => {
            if let Ok(mut h) = c.clip.lock() {
                h.clear();
            }
            (ok("Riwayat clipboard dihapus"), None)
        }
        Request::Screenshot { delay_ms } => {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms.min(5000)));
                super::take_screenshot();
            });
            (ok("Screenshot diambil"), None)
        }
        Request::RestoreDns => {
            std::thread::spawn(|| {
                core().update_cfg(|cfg| cfg.dns_enabled = false);
                super::dnsctl::disable("dipulihkan manual");
            });
            (ok("DNS sedang dikembalikan"), None)
        }
        Request::RestartElevated => match super::relaunch(true, "--elevated-restart --open-ui") {
            Ok(()) => (ok("Memulai ulang sebagai Admin"), Some(WM_APP_QUIT)),
            Err(e) => (err(e), None),
        },
        Request::ApplyUpdate { new_exe, version } => {
            match crate::sys::update::swap_in(std::path::Path::new(&new_exe)) {
                Ok(_) => {
                    match super::relaunch(false, &format!("--after-update {} --open-ui", version)) {
                        Ok(()) => {
                            c.log(format!("Update ke v{} dipasang, memulai ulang", version));
                            (ok("Update dipasang"), Some(WM_APP_QUIT))
                        }
                        Err(e) => (err(e), None),
                    }
                }
                Err(e) => (err(e), None),
            }
        }
        Request::Quit => (ok("Keluar"), Some(WM_APP_QUIT)),
    }
}

fn status(log_since: u64, want_diag: bool) -> CoreStatus {
    let c = core();
    let (ws, private) = procs::mem_of(std::process::id());
    let gov = c.gov.lock();
    let (throttled, boosted) = match &gov {
        Ok(g) => (
            g.throttled
                .iter()
                .map(|(p, s)| (*p, s.name.clone()))
                .collect(),
            g.boosted.as_ref().map(|(p, n, _)| (*p, n.clone())),
        ),
        Err(_) => (Vec::new(), None),
    };
    drop(gov);
    CoreStatus {
        version: crate::common::VERSION.to_string(),
        elevated: c.elevated,
        core_pid: std::process::id(),
        core_ws_kb: ws,
        core_private_kb: private,
        uptime_sec: c.started.elapsed().as_secs(),
        config_rev: c.cfg_rev.load(Ordering::Relaxed),
        logs: c.logs_since(log_since),
        clip: c
            .clip
            .lock()
            .map(|h| {
                h.iter()
                    .map(|s| s.chars().take(160).collect::<String>())
                    .collect()
            })
            .unwrap_or_default(),
        frozen: c
            .frozen
            .lock()
            .map(|f| f.iter().map(|(p, n)| (*p, n.clone())).collect())
            .unwrap_or_default(),
        throttled,
        boosted,
        trim_runs: c.trim_runs.load(Ordering::Relaxed),
        last_trim: c.last_trim.lock().map(|s| s.clone()).unwrap_or_default(),
        dns: super::dnsctl::status(),
        timer_active: c.timer_active.load(Ordering::Relaxed),
        diag: if want_diag {
            c.diag
                .lock()
                .map(|d| d.iter().cloned().collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        },
        update_note: c.update_note.lock().map(|s| s.clone()).unwrap_or_default(),
    }
}
