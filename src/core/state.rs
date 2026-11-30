//! State global proses inti.
use crate::common::config::AppConfig;
use crate::common::ipc::DiagSample;
use crate::sys::dns_server::{DnsServer, Stats};
use crate::sys::procs::Saved;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[derive(Default)]
pub struct GovState {
    pub throttled: HashMap<u32, Saved>,
    /// (pid, nama, prioritas asli) proses jendela aktif yang sedang dinaikkan.
    pub boosted: Option<(u32, String, u32)>,
}

pub struct Core {
    pub elevated: bool,
    pub started: Instant,
    pub cfg: Mutex<AppConfig>,
    pub cfg_rev: AtomicU64,
    logs: Mutex<VecDeque<(u64, String)>>,
    log_seq: AtomicU64,
    pub clip: Mutex<VecDeque<String>>,
    pub frozen: Mutex<BTreeMap<u32, String>>,
    pub gov: Mutex<GovState>,
    pub trim_runs: AtomicU64,
    pub trim_busy: AtomicBool,
    pub last_trim: Mutex<String>,
    pub dns: Mutex<Option<DnsServer>>,
    pub dns_stats: Arc<Stats>,
    pub dns_error: Mutex<Option<String>>,
    pub dns_busy: Mutex<()>,
    /// (domain kustom, pakai file) yang sedang dimuat server DNS.
    pub dns_blocklist_key: Mutex<(Vec<String>, bool)>,
    pub timer_active: AtomicBool,
    pub diag: Mutex<VecDeque<DiagSample>>,
    pub update_note: Mutex<String>,
    pub update_busy: AtomicBool,
    pub hwnd: AtomicIsize,
    pub ui_pid: AtomicU32,
    pub quitting: AtomicBool,
    pub balloon: Mutex<Option<(String, String)>>,
}

static CORE: OnceLock<Core> = OnceLock::new();

pub fn init(elevated: bool, cfg: AppConfig) {
    let _ = CORE.set(Core {
        elevated,
        started: Instant::now(),
        cfg: Mutex::new(cfg),
        cfg_rev: AtomicU64::new(1),
        logs: Mutex::new(VecDeque::new()),
        log_seq: AtomicU64::new(0),
        clip: Mutex::new(VecDeque::new()),
        frozen: Mutex::new(BTreeMap::new()),
        gov: Mutex::new(GovState::default()),
        trim_runs: AtomicU64::new(0),
        trim_busy: AtomicBool::new(false),
        last_trim: Mutex::new(String::new()),
        dns: Mutex::new(None),
        dns_stats: Arc::new(Stats::default()),
        dns_error: Mutex::new(None),
        dns_busy: Mutex::new(()),
        dns_blocklist_key: Mutex::new((Vec::new(), false)),
        timer_active: AtomicBool::new(false),
        diag: Mutex::new(VecDeque::new()),
        update_note: Mutex::new(String::new()),
        update_busy: AtomicBool::new(false),
        hwnd: AtomicIsize::new(0),
        ui_pid: AtomicU32::new(0),
        quitting: AtomicBool::new(false),
        balloon: Mutex::new(None),
    });
}

pub fn core() -> &'static Core {
    CORE.get().expect("core belum diinisialisasi")
}

impl Core {
    pub fn log(&self, msg: impl Into<String>) {
        let seq = self.log_seq.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut l) = self.logs.lock() {
            l.push_back((
                seq,
                format!("[{}] {}", crate::common::local_hms(), msg.into()),
            ));
            while l.len() > 300 {
                l.pop_front();
            }
        }
    }

    pub fn logs_since(&self, since: u64) -> Vec<(u64, String)> {
        self.logs
            .lock()
            .map(|l| l.iter().filter(|(s, _)| *s > since).cloned().collect())
            .unwrap_or_default()
    }

    pub fn cfg(&self) -> AppConfig {
        self.cfg.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// Ubah config dari proses inti (baca disk terbaru -> ubah -> simpan) dan beri tahu UI.
    pub fn update_cfg<F: FnOnce(&mut AppConfig)>(&self, f: F) -> AppConfig {
        let c = AppConfig::update(f);
        if let Ok(mut g) = self.cfg.lock() {
            *g = c.clone();
        }
        self.cfg_rev.fetch_add(1, Ordering::Relaxed);
        c
    }

    pub fn reload_cfg(&self) -> AppConfig {
        let c = AppConfig::load();
        if let Ok(mut g) = self.cfg.lock() {
            *g = c.clone();
        }
        self.cfg_rev.fetch_add(1, Ordering::Relaxed);
        c
    }
}
