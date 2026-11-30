//! Proses inti WinCore: ikon tray Win32 murni (tanpa GPU/egui), semua pekerjaan berbasis event.
//! Target RAM: beberapa MB. Jendela UI adalah proses terpisah yang benar-benar keluar saat ditutup.
pub mod dnsctl;
pub mod governor;
pub mod server;
pub mod state;

use crate::common::{config::AppConfig, ipc::DiagSample, wide};
use crate::sys::{privilege, procs};
use state::core;
use std::sync::atomic::Ordering;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_UI_EXITED: u32 = WM_APP + 2;
pub const WM_APP_RELOAD: u32 = WM_APP + 3;
pub const WM_APP_QUIT: u32 = WM_APP + 4;
pub const WM_APP_BALLOON: u32 = WM_APP + 5;
const WM_CLIPBOARDUPDATE_: u32 = 0x031D;

const CLASS_NAME: &str = "WinCoreCoreWindow.v1";
const MUTEX_NAME: &str = r"Local\WinCore.Core.v1";
const OPEN_UI_MSG: &str = "WinCore.OpenUI.v1";

const T_GOVERNOR: usize = 1;
const T_TRIM: usize = 2;
const T_DIAG: usize = 3;
const T_UPDATE: usize = 4;
const T_SELFTRIM: usize = 5;
const T_DNS: usize = 6;

const ID_OPEN: usize = 100;
const ID_TRIM: usize = 101;
const ID_SHOT: usize = 102;
const ID_DNS_RESTORE: usize = 103;
const ID_RESUME_ALL: usize = 104;
const ID_QUIT: usize = 199;

static HOOK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static OPEN_UI_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn hwnd() -> HWND {
    HWND(core().hwnd.load(Ordering::Relaxed) as *mut _)
}

pub fn post(msg: u32) {
    unsafe {
        let _ = PostMessageW(hwnd(), msg, WPARAM(0), LPARAM(0));
    }
}

pub struct Args {
    pub open_ui: bool,
    pub wait_mutex: bool,
    pub after_update: Option<String>,
}

pub fn run(args: Args) {
    // --- Satu instance per sesi login ---
    let mutex_name = wide(MUTEX_NAME);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let _mutex: HANDLE = loop {
        let h = unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) };
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        match h {
            Ok(h) if !exists => break h,
            Ok(h) => unsafe {
                let _ = CloseHandle(h);
            },
            Err(_) => {}
        }
        if args.wait_mutex && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(300));
            continue;
        }
        // Sudah ada inti yang berjalan: minta ia membuka UI, lalu selesai.
        if args.open_ui {
            signal_existing_open_ui();
        }
        return;
    };

    std::thread::spawn(crate::sys::update::cleanup_old);
    let elevated = privilege::is_elevated();
    privilege::enable_admin_privileges();
    procs::make_self_background();
    let cfg = AppConfig::load();
    state::init(elevated, cfg.clone());
    let c = core();
    c.log(format!(
        "WinCore v{} mulai sebagai {} ({})",
        crate::common::VERSION,
        if elevated {
            "Administrator"
        } else {
            "pengguna biasa"
        },
        privilege::user_label()
    ));
    c.log(format!(
        "Folder data: {}",
        crate::common::paths::data_dir().display()
    ));

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = wide(CLASS_NAME);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = wide("WinCore");
        let Ok(h) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };
        c.hwnd.store(h.0 as isize, Ordering::Relaxed);

        let open_ui = wide(OPEN_UI_MSG);
        let id = RegisterWindowMessageW(PCWSTR(open_ui.as_ptr()));
        OPEN_UI_ID.store(id, Ordering::Relaxed);
        // Izinkan proses non-admin meminta inti (admin) membuka UI.
        let _ = ChangeWindowMessageFilterEx(h, id, MSGFLT_ALLOW, None);
        let tb = wide("TaskbarCreated");
        let tb_id = RegisterWindowMessageW(PCWSTR(tb.as_ptr()));
        TASKBAR_CREATED.store(tb_id, Ordering::Relaxed);
        // Saat inti berjalan sebagai Admin, Explorer (non-admin) perlu izin mengirim pesan ini
        // supaya ikon tray muncul lagi setelah Explorer restart dan klik ikon tetap diterima.
        let _ = ChangeWindowMessageFilterEx(h, tb_id, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(h, WM_APP_TRAY, MSGFLT_ALLOW, None);

        tray(NIM_ADD);
        let _ = AddClipboardFormatListener(h);
    }

    server::spawn();
    // DNS sisa crash sebelumnya / nyalakan DNS bila diaktifkan.
    std::thread::spawn(dnsctl::sync);
    apply_config(&cfg, None);
    unsafe {
        SetTimer(hwnd(), T_UPDATE, 3 * 3600 * 1000, None);
        SetTimer(hwnd(), T_DNS, 30_000, None);
        SetTimer(hwnd(), T_SELFTRIM, 15_000, None);
        SetTimer(hwnd(), T_DIAG, 60_000, None);
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(60));
        maybe_auto_update();
    });

    if let Some(v) = &args.after_update {
        balloon("WinCore diperbarui", &format!("Sekarang versi {}", v));
    }
    if args.open_ui {
        open_ui();
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn signal_existing_open_ui() {
    unsafe {
        let class = wide(CLASS_NAME);
        if let Ok(h) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) {
            let name = wide(OPEN_UI_MSG);
            let id = RegisterWindowMessageW(PCWSTR(name.as_ptr()));
            // Beri izin proses inti mengambil fokus untuk membuka UI.
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let _ = PostMessageW(h, id, WPARAM(0), LPARAM(0));
        }
    }
}

/// Terapkan config ke fitur yang dijalankan proses inti. `old` = config sebelumnya.
fn apply_config(cfg: &AppConfig, old: Option<&AppConfig>) {
    let c = core();
    let changed = |f: fn(&AppConfig) -> bool| old.map(|o| f(o) != f(cfg)).unwrap_or(true);
    unsafe {
        // Governor
        if cfg.governor_enabled {
            SetTimer(hwnd(), T_GOVERNOR, 15_000, None);
            if changed(|c| c.governor_enabled) {
                governor::scan();
                c.log("CPU Governor aktif");
            }
        } else {
            let _ = KillTimer(hwnd(), T_GOVERNOR);
            if old.is_some() && changed(|c| c.governor_enabled) {
                governor::restore_all();
                c.log("CPU Governor dimatikan");
            }
        }
        if !cfg.foreground_boost && old.map(|o| o.foreground_boost).unwrap_or(false) {
            governor::release_boost();
        }
        // Hook jendela aktif hanya dipasang bila dibutuhkan.
        let need_hook = cfg.governor_enabled || cfg.foreground_boost;
        let hook = HOOK.load(Ordering::Relaxed);
        if need_hook && hook == 0 {
            let h = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            HOOK.store(h.0 as isize, Ordering::Relaxed);
        } else if !need_hook && hook != 0 {
            let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
            HOOK.store(0, Ordering::Relaxed);
        }
        // Auto trim
        if cfg.trimmer_enabled {
            SetTimer(
                hwnd(),
                T_TRIM,
                (cfg.trim_interval_sec.clamp(30, 3600) * 1000) as u32,
                None,
            );
        } else {
            let _ = KillTimer(hwnd(), T_TRIM);
        }
    }
    // Timer resolution
    if cfg.timer_res_enabled != c.timer_active.load(Ordering::Relaxed) {
        let ok = procs::set_timer_resolution(cfg.timer_res_enabled);
        c.timer_active
            .store(cfg.timer_res_enabled && ok, Ordering::Relaxed);
        c.log(format!(
            "Timer 0,5 ms {}",
            if cfg.timer_res_enabled {
                if ok {
                    "aktif"
                } else {
                    "gagal"
                }
            } else {
                "dimatikan"
            }
        ));
    }
    // Clipboard
    if !cfg.clipboard_enabled {
        if let Ok(mut h) = c.clip.lock() {
            h.clear();
        }
    } else if let Ok(mut h) = c.clip.lock() {
        h.truncate(cfg.clipboard_max_items.clamp(5, 200));
    }
    if old.is_some() {
        std::thread::spawn(dnsctl::sync);
    }
}

fn reload() {
    let c = core();
    let old = c.cfg();
    let new = c.reload_cfg();
    apply_config(&new, Some(&old));
}

unsafe extern "system" fn win_event(
    _h: HWINEVENTHOOK,
    _ev: u32,
    hwnd: HWND,
    _o: i32,
    _c: i32,
    _t: u32,
    _time: u32,
) {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 {
        governor::on_foreground(pid);
    }
}

fn on_clipboard() {
    let c = core();
    let cfg = c.cfg();
    if !cfg.clipboard_enabled {
        return;
    }
    use crate::sys::clipboard::{read_text, ReadResult};
    if let ReadResult::Text(t) = read_text(Some(hwnd())) {
        if t.trim().is_empty() {
            return;
        }
        if let Ok(mut h) = c.clip.lock() {
            if h.front() == Some(&t) {
                return;
            }
            h.retain(|x| x != &t);
            h.push_front(t);
            h.truncate(cfg.clipboard_max_items.clamp(5, 200));
        }
    }
}

pub fn take_screenshot() {
    match crate::sys::screenshot::capture() {
        Ok(p) => {
            core().log(format!("Screenshot: {}", p.display()));
            balloon(
                "Screenshot tersimpan",
                "Disalin ke clipboard juga. Klik ikon WinCore untuk membuka.",
            );
        }
        Err(e) => core().log(format!("Screenshot gagal: {}", e)),
    }
}

pub fn resume_all_frozen() {
    let c = core();
    let list: Vec<(u32, String)> = c
        .frozen
        .lock()
        .map(|mut f| std::mem::take(&mut *f).into_iter().collect())
        .unwrap_or_default();
    for (pid, name) in &list {
        if procs::resume(*pid) {
            c.log(format!("Resume: {}", name));
        }
    }
}

// ------------------------------------------------------------------ UI

fn open_ui() {
    let c = core();
    let pid = c.ui_pid.load(Ordering::Relaxed);
    if pid != 0 {
        bring_to_front(pid);
        return;
    }
    let exe = crate::common::paths::exe_path();
    // UI tidak boleh mewarisi prioritas "di bawah normal" milik inti.
    use std::os::windows::process::CommandExt;
    const NORMAL_PRIORITY_CLASS: u32 = 0x20;
    match std::process::Command::new(&exe)
        .arg("--ui")
        .creation_flags(NORMAL_PRIORITY_CLASS)
        .spawn()
    {
        Ok(mut child) => {
            let pid = child.id();
            c.ui_pid.store(pid, Ordering::Relaxed);
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
            }
            std::thread::spawn(move || {
                let _ = child.wait();
                post(WM_APP_UI_EXITED);
            });
        }
        Err(e) => c.log(format!("Gagal membuka UI: {}", e)),
    }
}

fn bring_to_front(pid: u32) {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::Win32::Foundation::BOOL {
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == lp.0 as u32 && IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).is_err() {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
            return false.into();
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(pid as isize));
    }
}

/// Jalankan wincore.exe sebagai Admin tanpa proses inti (dipakai mode darurat).
pub fn relaunch_standalone_admin(params: &str) -> Result<(), String> {
    relaunch(true, params)
}

/// Jalankan ulang wincore.exe. `admin`=true memakai UAC ("runas").
pub fn relaunch(admin: bool, params: &str) -> Result<(), String> {
    let exe = wide(&crate::common::paths::exe_path().to_string_lossy());
    let p = wide(params);
    let verb = wide(if admin { "runas" } else { "open" });
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(p.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut sei).map_err(|e| {
            if e.code().0 as u32 == 0x800704C7 {
                "Dibatalkan (UAC ditolak)".to_string()
            } else {
                format!("Gagal: {}", e.message())
            }
        })?;
        if !sei.hProcess.is_invalid() {
            let _ = CloseHandle(sei.hProcess);
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ tray

fn tray(action: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE) {
    let c = core();
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd(),
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            ..Default::default()
        };
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cx = GetSystemMetrics(SM_CXSMICON);
        nid.hIcon = match LoadImageW(
            hinst,
            PCWSTR(std::ptr::without_provenance(1)),
            IMAGE_ICON,
            cx,
            cx,
            LR_DEFAULTCOLOR,
        ) {
            Ok(h) => HICON(h.0),
            Err(_) => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        };
        let tip = format!(
            "WinCore {} - {}",
            crate::common::VERSION,
            if c.elevated { "Admin" } else { "Pengguna" }
        );
        for (i, u) in tip.encode_utf16().take(127).enumerate() {
            nid.szTip[i] = u;
        }
        let _ = Shell_NotifyIconW(action, &nid);
    }
}

pub fn balloon(title: &str, text: &str) {
    if let Ok(mut b) = core().balloon.lock() {
        *b = Some((title.to_string(), text.to_string()));
    }
    post(WM_APP_BALLOON);
}

fn show_balloon() {
    let Some((title, text)) = core().balloon.lock().ok().and_then(|mut b| b.take()) else {
        return;
    };
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd(),
            uID: 1,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..Default::default()
        };
        for (i, u) in title.encode_utf16().take(63).enumerate() {
            nid.szInfoTitle[i] = u;
        }
        for (i, u) in text.encode_utf16().take(255).enumerate() {
            nid.szInfo[i] = u;
        }
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn show_menu() {
    let c = core();
    let cfg = c.cfg();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str, enabled: bool| {
            let w = wide(text);
            let flags = if enabled {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            let _ = AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr()));
        };
        add(ID_OPEN, "Buka WinCore", true);
        add(ID_TRIM, "Trim RAM sekarang", true);
        add(ID_SHOT, "Ambil screenshot", true);
        let frozen = c.frozen.lock().map(|f| f.len()).unwrap_or(0);
        if frozen > 0 {
            add(
                ID_RESUME_ALL,
                &format!("Lanjutkan {} proses beku", frozen),
                true,
            );
        }
        if cfg.dns_enabled || !cfg.dns_saved.is_empty() {
            add(ID_DNS_RESTORE, "Pulihkan DNS (matikan DNS Adblock)", true);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        add(ID_QUIT, "Keluar dari WinCore", true);
        let _ = SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd());
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd(),
            None,
        );
        let _ = PostMessageW(hwnd(), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 as usize {
            ID_OPEN => open_ui(),
            ID_TRIM => governor::trim(false),
            ID_SHOT => {
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    take_screenshot();
                });
            }
            ID_RESUME_ALL => resume_all_frozen(),
            ID_DNS_RESTORE => {
                std::thread::spawn(|| {
                    core().update_cfg(|cfg| cfg.dns_enabled = false);
                    dnsctl::disable("dipulihkan dari tray");
                });
            }
            ID_QUIT => post(WM_APP_QUIT),
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ timer & update

fn diag_sample() {
    let c = core();
    if !c.cfg().diagnostics {
        return;
    }
    let (ws, private) = procs::mem_of(std::process::id());
    let m = procs::memory();
    if let Ok(mut d) = c.diag.lock() {
        d.push_back(DiagSample {
            t: crate::common::now_secs(),
            core_ws_kb: ws,
            core_private_kb: private,
            sys_used_mb: m.used_mb,
            sys_avail_mb: m.avail_mb,
        });
        while d.len() > 240 {
            d.pop_front();
        }
    }
}

fn maybe_auto_update() {
    let c = core();
    let cfg = c.cfg();
    if !cfg.auto_update
        || crate::common::now_secs().saturating_sub(cfg.last_update_check) < 20 * 3600
    {
        return;
    }
    if c.update_busy.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let c = core();
        c.update_cfg(|cfg| cfg.last_update_check = crate::common::now_secs());
        match crate::sys::update::check() {
            Ok(None) => {}
            Ok(Some(av)) => {
                if c.ui_pid.load(Ordering::Relaxed) != 0 {
                    if let Ok(mut n) = c.update_note.lock() {
                        *n = format!("Versi {} tersedia - buka tab Tentang & Update", av.version);
                    }
                } else {
                    match crate::sys::update::download(&av)
                        .and_then(|p| crate::sys::update::swap_in(&p))
                    {
                        Ok(_) => match relaunch(false, &format!("--after-update {}", av.version)) {
                            Ok(()) => {
                                c.log(format!("Update otomatis ke v{}", av.version));
                                post(WM_APP_QUIT);
                            }
                            Err(e) => c.log(format!("Update: gagal memulai ulang: {}", e)),
                        },
                        Err(e) => c.log(format!("Update otomatis gagal: {}", e)),
                    }
                }
            }
            Err(e) => c.log(format!("Cek update gagal: {}", e)),
        }
        c.update_busy.store(false, Ordering::SeqCst);
    });
}

// ------------------------------------------------------------------ keluar

fn shutdown() {
    let c = core();
    if c.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    c.log("WinCore keluar - mengembalikan semua perubahan sementara");
    governor::restore_all();
    resume_all_frozen();
    if c.timer_active.load(Ordering::Relaxed) {
        procs::set_timer_resolution(false);
    }
    // DNS dikembalikan supaya internet tidak bergantung pada WinCore yang sudah tertutup.
    dnsctl::disable("WinCore keluar");
    let ui = c.ui_pid.load(Ordering::Relaxed);
    if ui != 0 {
        procs::kill(ui);
    }
    tray(NIM_DELETE);
    let hook = HOOK.swap(0, Ordering::Relaxed);
    if hook != 0 {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
        }
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => open_ui(),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_GOVERNOR => governor::scan(),
                T_TRIM => governor::trim_tick(),
                T_DIAG => diag_sample(),
                T_UPDATE => maybe_auto_update(),
                T_SELFTRIM => {
                    let _ = KillTimer(h, T_SELFTRIM);
                    procs::trim_self();
                }
                T_DNS => {
                    let cfg = core().cfg();
                    if cfg.dns_enabled || !cfg.dns_saved.is_empty() {
                        std::thread::spawn(dnsctl::sync);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE_ => {
            on_clipboard();
            LRESULT(0)
        }
        WM_APP_UI_EXITED => {
            core().ui_pid.store(0, Ordering::Relaxed);
            // UI ditutup: lepas memori inti yang sempat terpakai.
            SetTimer(h, T_SELFTRIM, 3000, None);
            LRESULT(0)
        }
        WM_APP_RELOAD => {
            reload();
            LRESULT(0)
        }
        WM_APP_BALLOON => {
            show_balloon();
            LRESULT(0)
        }
        WM_APP_QUIT => {
            shutdown();
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                shutdown();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        m if m != 0 && m == OPEN_UI_ID.load(Ordering::Relaxed) => {
            open_ui();
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            tray(NIM_ADD);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}
