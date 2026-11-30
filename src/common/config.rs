//! Konfigurasi bersama untuk proses inti dan proses UI.
//! `#[serde(default)]`: setting baru di versi berikutnya tidak membuat config lama ter-reset.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_GOVERNOR_TARGETS: &[&str] = &[
    "tiworker.exe",
    "trustedinstaller.exe",
    "msiexec.exe",
    "searchindexer.exe",
    "searchprotocolhost.exe",
    "searchfilterhost.exe",
    "compattelrunner.exe",
    "mousocoreworker.exe",
    "musnotification.exe",
    "wsappx.exe",
    "edgeupdate.exe",
    "msedgeupdate.exe",
    "googleupdate.exe",
    "braveupdate.exe",
    "onedrivestandaloneupdater.exe",
    "devicecensus.exe",
];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SavedAdapterDns {
    pub alias: String,
    pub guid: String,
    /// DNS statis IPv4 sebelum diubah (kosong = DHCP/otomatis).
    pub v4_static: Vec<String>,
    pub v6_static: Vec<String>,
    /// DNS yang sedang dipakai sebelum diubah (dari DHCP atau statis) - dipakai sebagai upstream.
    pub v4_current: Vec<String>,
    pub v6_current: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct BlockedApp {
    pub name: String,
    pub path: String,
    pub rule: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AppConfig {
    // --- Umum ---
    pub auto_update: bool,
    pub last_update_check: u64,
    pub diagnostics: bool,

    // --- Clipboard ---
    pub clipboard_enabled: bool,
    pub clipboard_max_items: usize,

    // --- CPU ---
    pub governor_enabled: bool,
    pub governor_targets: Vec<String>,
    pub foreground_boost: bool,

    // --- RAM ---
    pub trimmer_enabled: bool,
    pub trim_interval_sec: u64,
    pub trim_threshold_mb: u64,
    pub purge_standby: bool,

    // --- Timer ---
    pub timer_res_enabled: bool,

    // --- DNS ---
    pub dns_enabled: bool,
    pub dns_safe_mode: bool,
    pub dns_use_blocklist_file: bool,
    pub dns_custom_domains: Vec<String>,
    pub dns_saved: Vec<SavedAdapterDns>,

    // --- Nilai asli sebelum diubah WinCore (untuk tombol "Kembalikan") ---
    /// Nama service -> start type asli (2 auto, 3 manual, 4 disabled; 102 = auto delayed).
    pub service_original: BTreeMap<String, u32>,
    /// Nama tweak -> nilai registry asli (-1 = tidak ada).
    pub tweak_original: BTreeMap<String, i64>,

    // --- Firewall ---
    pub firewall_blocked: Vec<BlockedApp>,

    // --- Utilitas ---
    pub extra_index_dir: String,
    pub temp_min_age_hours: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            auto_update: true,
            last_update_check: 0,
            diagnostics: false,
            clipboard_enabled: true,
            clipboard_max_items: 50,
            governor_enabled: false,
            governor_targets: DEFAULT_GOVERNOR_TARGETS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            foreground_boost: false,
            trimmer_enabled: false,
            trim_interval_sec: 300,
            trim_threshold_mb: 1024,
            purge_standby: false,
            timer_res_enabled: false,
            dns_enabled: false,
            dns_safe_mode: true,
            dns_use_blocklist_file: false,
            dns_custom_domains: Vec::new(),
            dns_saved: Vec::new(),
            service_original: BTreeMap::new(),
            tweak_original: BTreeMap::new(),
            firewall_blocked: Vec::new(),
            extra_index_dir: String::new(),
            temp_min_age_hours: 24,
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let path = super::paths::config_path();
        match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|_| {
                // Simpan salinan config rusak supaya tidak hilang diam-diam.
                let _ = std::fs::copy(&path, path.with_extension("toml.rusak"));
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Tulis atomik (file sementara lalu rename) supaya config tidak setengah tertulis.
    pub fn save(&self) -> Result<(), String> {
        let path = super::paths::config_path();
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, s).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    /// Baca versi terbaru dari disk, ubah, lalu simpan. Mengurangi tabrakan tulis antar proses.
    pub fn update<F: FnOnce(&mut AppConfig)>(f: F) -> AppConfig {
        let mut c = Self::load();
        f(&mut c);
        let _ = c.save();
        c
    }

    pub fn governor_target_set(&self) -> std::collections::HashSet<String> {
        self.governor_targets
            .iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    }
}
