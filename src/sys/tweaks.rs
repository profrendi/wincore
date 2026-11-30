//! Tweak sistem: registry (8dot3, Network Throttling), Power Plan (API native), Memory Compression,
//! Autostart, dan Temp Cleaner yang aman. Semua tweak menyimpan nilai asli supaya bisa dikembalikan.
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
    ACCESS_SCHEME,
};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

use crate::common::wide;

// ------------------------------------------------------------------ registry

pub fn reg_get_dword(root: HKEY, sub: &str, val: &str) -> Option<u32> {
    let (s, v) = (wide(sub), wide(val));
    let mut data = 0u32;
    let mut len = 4u32;
    let r = unsafe {
        RegGetValueW(
            root,
            PCWSTR(s.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    (r == ERROR_SUCCESS).then_some(data)
}

pub fn reg_set_dword(root: HKEY, sub: &str, val: &str, data: u32) -> Result<(), String> {
    let (s, v) = (wide(sub), wide(val));
    let r = unsafe {
        RegSetKeyValueW(
            root,
            PCWSTR(s.as_ptr()),
            PCWSTR(v.as_ptr()),
            REG_DWORD.0,
            Some(&data as *const u32 as *const _),
            4,
        )
    };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "Gagal menulis registry (kode {}) - butuh Admin?",
            r.0
        ))
    }
}

pub fn reg_delete(root: HKEY, sub: &str, val: &str) -> Result<(), String> {
    let (s, v) = (wide(sub), wide(val));
    let r = unsafe { RegDeleteKeyValueW(root, PCWSTR(s.as_ptr()), PCWSTR(v.as_ptr())) };
    if r == ERROR_SUCCESS || r.0 == 2 {
        Ok(())
    } else {
        Err(format!("Gagal menghapus nilai registry (kode {})", r.0))
    }
}

pub fn reg_get_string(root: HKEY, sub: &str, val: &str) -> Option<String> {
    let (s, v) = (wide(sub), wide(val));
    let mut len = 0u32;
    unsafe {
        let r = RegGetValueW(
            root,
            PCWSTR(s.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut len),
        );
        if r != ERROR_SUCCESS || len == 0 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize / 2) + 1];
        let r = RegGetValueW(
            root,
            PCWSTR(s.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        );
        (r == ERROR_SUCCESS).then(|| crate::common::from_wide(&buf))
    }
}

pub fn reg_set_string(root: HKEY, sub: &str, val: &str, data: &str) -> Result<(), String> {
    let (s, v, d) = (wide(sub), wide(val), wide(data));
    let r = unsafe {
        RegSetKeyValueW(
            root,
            PCWSTR(s.as_ptr()),
            PCWSTR(v.as_ptr()),
            REG_SZ.0,
            Some(d.as_ptr() as *const _),
            (d.len() * 2) as u32,
        )
    };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Gagal menulis registry (kode {})", r.0))
    }
}

// ------------------------------------------------------------------ tweak registry dengan nilai asli

pub struct RegTweak {
    pub key: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub sub: &'static str,
    pub value: &'static str,
    pub on_value: u32,
}

pub const TWEAKS: &[RegTweak] = &[
    RegTweak {
        key: "ntfs_8dot3",
        title: "Matikan nama pendek 8.3 (NTFS)",
        desc: "Sedikit mempercepat folder berisi sangat banyak file. Efek kecil; installer lawas tertentu bisa bermasalah. Berlaku untuk file baru.",
        sub: r"SYSTEM\CurrentControlSet\Control\FileSystem",
        value: "NtfsDisable8dot3NameCreation",
        on_value: 1,
    },
    RegTweak {
        key: "network_throttling",
        title: "Matikan Network Throttling Index",
        desc: "Menghapus pembatasan paket jaringan saat multimedia diputar. Efek biasanya tidak terasa untuk browsing. Perlu restart.",
        sub: r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile",
        value: "NetworkThrottlingIndex",
        on_value: 0xFFFF_FFFF,
    },
];

pub fn tweak_is_on(t: &RegTweak) -> bool {
    reg_get_dword(HKEY_LOCAL_MACHINE, t.sub, t.value) == Some(t.on_value)
}

/// Nyalakan tweak. Mengembalikan nilai asli (-1 bila sebelumnya tidak ada) untuk disimpan.
pub fn tweak_enable(t: &RegTweak) -> Result<i64, String> {
    let original = reg_get_dword(HKEY_LOCAL_MACHINE, t.sub, t.value)
        .map(|v| v as i64)
        .unwrap_or(-1);
    reg_set_dword(HKEY_LOCAL_MACHINE, t.sub, t.value, t.on_value)?;
    Ok(original)
}

pub fn tweak_restore(t: &RegTweak, original: i64) -> Result<(), String> {
    if original < 0 {
        reg_delete(HKEY_LOCAL_MACHINE, t.sub, t.value)
    } else {
        reg_set_dword(HKEY_LOCAL_MACHINE, t.sub, t.value, original as u32)
    }
}

// ------------------------------------------------------------------ power plan (native)

#[derive(Clone, Debug)]
pub struct PowerPlan {
    pub guid: GUID,
    pub name: String,
    pub active: bool,
}

pub fn power_plans() -> Vec<PowerPlan> {
    let mut out = Vec::new();
    unsafe {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(None, &mut active_ptr) == ERROR_SUCCESS
            && !active_ptr.is_null()
        {
            let g = *active_ptr;
            let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
                active_ptr as _,
            ));
            Some(g)
        } else {
            None
        };
        for i in 0..32u32 {
            let mut g = GUID::zeroed();
            let mut size = std::mem::size_of::<GUID>() as u32;
            if PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                i,
                Some(&mut g as *mut GUID as *mut u8),
                &mut size,
            ) != ERROR_SUCCESS
            {
                break;
            }
            let mut len = 0u32;
            let _ = PowerReadFriendlyName(None, Some(&g), None, None, None, &mut len);
            let mut name = String::from("(tanpa nama)");
            if len > 0 {
                let mut buf = vec![0u16; (len as usize / 2) + 1];
                if PowerReadFriendlyName(
                    None,
                    Some(&g),
                    None,
                    None,
                    Some(buf.as_mut_ptr() as *mut u8),
                    &mut len,
                ) == ERROR_SUCCESS
                {
                    name = crate::common::from_wide(&buf);
                }
            }
            out.push(PowerPlan {
                guid: g,
                name,
                active: active == Some(g),
            });
        }
    }
    out
}

pub fn set_power_plan(g: &GUID) -> Result<(), String> {
    let r = unsafe { PowerSetActiveScheme(None, Some(g)) };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "Gagal ganti Power Plan (kode {}) - mungkin dikunci kebijakan IT",
            r.0
        ))
    }
}

// ------------------------------------------------------------------ memory compression (PowerShell, admin)

/// Status Memory Compression. Tidak ada API native publik, jadi lewat PowerShell (hanya saat diminta).
pub fn memory_compression() -> Result<bool, String> {
    let (ok, out) = super::run_powershell("(Get-MMAgent).MemoryCompression");
    if !ok {
        return Err(out);
    }
    match out
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .to_lowercase()
        .as_str()
    {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("Jawaban tidak dikenal: {}", other)),
    }
}

pub fn set_memory_compression(on: bool) -> Result<(), String> {
    let cmd = if on {
        "Enable-MMAgent -MemoryCompression"
    } else {
        "Disable-MMAgent -MemoryCompression"
    };
    let (ok, out) = super::run_powershell(cmd);
    if ok {
        Ok(())
    } else if out.contains("SysMain") || out.to_lowercase().contains("service") {
        Err(format!(
            "Gagal - pastikan service SysMain menyala. ({})",
            out
        ))
    } else {
        Err(out)
    }
}

// ------------------------------------------------------------------ autostart

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "WinCore";
pub const TASK_NAME: &str = "WinCore";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Autostart {
    pub user_run: bool,
    pub admin_task: bool,
}

pub fn autostart_status() -> Autostart {
    Autostart {
        user_run: reg_get_string(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).is_some(),
        admin_task: super::run_hidden("schtasks.exe", &["/Query", "/TN", TASK_NAME]).0,
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Aktifkan autostart. Admin: Task Scheduler "hak tertinggi" (tanpa UAC, tidak berhenti setelah 3 hari,
/// tetap jalan saat pakai baterai). Non-admin: registry Run milik pengguna.
pub fn enable_autostart(elevated: bool) -> Result<String, String> {
    let exe = crate::common::paths::exe_path()
        .to_string_lossy()
        .to_string();
    if elevated {
        let user = super::privilege::user_label();
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>WinCore - jalankan saat login</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT10S</Delay></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--autostart</Arguments></Exec></Actions>
</Task>
"#,
            user = xml_escape(&user),
            exe = xml_escape(&exe)
        );
        let path = std::env::temp_dir().join(format!("wincore_task_{}.xml", std::process::id()));
        let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
        for u in xml.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let p = path.to_string_lossy().to_string();
        let (ok, out) = super::run_hidden(
            "schtasks.exe",
            &["/Create", "/TN", TASK_NAME, "/XML", &p, "/F"],
        );
        let _ = std::fs::remove_file(&path);
        if !ok {
            return Err(format!("Task Scheduler menolak: {}", out));
        }
        // Bersihkan sisa versi lama (v0.2/v0.3) dan entri registry pengguna supaya tidak dobel.
        let _ = super::run_hidden(
            "schtasks.exe",
            &["/Delete", "/TN", "WinCoreAutoStart", "/F"],
        );
        let _ = reg_delete(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        Ok("Autostart Admin (Task Scheduler) aktif".into())
    } else {
        reg_set_string(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            &format!("\"{}\" --autostart", exe),
        )?;
        Ok("Autostart pengguna (tanpa Admin) aktif".into())
    }
}

pub fn disable_autostart(elevated: bool) -> Result<String, String> {
    let _ = reg_delete(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
    let st = autostart_status();
    if st.admin_task {
        if !elevated {
            return Err(
                "Autostart Admin hanya bisa dihapus saat WinCore berjalan sebagai Admin".into(),
            );
        }
        let (ok, out) = super::run_hidden("schtasks.exe", &["/Delete", "/TN", TASK_NAME, "/F"]);
        if !ok {
            return Err(out);
        }
    }
    Ok("Autostart dimatikan".into())
}

// ------------------------------------------------------------------ temp cleaner

pub fn temp_dirs(elevated: bool) -> Vec<std::path::PathBuf> {
    let mut v = vec![std::env::temp_dir()];
    if elevated {
        if let Some(win) = std::env::var_os("SystemRoot") {
            v.push(std::path::Path::new(&win).join("Temp"));
        }
    }
    v
}

/// Hapus file sementara yang lebih tua dari `min_age_hours`. Tidak pernah masuk ke junction/symlink
/// (mencegah terhapusnya file di luar folder Temp). Kembalikan (jumlah file, byte).
pub fn clean_temp(elevated: bool, min_age_hours: u64) -> (usize, u64) {
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(min_age_hours.max(1) * 3600))
        .unwrap_or(std::time::UNIX_EPOCH);
    let (mut n, mut bytes) = (0usize, 0u64);
    for d in temp_dirs(elevated) {
        clean_dir(&d, cutoff, &mut n, &mut bytes, 0);
    }
    (n, bytes)
}

fn clean_dir(
    dir: &std::path::Path,
    cutoff: std::time::SystemTime,
    n: &mut usize,
    bytes: &mut u64,
    depth: u32,
) {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    if depth > 12 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || md.file_type().is_symlink() {
            continue; // jangan pernah mengikuti link
        }
        let old = md.modified().map(|m| m < cutoff).unwrap_or(false);
        if md.is_dir() {
            clean_dir(&p, cutoff, n, bytes, depth + 1);
            if old {
                let _ = std::fs::remove_dir(&p); // hanya berhasil bila sudah kosong
            }
        } else if old && std::fs::remove_file(&p).is_ok() {
            *n += 1;
            *bytes += md.len();
        }
    }
}
