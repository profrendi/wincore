//! Proses & memori: enumerasi, info, dan aksi (trim, freeze, prioritas, EcoQoS, I/O, affinity).
//! Semua aksi menolak proses sistem penting (daftar proteksi) supaya Windows tidak macet.
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetPriorityClass, GetProcessAffinityMask, GetProcessTimes, GetSystemTimes,
    OpenProcess, ProcessMemoryPriority, ProcessPowerThrottling, SetPriorityClass,
    SetProcessAffinityMask, SetProcessInformation, TerminateProcess, ABOVE_NORMAL_PRIORITY_CLASS,
    BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS,
    MEMORY_PRIORITY_INFORMATION, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS,
    PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SET_QUOTA, PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE, REALTIME_PRIORITY_CLASS,
};

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(h: *mut c_void) -> i32;
    fn NtResumeProcess(h: *mut c_void) -> i32;
    fn NtSetInformationProcess(h: *mut c_void, class: u32, info: *const c_void, len: u32) -> i32;
    fn NtQueryInformationProcess(
        h: *mut c_void,
        class: u32,
        info: *mut c_void,
        len: u32,
        ret: *mut u32,
    ) -> i32;
    fn NtSetSystemInformation(class: u32, info: *const c_void, len: u32) -> i32;
    fn NtSetTimerResolution(desired: u32, set: u8, current: *mut u32) -> i32;
}

const PROCESS_IO_PRIORITY_CLASS: u32 = 33;

/// Tidak boleh disentuh sama sekali (freeze/kill/prioritas/trim).
const NEVER_TOUCH: &[&str] = &[
    "system",
    "registry",
    "idle",
    "[system process]",
    "secure system",
    "memory compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "fontdrvhost.exe",
    "dwm.exe",
];

/// Tambahan yang tidak boleh di-Freeze (bisa membuat layar/taskbar/suara/keamanan macet).
const NO_FREEZE: &[&str] = &[
    "svchost.exe",
    "explorer.exe",
    "sihost.exe",
    "ctfmon.exe",
    "audiodg.exe",
    "taskmgr.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "textinputhost.exe",
    "runtimebroker.exe",
    "conhost.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "wincore.exe",
];

/// Tambahan yang tidak boleh di-End Task.
const NO_KILL: &[&str] = &["svchost.exe", "sihost.exe", "msmpeng.exe", "audiodg.exe"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Freeze,
    Kill,
    Tune,
    Trim,
}

/// Kembalikan alasan penolakan bila proses dilindungi untuk aksi ini.
pub fn protection_reason(name: &str, pid: u32, action: Action) -> Option<&'static str> {
    let n = name.to_lowercase();
    if pid <= 4 || NEVER_TOUCH.contains(&n.as_str()) {
        return Some("proses inti Windows");
    }
    if pid == std::process::id() {
        return Some("WinCore sendiri");
    }
    match action {
        Action::Freeze if NO_FREEZE.contains(&n.as_str()) => {
            Some("membekukan proses ini bisa membuat Windows macet")
        }
        Action::Kill if NO_KILL.contains(&n.as_str()) => Some("menghentikan proses ini tidak aman"),
        Action::Kill if n == "wincore.exe" => Some("tutup WinCore lewat menu tray"),
        _ => None,
    }
}

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    unsafe { OpenProcess(access, false, pid).ok().map(Handle) }
}

fn ft(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub pid: u32,
    pub name: String,
    pub threads: u32,
}

/// Daftar proses (hanya nama/PID, murah).
pub fn list() -> Vec<Entry> {
    let mut out = Vec::with_capacity(256);
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let snap = Handle(snap);
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap.0, &mut e).is_ok() {
            loop {
                out.push(Entry {
                    pid: e.th32ProcessID,
                    name: crate::common::from_wide(&e.szExeFile),
                    threads: e.cntThreads,
                });
                if Process32NextW(snap.0, &mut e).is_err() {
                    break;
                }
            }
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct Detail {
    pub accessible: bool,
    pub cpu_time: u64,
    /// Private working set (seperti kolom "Memori" di Task Manager), byte.
    pub private_ws: u64,
    pub working_set: u64,
    pub private_bytes: u64,
    pub priority: u32,
}

pub fn detail(pid: u32) -> Detail {
    let mut d = Detail::default();
    if pid <= 4 {
        return d;
    }
    let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return d;
    };
    d.accessible = true;
    unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        if GetProcessMemoryInfo(
            h.0,
            &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        )
        .is_ok()
        {
            d.working_set = c.WorkingSetSize as u64;
            d.private_bytes = c.PrivateUsage as u64;
            // PrivateWorkingSetSize ada sejak Win10 1809; kalau 0 pakai working set biasa.
            d.private_ws = if c.PrivateWorkingSetSize > 0 {
                c.PrivateWorkingSetSize as u64
            } else {
                c.WorkingSetSize as u64
            };
        }
        let (mut a, mut b, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if GetProcessTimes(h.0, &mut a, &mut b, &mut k, &mut u).is_ok() {
            d.cpu_time = ft(k) + ft(u);
        }
        d.priority = GetPriorityClass(h.0);
    }
    d
}

pub fn priority_label(cls: u32) -> &'static str {
    match cls {
        x if x == IDLE_PRIORITY_CLASS.0 => "Rendah",
        x if x == BELOW_NORMAL_PRIORITY_CLASS.0 => "Di bawah normal",
        x if x == NORMAL_PRIORITY_CLASS.0 => "Normal",
        x if x == ABOVE_NORMAL_PRIORITY_CLASS.0 => "Di atas normal",
        x if x == HIGH_PRIORITY_CLASS.0 => "Tinggi",
        x if x == REALTIME_PRIORITY_CLASS.0 => "Realtime",
        _ => "-",
    }
}

/// (idle, total) waktu CPU sistem, untuk menghitung CPU % total.
pub fn system_times() -> (u64, u64) {
    unsafe {
        let (mut i, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
            return (ft(i), ft(k) + ft(u));
        }
    }
    (0, 0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MemInfo {
    pub total_mb: u64,
    pub avail_mb: u64,
    pub used_mb: u64,
    pub load_pct: u32,
    pub commit_used_mb: u64,
    pub commit_limit_mb: u64,
}

pub fn memory() -> MemInfo {
    unsafe {
        let mut m = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            let mb = 1024 * 1024;
            return MemInfo {
                total_mb: m.ullTotalPhys / mb,
                avail_mb: m.ullAvailPhys / mb,
                used_mb: (m.ullTotalPhys - m.ullAvailPhys) / mb,
                load_pct: m.dwMemoryLoad,
                commit_used_mb: (m.ullTotalPageFile - m.ullAvailPageFile) / mb,
                commit_limit_mb: m.ullTotalPageFile / mb,
            };
        }
    }
    MemInfo::default()
}

/// (working set KB, private bytes KB) untuk sebuah proses.
pub fn mem_of(pid: u32) -> (u64, u64) {
    let h = if pid == std::process::id() {
        None
    } else {
        open(pid, PROCESS_QUERY_LIMITED_INFORMATION)
    };
    unsafe {
        let handle = h
            .as_ref()
            .map(|h| h.0)
            .unwrap_or_else(|| GetCurrentProcess());
        let mut c = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        if GetProcessMemoryInfo(
            handle,
            &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
        .is_ok()
        {
            return (c.WorkingSetSize as u64 / 1024, c.PrivateUsage as u64 / 1024);
        }
    }
    (0, 0)
}

// ------------------------------------------------------------------ aksi

pub fn trim(pid: u32) -> bool {
    match open(pid, PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION) {
        Some(h) => unsafe { EmptyWorkingSet(h.0).is_ok() },
        None => false,
    }
}

/// Lepas working set WinCore sendiri (dipakai setelah UI ditutup).
pub fn trim_self() {
    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}

pub fn suspend(pid: u32) -> bool {
    match open(pid, PROCESS_SUSPEND_RESUME) {
        Some(h) => unsafe { NtSuspendProcess(h.0 .0) == 0 },
        None => false,
    }
}

pub fn resume(pid: u32) -> bool {
    match open(pid, PROCESS_SUSPEND_RESUME) {
        Some(h) => unsafe { NtResumeProcess(h.0 .0) == 0 },
        None => false,
    }
}

pub fn kill(pid: u32) -> bool {
    match open(pid, PROCESS_TERMINATE) {
        Some(h) => unsafe { TerminateProcess(h.0, 1).is_ok() },
        None => false,
    }
}

pub fn get_priority(pid: u32) -> Option<u32> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let p = unsafe { GetPriorityClass(h.0) };
    (p != 0).then_some(p)
}

pub fn set_priority(pid: u32, class: u32) -> bool {
    match open(pid, PROCESS_SET_INFORMATION) {
        Some(h) => unsafe { SetPriorityClass(h.0, PROCESS_CREATION_FLAGS(class)).is_ok() },
        None => false,
    }
}

pub const PRIO_IDLE: u32 = IDLE_PRIORITY_CLASS.0;
pub const PRIO_BELOW: u32 = BELOW_NORMAL_PRIORITY_CLASS.0;
pub const PRIO_NORMAL: u32 = NORMAL_PRIORITY_CLASS.0;
pub const PRIO_ABOVE: u32 = ABOVE_NORMAL_PRIORITY_CLASS.0;

/// EcoQoS: Some(true) paksa hemat, Some(false) paksa tidak hemat, None = serahkan ke Windows.
pub fn set_eco(pid: u32, mode: Option<bool>) -> bool {
    let Some(h) = open(pid, PROCESS_SET_INFORMATION) else {
        return false;
    };
    let st = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if mode.is_some() {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
        StateMask: if mode == Some(true) {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    unsafe {
        SetProcessInformation(
            h.0,
            ProcessPowerThrottling,
            &st as *const _ as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
        .is_ok()
    }
}

/// Prioritas I/O: 0 sangat rendah, 1 rendah, 2 normal.
pub fn get_io_priority(pid: u32) -> Option<u32> {
    let h = open(pid, PROCESS_QUERY_INFORMATION)?;
    let mut v: u32 = 0;
    let mut ret = 0u32;
    let st = unsafe {
        NtQueryInformationProcess(
            h.0 .0,
            PROCESS_IO_PRIORITY_CLASS,
            &mut v as *mut u32 as *mut c_void,
            4,
            &mut ret,
        )
    };
    (st == 0).then_some(v)
}

pub fn set_io_priority(pid: u32, prio: u32) -> bool {
    let Some(h) = open(pid, PROCESS_SET_INFORMATION) else {
        return false;
    };
    unsafe {
        NtSetInformationProcess(
            h.0 .0,
            PROCESS_IO_PRIORITY_CLASS,
            &prio as *const u32 as *const c_void,
            4,
        ) == 0
    }
}

/// (affinity proses, affinity sistem)
pub fn get_affinity(pid: u32) -> Option<(usize, usize)> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut p, mut s) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(h.0, &mut p, &mut s).ok()? };
    Some((p, s))
}

pub fn set_affinity(pid: u32, mask: usize) -> bool {
    match open(pid, PROCESS_SET_INFORMATION) {
        Some(h) => unsafe { SetProcessAffinityMask(h.0, mask).is_ok() },
        None => false,
    }
}

/// Setengah core terakhir (mis. 4 core -> core 2-3). Kalau < 4 core tidak dibatasi.
pub fn background_mask(system_mask: usize) -> Option<usize> {
    let n = system_mask.count_ones();
    if n < 4 {
        return None;
    }
    let mut kept = 0;
    let mut mask = 0usize;
    for bit in (0..usize::BITS).rev() {
        if system_mask & (1usize << bit) != 0 && kept < n / 2 {
            mask |= 1usize << bit;
            kept += 1;
        }
    }
    Some(mask)
}

/// Kondisi asli sebelum dibatasi, supaya bisa dikembalikan persis.
#[derive(Clone, Debug)]
pub struct Saved {
    pub name: String,
    pub priority: u32,
    pub affinity: Option<usize>,
    pub io: Option<u32>,
}

/// Batasi proses latar: prioritas rendah + EcoQoS + I/O sangat rendah + setengah core.
pub fn throttle(pid: u32, name: &str) -> Option<Saved> {
    if protection_reason(name, pid, Action::Tune).is_some() {
        return None;
    }
    let priority = get_priority(pid)?;
    let aff = get_affinity(pid);
    let io = get_io_priority(pid);
    if !set_priority(pid, PRIO_IDLE) {
        return None;
    }
    let _ = set_eco(pid, Some(true));
    let _ = set_io_priority(pid, 0);
    if let Some((_, sys)) = aff {
        if let Some(m) = background_mask(sys) {
            let _ = set_affinity(pid, m);
        }
    }
    Some(Saved {
        name: name.to_string(),
        priority,
        affinity: aff.map(|a| a.0),
        io,
    })
}

pub fn restore(pid: u32, s: &Saved) {
    let _ = set_priority(pid, s.priority);
    let _ = set_eco(pid, None);
    let _ = set_io_priority(pid, s.io.unwrap_or(2));
    if let Some(a) = s.affinity {
        let _ = set_affinity(pid, a);
    }
}

/// Kembalikan proses ke kondisi normal penuh (prioritas, EcoQoS, I/O, semua core).
pub fn reset_normal(pid: u32) -> bool {
    let ok = set_priority(pid, PRIO_NORMAL);
    let _ = set_eco(pid, None);
    let _ = set_io_priority(pid, 2);
    if let Some((_, sys)) = get_affinity(pid) {
        let _ = set_affinity(pid, sys);
    }
    ok
}

/// Kosongkan Standby List (cache file). Butuh admin. Catatan: cache akan terisi lagi.
pub fn purge_standby() -> bool {
    const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
    let cmd: u32 = 4; // MemoryPurgeStandbyList
    crate::sys::privilege::enable_privilege("SeProfileSingleProcessPrivilege");
    unsafe {
        NtSetSystemInformation(SYSTEM_MEMORY_LIST_INFORMATION, &cmd as *const u32 as _, 4) == 0
    }
}

/// Resolusi timer 0,5 ms untuk proses ini. Sejak Windows 10 2004 hanya berlaku per-proses.
pub fn set_timer_resolution(enable: bool) -> bool {
    let mut cur = 0u32;
    unsafe { NtSetTimerResolution(5000, enable as u8, &mut cur) == 0 }
}

/// Jadikan proses ini "warga latar": prioritas di bawah normal + prioritas memori rendah.
pub fn make_self_background() {
    unsafe {
        let me = GetCurrentProcess();
        let _ = SetPriorityClass(me, BELOW_NORMAL_PRIORITY_CLASS);
        let mp = MEMORY_PRIORITY_INFORMATION {
            MemoryPriority: windows::Win32::System::Threading::MEMORY_PRIORITY(2),
        };
        let _ = SetProcessInformation(
            me,
            ProcessMemoryPriority,
            &mp as *const _ as *const c_void,
            std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        );
    }
}

pub fn exe_path_of(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}
