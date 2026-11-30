//! Microsoft Defender lewat WMI (ROOT\Microsoft\Windows\Defender) - tanpa PowerShell.
//! Bila WMI menolak, ada cadangan PowerShell (tercatat di log). Setelah mengubah, status selalu
//! dibaca ulang supaya yang tampil adalah kondisi asli Windows (Tamper Protection bisa menolak diam-diam).
use super::wmi::{self, Wmi};
use windows::core::VARIANT;

const NS: &str = r"ROOT\Microsoft\Windows\Defender";

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub antivirus_enabled: bool,
    pub realtime_enabled: bool,
    pub tamper_protected: bool,
    pub scan_cpu_limit: u32,
    pub low_cpu_priority: bool,
    pub throttle_scheduled_only: bool,
    pub disable_archive_scanning: bool,
    pub disable_behavior_monitoring: bool,
    pub exclusions: Vec<String>,
    /// Windows menyembunyikan daftar exclusion untuk non-admin.
    pub exclusions_hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub scan_cpu_limit: u8,
    pub low_cpu_priority: bool,
    pub throttle_scheduled_only: bool,
    pub disable_archive_scanning: bool,
    pub disable_behavior_monitoring: bool,
}

pub fn read() -> Result<Status, String> {
    let _com = wmi::com_init();
    let w = Wmi::connect(NS).map_err(|e| format!("Defender tidak terdeteksi: {}", e))?;
    let mut s = Status::default();
    if let Ok(cs) = w.first("MSFT_MpComputerStatus") {
        s.antivirus_enabled = wmi::get_bool(&cs, "AntivirusEnabled").unwrap_or(false);
        s.realtime_enabled = wmi::get_bool(&cs, "RealTimeProtectionEnabled").unwrap_or(false);
        s.tamper_protected = wmi::get_bool(&cs, "IsTamperProtected").unwrap_or(false);
    }
    let p = w.first("MSFT_MpPreference")?;
    s.scan_cpu_limit = wmi::get_u32(&p, "ScanAvgCPULoadFactor").unwrap_or(50);
    s.low_cpu_priority = wmi::get_bool(&p, "EnableLowCpuPriority").unwrap_or(false);
    s.throttle_scheduled_only = wmi::get_bool(&p, "ThrottleForScheduledScanOnly").unwrap_or(true);
    s.disable_archive_scanning = wmi::get_bool(&p, "DisableArchiveScanning").unwrap_or(false);
    s.disable_behavior_monitoring = wmi::get_bool(&p, "DisableBehaviorMonitoring").unwrap_or(false);
    for e in wmi::get_strings(&p, "ExclusionPath") {
        if e.starts_with("N/A") {
            s.exclusions_hidden = true;
        } else if !e.trim().is_empty() {
            s.exclusions.push(e);
        }
    }
    Ok(s)
}

fn ps_bool(b: bool) -> &'static str {
    if b {
        "$true"
    } else {
        "$false"
    }
}

/// Terapkan setting. Mengembalikan keterangan jalur yang dipakai (WMI / cadangan PowerShell).
pub fn apply(st: &Settings) -> Result<String, String> {
    let limit = st.scan_cpu_limit.clamp(5, 100);
    let wmi_res = {
        let _com = wmi::com_init();
        Wmi::connect(NS).and_then(|w| {
            w.call_static(
                "MSFT_MpPreference",
                "Set",
                &[
                    ("ScanAvgCPULoadFactor", VARIANT::from(limit)),
                    ("EnableLowCpuPriority", VARIANT::from(st.low_cpu_priority)),
                    (
                        "ThrottleForScheduledScanOnly",
                        VARIANT::from(st.throttle_scheduled_only),
                    ),
                    (
                        "DisableArchiveScanning",
                        VARIANT::from(st.disable_archive_scanning),
                    ),
                    (
                        "DisableBehaviorMonitoring",
                        VARIANT::from(st.disable_behavior_monitoring),
                    ),
                ],
            )
        })
    };
    match wmi_res {
        Ok(()) => Ok("lewat WMI".into()),
        Err(e) => {
            let script = format!(
                "Set-MpPreference -ScanAvgCPULoadFactor {} -EnableLowCpuPriority {} -ThrottleForScheduledScanOnly {} -DisableArchiveScanning {} -DisableBehaviorMonitoring {}",
                limit,
                ps_bool(st.low_cpu_priority),
                ps_bool(st.throttle_scheduled_only),
                ps_bool(st.disable_archive_scanning),
                ps_bool(st.disable_behavior_monitoring)
            );
            let (ok, out) = super::run_powershell(&script);
            if ok {
                Ok(format!("lewat PowerShell (WMI menolak: {})", e))
            } else {
                Err(format!("WMI: {} | PowerShell: {}", e, out))
            }
        }
    }
}

fn exclusion(method: &str, path: &str) -> Result<String, String> {
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("Path kosong".into());
    }
    let wmi_res = {
        let _com = wmi::com_init();
        Wmi::connect(NS).and_then(|w| {
            let arr = wmi::string_array(std::slice::from_ref(&path))?;
            w.call_static("MSFT_MpPreference", method, &[("ExclusionPath", arr)])
        })
    };
    match wmi_res {
        Ok(()) => Ok("lewat WMI".into()),
        Err(e) => {
            let cmd = if method == "Add" {
                "Add-MpPreference"
            } else {
                "Remove-MpPreference"
            };
            let script = format!("{} -ExclusionPath '{}'", cmd, path.replace('\'', "''"));
            let (ok, out) = super::run_powershell(&script);
            if ok {
                Ok(format!("lewat PowerShell (WMI menolak: {})", e))
            } else {
                Err(format!("WMI: {} | PowerShell: {}", e, out))
            }
        }
    }
}

pub fn add_exclusion(path: &str) -> Result<String, String> {
    exclusion("Add", path)
}

pub fn remove_exclusion(path: &str) -> Result<String, String> {
    exclusion("Remove", path)
}

/// Folder cache Brave (profil Default) yang ada di PC ini.
pub fn brave_cache_dirs() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        let base = std::path::Path::new(&la).join(r"BraveSoftware\Brave-Browser\User Data\Default");
        for sub in ["Cache", "Code Cache"] {
            let p = base.join(sub);
            if p.exists() {
                v.push(p.to_string_lossy().to_string());
            }
        }
    }
    v
}
