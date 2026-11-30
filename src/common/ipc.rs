//! Komunikasi proses UI <-> proses inti lewat named pipe lokal (satu baris JSON per permintaan).
//! Pipe tidak bisa diakses dari jaringan (PIPE_REJECT_REMOTE_CLIENTS) dan namanya per-sesi login.
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "cmd")]
pub enum Request {
    Status { log_since: u64, want_diag: bool },
    Log { msg: String },
    ReloadConfig,
    TrimNow,
    Freeze { pid: u32, name: String },
    Resume { pid: u32 },
    ResumeAll,
    ClipCopy { index: usize },
    ClipDelete { index: usize },
    ClipClear,
    Screenshot { delay_ms: u64 },
    RestoreDns,
    RestartElevated,
    ApplyUpdate { new_exe: String, version: String },
    Quit,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct DnsStatus {
    pub active: bool,
    pub blocked: u64,
    pub forwarded: u64,
    pub failed: u64,
    pub blocklist_size: usize,
    pub upstreams: Vec<String>,
    pub adapters: Vec<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct DiagSample {
    pub t: u64,
    pub core_ws_kb: u64,
    pub core_private_kb: u64,
    pub sys_used_mb: u64,
    pub sys_avail_mb: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct CoreStatus {
    pub version: String,
    pub elevated: bool,
    pub core_pid: u32,
    pub core_ws_kb: u64,
    pub core_private_kb: u64,
    pub uptime_sec: u64,
    pub config_rev: u64,
    pub logs: Vec<(u64, String)>,
    pub clip: Vec<String>,
    pub frozen: Vec<(u32, String)>,
    pub throttled: Vec<(u32, String)>,
    pub boosted: Option<(u32, String)>,
    pub trim_runs: u64,
    pub last_trim: String,
    pub dns: DnsStatus,
    pub timer_active: bool,
    pub diag: Vec<DiagSample>,
    pub update_note: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "res")]
pub enum Response {
    Ok { msg: String },
    Err { msg: String },
    Status(Box<CoreStatus>),
}

pub fn pipe_name() -> String {
    let mut session = 0u32;
    unsafe {
        let _ = windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(
            std::process::id(),
            &mut session,
        );
    }
    format!(r"\\.\pipe\wincore-core-s{}", session)
}

/// Kirim satu permintaan ke proses inti. Memblokir sampai ada jawaban (dipanggil dari thread latar).
pub fn call(req: &Request) -> Result<Response, String> {
    let name = pipe_name();
    let mut last_err = String::new();
    for _ in 0..20 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
        {
            Ok(mut f) => {
                let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
                line.push('\n');
                f.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
                f.flush().map_err(|e| e.to_string())?;
                let mut reader = BufReader::new(f);
                let mut resp = String::new();
                reader.read_line(&mut resp).map_err(|e| e.to_string())?;
                return serde_json::from_str(resp.trim()).map_err(|e| e.to_string());
            }
            Err(e) => {
                // 231 = ERROR_PIPE_BUSY (instance sedang dipakai), 2 = instance berikutnya
                // sedang disiapkan server. Coba lagi sebentar.
                last_err = e.to_string();
                if matches!(e.raw_os_error(), Some(231) | Some(2)) {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                    continue;
                }
                return Err(last_err);
            }
        }
    }
    Err(last_err)
}
