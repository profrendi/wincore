//! Service Guard lewat SCM API (tanpa sc.exe). Start type asli disimpan supaya bisa dikembalikan persis.
use windows::core::PCWSTR;
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
    OpenSCManagerW, OpenServiceW, QueryServiceConfig2W, QueryServiceConfigW, QueryServiceStatus,
    StartServiceW, ENUM_SERVICE_TYPE, QUERY_SERVICE_CONFIGW, SC_HANDLE, SC_MANAGER_CONNECT,
    SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONTROL_STOP,
    SERVICE_DELAYED_AUTO_START_INFO, SERVICE_ERROR, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS,
    SERVICE_START, SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STOP,
};

/// (nama service, label, peringatan bila dimatikan)
pub const GUARDED: &[(&str, &str, &str)] = &[
    ("WSearch", "Windows Search (pengindeks)", "Pencarian Start Menu/File Explorer jadi lebih lambat."),
    ("SysMain", "SysMain (Superfetch)", "Aplikasi bisa sedikit lebih lambat dibuka. Memory Compression butuh SysMain menyala."),
    ("DiagTrack", "Telemetri (Connected User Experiences)", "Aman dimatikan untuk pemakaian pribadi."),
    ("Spooler", "Print Spooler", "TIDAK BISA PRINT sama sekali selama mati."),
    ("wuauserv", "Windows Update", "Update Windows berhenti; update definisi Defender lewat Windows Update juga ikut berhenti."),
];

pub const START_AUTO: u32 = 2;
pub const START_MANUAL: u32 = 3;
pub const START_DISABLED: u32 = 4;
/// Kode internal WinCore untuk "Automatic (Delayed Start)".
pub const START_AUTO_DELAYED: u32 = 102;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Running,
    Stopped,
    Pending,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Info {
    pub state: State,
    pub start_type: u32,
}

pub fn start_type_label(t: u32) -> &'static str {
    match t {
        START_AUTO => "Otomatis",
        START_AUTO_DELAYED => "Otomatis (tunda)",
        START_MANUAL => "Manual",
        START_DISABLED => "Nonaktif",
        0 | 1 => "Boot/Sistem",
        _ => "-",
    }
}

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn open_service(name: &str, access: u32) -> Result<Sc, String> {
    unsafe {
        let mgr = Sc(
            OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
                .map_err(|e| e.message())?,
        );
        let w = crate::common::wide(name);
        let svc = OpenServiceW(mgr.0, PCWSTR(w.as_ptr()), access).map_err(|e| e.message())?;
        Ok(Sc(svc))
    }
}

pub fn query(name: &str) -> Option<Info> {
    let svc = open_service(name, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG).ok()?;
    unsafe {
        let mut st = SERVICE_STATUS::default();
        let state = if QueryServiceStatus(svc.0, &mut st).is_ok() {
            match st.dwCurrentState.0 {
                4 => State::Running,
                1 => State::Stopped,
                2 | 3 | 5 | 6 | 7 => State::Pending,
                _ => State::Unknown,
            }
        } else {
            State::Unknown
        };
        // Start type
        let mut need = 0u32;
        let _ = QueryServiceConfigW(svc.0, None, 0, &mut need);
        let mut start_type = 0u32;
        if need > 0 {
            let mut buf = vec![0u8; need as usize];
            if QueryServiceConfigW(
                svc.0,
                Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW),
                need,
                &mut need,
            )
            .is_ok()
            {
                let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
                start_type = cfg.dwStartType.0;
            }
        }
        if start_type == START_AUTO && delayed(&svc) {
            start_type = START_AUTO_DELAYED;
        }
        Some(Info { state, start_type })
    }
}

fn delayed(svc: &Sc) -> bool {
    unsafe {
        let mut buf = [0u8; 16];
        let mut need = 0u32;
        if QueryServiceConfig2W(
            svc.0,
            SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            Some(&mut buf),
            &mut need,
        )
        .is_ok()
        {
            let info = &*(buf.as_ptr() as *const SERVICE_DELAYED_AUTO_START_INFO);
            return info.fDelayedAutostart.as_bool();
        }
    }
    false
}

fn set_start_type(svc: &Sc, t: u32) -> Result<(), String> {
    const NO_CHANGE: u32 = 0xFFFF_FFFF;
    let (base, delayed) = if t == START_AUTO_DELAYED {
        (START_AUTO, true)
    } else {
        (t, false)
    };
    unsafe {
        ChangeServiceConfigW(
            svc.0,
            ENUM_SERVICE_TYPE(NO_CHANGE),
            SERVICE_START_TYPE(base),
            SERVICE_ERROR(NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
        .map_err(|e| e.message())?;
        if base == START_AUTO {
            let info = SERVICE_DELAYED_AUTO_START_INFO {
                fDelayedAutostart: delayed.into(),
            };
            let _ = ChangeServiceConfig2W(
                svc.0,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some(&info as *const _ as *const _),
            );
        }
    }
    Ok(())
}

/// Hentikan + nonaktifkan. Kembalikan start type asli (untuk disimpan di config).
pub fn disable(name: &str) -> Result<u32, String> {
    let original = query(name)
        .map(|i| i.start_type)
        .ok_or("Service tidak ditemukan")?;
    let svc = open_service(
        name,
        SERVICE_STOP | SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
    )
    .map_err(|e| format!("Butuh hak Admin ({})", e))?;
    set_start_type(&svc, START_DISABLED)?;
    unsafe {
        let mut st = SERVICE_STATUS::default();
        let _ = ControlService(svc.0, SERVICE_CONTROL_STOP, &mut st);
    }
    Ok(original)
}

/// Kembalikan start type asli; nyalakan bila aslinya otomatis.
pub fn restore(name: &str, original: u32) -> Result<(), String> {
    let svc = open_service(
        name,
        SERVICE_START | SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
    )
    .map_err(|e| format!("Butuh hak Admin ({})", e))?;
    set_start_type(&svc, original)?;
    if original == START_AUTO || original == START_AUTO_DELAYED {
        unsafe {
            let _ = StartServiceW(svc.0, None);
        }
    }
    Ok(())
}
