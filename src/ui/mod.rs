//! Proses UI (egui). Hidup hanya selama jendela terbuka; menutup jendela = proses keluar total,
//! sehingga RAM UI dikembalikan ke Windows. Semua aksi lambat berjalan di thread latar.
mod monitor;
mod tabs;
mod widgets;

use crate::common::config::AppConfig;
use crate::common::ipc::{self, CoreStatus, Request, Response};
use eframe::egui;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dashboard,
    TaskManager,
    Optimize,
    Defender,
    System,
    Network,
    Utilities,
    Diagnostics,
    About,
}

#[derive(Default)]
pub struct CoreView {
    pub status: Option<CoreStatus>,
    pub connected: bool,
    pub fails: u32,
    pub logs: VecDeque<String>,
    pub last_seq: u64,
}

pub struct Toast {
    pub at: Instant,
    pub text: String,
    pub ok: bool,
}

pub type Shared<T> = Arc<Mutex<T>>;

/// Aksi berbahaya yang menunggu konfirmasi pengguna.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub yes: String,
    pub action: Box<dyn FnOnce(&mut App)>,
}

pub struct App {
    pub cfg: AppConfig,
    pub seen_rev: u64,
    pub elevated: bool,
    pub tab: Tab,
    pub core: Shared<CoreView>,
    pub ipc_tx: Sender<Request>,
    pub want_diag: Arc<AtomicBool>,
    pub toasts: Shared<VecDeque<Toast>>,
    pub mon: Shared<monitor::Snapshot>,
    pub confirm: Option<Confirm>,
    pub t: tabs::TabState,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        widgets::apply_theme(&cc.egui_ctx);
        let core: Shared<CoreView> = Arc::new(Mutex::new(CoreView::default()));
        let toasts: Shared<VecDeque<Toast>> = Arc::new(Mutex::new(VecDeque::new()));
        let want_diag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel::<Request>();
        {
            let core = core.clone();
            let toasts = toasts.clone();
            let want_diag = want_diag.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || loop {
                // Perintah dari UI dulu, lalu status.
                while let Ok(req) = rx.try_recv() {
                    let res = ipc::call(&req);
                    let (text, ok) = match res {
                        Ok(Response::Ok { msg }) => (msg, true),
                        Ok(Response::Err { msg }) => (msg, false),
                        Ok(Response::Status(_)) => (String::new(), true),
                        Err(e) => (format!("Inti WinCore tidak menjawab: {}", e), false),
                    };
                    if !text.is_empty() {
                        push_toast(&toasts, text, ok);
                    }
                }
                let since = core.lock().map(|c| c.last_seq).unwrap_or(0);
                let res = ipc::call(&Request::Status {
                    log_since: since,
                    want_diag: want_diag.load(Ordering::Relaxed),
                });
                if let Ok(mut c) = core.lock() {
                    match res {
                        Ok(Response::Status(st)) => {
                            for (seq, line) in &st.logs {
                                c.last_seq = c.last_seq.max(*seq);
                                c.logs.push_front(line.clone());
                            }
                            c.logs.truncate(300);
                            c.status = Some(*st);
                            c.connected = true;
                            c.fails = 0;
                        }
                        _ => {
                            c.fails += 1;
                            if c.fails >= 3 {
                                c.connected = false;
                            }
                        }
                    }
                }
                ctx.request_repaint();
                std::thread::sleep(Duration::from_millis(1000));
            });
        }
        let mon = Arc::new(Mutex::new(monitor::Snapshot::default()));
        monitor::spawn(mon.clone(), cc.egui_ctx.clone());
        let cfg = AppConfig::load();
        let mut app = Self {
            cfg,
            seen_rev: 0,
            elevated: crate::sys::privilege::is_elevated(),
            tab: Tab::Dashboard,
            core,
            ipc_tx: tx,
            want_diag,
            toasts,
            mon,
            confirm: None,
            t: tabs::TabState::default(),
        };
        tabs::on_start(&mut app);
        app
    }

    /// Ubah config (baca terbaru dari disk), simpan, lalu minta proses inti menerapkan.
    pub fn set_cfg<F: FnOnce(&mut AppConfig)>(&mut self, f: F) {
        self.cfg = AppConfig::update(f);
        self.send(Request::ReloadConfig);
    }

    pub fn send(&self, req: Request) {
        let _ = self.ipc_tx.send(req);
    }

    pub fn log(&self, msg: impl Into<String>) {
        self.send(Request::Log { msg: msg.into() });
    }

    pub fn toast(&self, text: impl Into<String>, ok: bool) {
        push_toast(&self.toasts, text.into(), ok);
    }

    /// Jalankan pekerjaan lambat di thread latar; hasilnya jadi notifikasi + log.
    pub fn task<F>(&self, f: F)
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        let toasts = self.toasts.clone();
        let tx = self.ipc_tx.clone();
        std::thread::spawn(move || {
            let r = f();
            let (text, ok) = match r {
                Ok(t) => (t, true),
                Err(e) => (e, false),
            };
            if !text.is_empty() {
                let _ = tx.send(Request::Log { msg: text.clone() });
                push_toast(&toasts, text, ok);
            }
        });
    }

    pub fn ask(
        &mut self,
        title: &str,
        body: &str,
        yes: &str,
        action: impl FnOnce(&mut App) + 'static,
    ) {
        self.confirm = Some(Confirm {
            title: title.into(),
            body: body.into(),
            yes: yes.into(),
            action: Box::new(action),
        });
    }

    pub fn status(&self) -> Option<CoreStatus> {
        self.core.lock().ok().and_then(|c| c.status.clone())
    }
}

pub fn push_toast(toasts: &Shared<VecDeque<Toast>>, text: String, ok: bool) {
    if let Ok(mut t) = toasts.lock() {
        t.push_back(Toast {
            at: Instant::now(),
            text,
            ok,
        });
        while t.len() > 4 {
            t.pop_front();
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Config diubah proses inti (mis. DNS dimatikan karena gagal) -> muat ulang.
        let rev = self
            .core
            .lock()
            .ok()
            .and_then(|c| c.status.as_ref().map(|s| s.config_rev))
            .unwrap_or(0);
        if rev != 0 && rev != self.seen_rev {
            self.seen_rev = rev;
            self.cfg = AppConfig::load();
        }
        self.want_diag
            .store(self.tab == Tab::Diagnostics, Ordering::Relaxed);
        tabs::draw(self, ctx);
        draw_toasts(self, ctx);
        draw_confirm(self, ctx);
        ctx.request_repaint_after(Duration::from_millis(1000));
    }
}

fn draw_toasts(app: &mut App, ctx: &egui::Context) {
    let items: Vec<(String, bool)> = match app.toasts.lock() {
        Ok(mut t) => {
            t.retain(|x| x.at.elapsed() < Duration::from_secs(6));
            t.iter().map(|x| (x.text.clone(), x.ok)).collect()
        }
        Err(_) => Vec::new(),
    };
    if items.is_empty() {
        return;
    }
    egui::Area::new(egui::Id::new("toasts"))
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            for (text, ok) in items {
                let (fg, bg) = if ok {
                    (widgets::GREEN, widgets::GREEN_BG)
                } else {
                    (widgets::RED, widgets::RED_BG)
                };
                egui::Frame::none()
                    .fill(bg)
                    .stroke(egui::Stroke::new(1.0_f32, fg))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.set_max_width(380.0);
                        ui.add(
                            egui::Label::new(egui::RichText::new(text).color(egui::Color32::WHITE))
                                .wrap(),
                        );
                    });
                ui.add_space(6.0);
            }
        });
    ctx.request_repaint_after(Duration::from_millis(500));
}

fn draw_confirm(app: &mut App, ctx: &egui::Context) {
    let Some(c) = &app.confirm else { return };
    let (title, body, yes) = (c.title.clone(), c.body.clone(), c.yes.clone());
    let mut decision: Option<bool> = None;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.add(egui::Label::new(body).wrap());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if widgets::danger_button(ui, &yes).clicked() {
                    decision = Some(true);
                }
                if ui.button("Batal").clicked() {
                    decision = Some(false);
                }
            });
        });
    match decision {
        Some(true) => {
            if let Some(c) = app.confirm.take() {
                (c.action)(app);
            }
        }
        Some(false) => app.confirm = None,
        None => {}
    }
}

fn load_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../assets/wincore-64.png");
    let dec = png::Decoder::new(&bytes[..]);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some(egui::IconData {
        rgba: buf,
        width: info.width,
        height: info.height,
    })
}

pub fn run() {
    let mut vp = egui::ViewportBuilder::default()
        .with_title(format!("WinCore {}", crate::common::VERSION))
        .with_inner_size([1080.0, 680.0])
        .with_min_inner_size([900.0, 560.0]);
    if let Some(icon) = load_icon() {
        vp = vp.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        centered: true,
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "WinCore",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    ) {
        message_box(
            "WinCore",
            &format!(
                "Jendela WinCore gagal dibuka: {}\n\nKemungkinan driver grafis belum mendukung OpenGL 2.0+. \
                 Fitur di tray tetap berjalan.",
                e
            ),
        );
    }
}

pub fn message_box(title: &str, text: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let t = crate::common::wide(title);
    let m = crate::common::wide(text);
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(m.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
