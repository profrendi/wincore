//! Semua tab UI. Fitur yang butuh Admin tetap terlihat tapi terkunci (dengan keterangan) saat
//! WinCore berjalan sebagai pengguna biasa.
use super::widgets::*;
use super::{App, Shared, Tab};
use crate::common::ipc::Request;
use crate::sys::{defender, launcher, procs, services, tweaks, update};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::sync::{Arc, Mutex};

// ====================================================================== state

#[derive(Clone, Copy, PartialEq)]
enum SortCol {
    Name,
    Pid,
    Cpu,
    Mem,
    Threads,
}

#[derive(Default)]
pub struct DefView {
    loading: bool,
    status: Option<Result<defender::Status, String>>,
    edit: Option<defender::Settings>,
}

#[derive(Default)]
pub struct SysView {
    loading: bool,
    services: Vec<Option<services::Info>>,
    tweaks: Vec<bool>,
    mem_comp: Option<Result<bool, String>>,
    plans: Vec<tweaks::PowerPlan>,
    autostart: Option<tweaks::Autostart>,
}

#[derive(Default)]
pub struct UpdView {
    busy: bool,
    available: Option<update::Available>,
    msg: String,
}

pub struct TabState {
    last_tab: Option<Tab>,
    tm_search: String,
    tm_sort: SortCol,
    tm_desc: bool,
    tm_selected: Option<u32>,
    gov_targets: String,
    def: Shared<DefView>,
    sys: Shared<SysView>,
    upd: Shared<UpdView>,
    items: Shared<Vec<launcher::Item>>,
    query: String,
    index_dir: String,
    new_domain: String,
    new_excl: String,
}

impl Default for TabState {
    fn default() -> Self {
        Self {
            last_tab: None,
            tm_search: String::new(),
            tm_sort: SortCol::Cpu,
            tm_desc: true,
            tm_selected: None,
            gov_targets: String::new(),
            def: Arc::new(Mutex::new(DefView::default())),
            sys: Arc::new(Mutex::new(SysView::default())),
            upd: Arc::new(Mutex::new(UpdView::default())),
            items: Arc::new(Mutex::new(Vec::new())),
            query: String::new(),
            index_dir: String::new(),
            new_domain: String::new(),
            new_excl: String::new(),
        }
    }
}

pub fn on_start(app: &mut App) {
    app.t.gov_targets = app.cfg.governor_targets.join("\n");
    app.t.index_dir = app.cfg.extra_index_dir.clone();
    reindex(app);
}

fn reindex(app: &App) {
    let items = app.t.items.clone();
    let dir = app.cfg.extra_index_dir.clone();
    std::thread::spawn(move || {
        let v = launcher::build(&dir);
        if let Ok(mut i) = items.lock() {
            *i = v;
        }
    });
}

fn refresh_defender(app: &App) {
    let dv = app.t.def.clone();
    if let Ok(mut d) = dv.lock() {
        if d.loading {
            return;
        }
        d.loading = true;
    }
    std::thread::spawn(move || {
        let r = defender::read();
        if let Ok(mut d) = dv.lock() {
            if let Ok(s) = &r {
                d.edit = Some(defender::Settings {
                    scan_cpu_limit: s.scan_cpu_limit.clamp(5, 100) as u8,
                    low_cpu_priority: s.low_cpu_priority,
                    throttle_scheduled_only: s.throttle_scheduled_only,
                    disable_archive_scanning: s.disable_archive_scanning,
                    disable_behavior_monitoring: s.disable_behavior_monitoring,
                });
            }
            d.status = Some(r);
            d.loading = false;
        }
    });
}

fn refresh_system(app: &App, with_mem_comp: bool) {
    let sv = app.t.sys.clone();
    if let Ok(mut s) = sv.lock() {
        if s.loading {
            return;
        }
        s.loading = true;
    }
    let elevated = app.elevated;
    std::thread::spawn(move || {
        let svcs = services::GUARDED
            .iter()
            .map(|(n, _, _)| services::query(n))
            .collect();
        let tw = tweaks::TWEAKS.iter().map(tweaks::tweak_is_on).collect();
        let plans = tweaks::power_plans();
        let auto = tweaks::autostart_status();
        let mc = if with_mem_comp && elevated {
            Some(tweaks::memory_compression())
        } else {
            None
        };
        if let Ok(mut s) = sv.lock() {
            s.services = svcs;
            s.tweaks = tw;
            s.plans = plans;
            s.autostart = Some(auto);
            if mc.is_some() {
                s.mem_comp = mc;
            }
            s.loading = false;
        }
    });
}

// ====================================================================== layout

pub fn draw(app: &mut App, ctx: &egui::Context) {
    if app.t.last_tab != Some(app.tab) {
        app.t.last_tab = Some(app.tab);
        match app.tab {
            Tab::Defender => refresh_defender(app),
            Tab::System => refresh_system(app, app.sys_needs_mc()),
            _ => {}
        }
    }
    sidebar(app, ctx);
    egui::CentralPanel::default()
        .frame(
            egui::Frame::none()
                .fill(BG_MAIN)
                .inner_margin(egui::Margin::same(16.0)),
        )
        .show(ctx, |ui| {
            let connected = app
                .core
                .lock()
                .map(|c| c.connected || c.status.is_none() && c.fails < 3)
                .unwrap_or(false);
            if !connected {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        warn(ui, "INTI WINCORE TIDAK BERJALAN");
                        ui.label("Fitur latar (tray, governor, DNS, clipboard) tidak aktif.");
                        if primary_button(ui, "Jalankan inti").clicked() {
                            let _ = std::process::Command::new(crate::common::paths::exe_path())
                                .arg("--autostart")
                                .spawn();
                        }
                    });
                });
                ui.add_space(8.0);
            }
            match app.tab {
                Tab::Dashboard => dashboard(app, ui),
                Tab::TaskManager => task_manager(app, ui),
                Tab::Optimize => optimize(app, ui),
                Tab::Defender => defender_tab(app, ui),
                Tab::System => system_tab(app, ui),
                Tab::Network => network(app, ui),
                Tab::Utilities => utilities(app, ui),
                Tab::Diagnostics => diagnostics(app, ui),
                Tab::About => about(app, ui),
            }
        });
}

impl App {
    fn sys_needs_mc(&self) -> bool {
        self.t
            .sys
            .lock()
            .map(|s| s.mem_comp.is_none())
            .unwrap_or(true)
    }
}

fn sidebar(app: &mut App, ctx: &egui::Context) {
    let snap = app.mon.lock().map(|m| m.clone()).unwrap_or_default();
    egui::SidePanel::left("sidebar")
        .resizable(false)
        .exact_width(212.0)
        .frame(
            egui::Frame::none()
                .fill(BG_SIDEBAR)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(12.0)),
        )
        .show(ctx, |ui| {
            ui.label(RichText::new("WINCORE").strong().size(19.0).color(CYAN));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("v{}", crate::common::VERSION))
                        .size(11.0)
                        .color(MUTED),
                );
                if app.elevated {
                    pill(ui, "ADMIN", GREEN, GREEN_BG);
                } else {
                    pill(ui, "PENGGUNA", AMBER, AMBER_BG);
                }
            });
            ui.add_space(10.0);
            let tabs = [
                (Tab::Dashboard, "⚡  Dashboard"),
                (Tab::TaskManager, "📊  Task Manager"),
                (Tab::Optimize, "🚀  Optimasi CPU & RAM"),
                (Tab::Defender, "🛡  Defender"),
                (Tab::System, "⚙  Layanan & Sistem"),
                (Tab::Network, "🌐  Jaringan & DNS"),
                (Tab::Utilities, "🔧  Utilitas"),
                (Tab::Diagnostics, "📈  Diagnostik & Log"),
                (Tab::About, "ℹ  Tentang & Update"),
            ];
            for (t, label) in tabs {
                let sel = app.tab == t;
                let btn = egui::Button::new(RichText::new(label).size(13.0).color(if sel {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(176, 190, 210)
                }))
                .fill(if sel {
                    Color32::from_rgba_unmultiplied(56, 189, 248, 35)
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(if sel {
                    egui::Stroke::new(1.0_f32, CYAN)
                } else {
                    egui::Stroke::NONE
                })
                .rounding(egui::Rounding::same(8.0))
                .min_size(Vec2::new(ui.available_width(), 32.0));
                if ui.add(btn).clicked() {
                    app.tab = t;
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                if !app.elevated
                    && ui
                        .add(
                            egui::Button::new("🔓 Jalankan sebagai Admin")
                                .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .clicked()
                {
                    ask_elevate(app);
                }
                ui.add_space(6.0);
                card(ui, |ui| {
                    ui.label(RichText::new("LIVE").size(10.0).strong().color(MUTED));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("CPU").size(11.5).color(CYAN));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0}%", snap.cpu)).strong());
                        });
                    });
                    ui.add(
                        egui::ProgressBar::new(snap.cpu / 100.0)
                            .desired_height(5.0)
                            .fill(CYAN),
                    );
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("RAM").size(11.5).color(PURPLE));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{}%", snap.mem.load_pct)).strong());
                        });
                    });
                    ui.add(
                        egui::ProgressBar::new(snap.mem.load_pct as f32 / 100.0)
                            .desired_height(5.0)
                            .fill(PURPLE),
                    );
                    ui.label(
                        RichText::new(format!("{} / {} MB", snap.mem.used_mb, snap.mem.total_mb))
                            .size(10.5)
                            .color(MUTED),
                    );
                });
            });
        });
}

fn ask_elevate(app: &mut App) {
    app.ask(
        "Jalankan sebagai Admin",
        "WinCore akan dimulai ulang dengan hak Administrator (muncul jendela UAC). \
         Di PC tanpa akun Admin, pilih Batal - fitur tanpa Admin tetap bisa dipakai.",
        "Lanjutkan",
        |app| app.send(Request::RestartElevated),
    );
}

fn lock_note(ui: &mut egui::Ui, elevated: bool) {
    if !elevated {
        ui.horizontal(|ui| {
            admin_lock(ui);
            muted(
                ui,
                "Bagian ini terkunci karena WinCore berjalan tanpa hak Admin.",
            );
        });
        ui.add_space(4.0);
    }
}

// ====================================================================== Dashboard

fn dashboard(app: &mut App, ui: &mut egui::Ui) {
    let snap = app.mon.lock().map(|m| m.clone()).unwrap_or_default();
    let st = app.status().unwrap_or_default();
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal(|ui| {
            heading(ui, "Dashboard");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_button(ui, "🧹 Trim RAM sekarang").on_hover_text("Angka RAM turun sementara; Windows akan mengisinya lagi saat aplikasi dipakai.").clicked() {
                    app.send(Request::TrimNow);
                }
            });
        });
        ui.add_space(6.0);
        ui.columns(2, |c| {
            graph(&mut c[0], "CPU (60 detik)", &format!("{:.1}%", snap.cpu), &format!("{} proses", snap.procs.len()), &snap.cpu_hist, CYAN, 90.0);
            graph(
                &mut c[1],
                "MEMORI (60 detik)",
                &format!("{} / {} MB", snap.mem.used_mb, snap.mem.total_mb),
                &format!("Tersedia {} MB · Commit {} / {} MB", snap.mem.avail_mb, snap.mem.commit_used_mb, snap.mem.commit_limit_mb),
                &snap.ram_hist,
                PURPLE,
                90.0,
            );
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "RAM yang dipakai WinCore");
            ui.horizontal_wrapped(|ui| {
                pill(ui, &format!("Inti (tray): {:.1} MB", st.core_private_kb as f64 / 1024.0), CYAN, Color32::from_rgb(16, 44, 60));
                pill(ui, &format!("Jendela ini: {:.1} MB", snap.ui_private_kb as f64 / 1024.0), PURPLE, Color32::from_rgb(44, 26, 66));
            });
            muted(ui, "Angka = private bytes. Saat jendela ini ditutup, prosesnya keluar total dan RAM-nya dikembalikan ke Windows - yang tersisa hanya inti di tray.");
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "Status fitur");
            ui.add_space(4.0);
            let cfg = app.cfg.clone();
            ui.horizontal_wrapped(|ui| {
                badge(ui, cfg.governor_enabled, "Governor", "Governor");
                badge(ui, cfg.foreground_boost, "Boost jendela aktif", "Boost jendela aktif");
                badge(ui, cfg.trimmer_enabled, "Auto Trim", "Auto Trim");
                badge(ui, st.dns.active, "DNS Adblock", "DNS Adblock");
                badge(ui, cfg.clipboard_enabled, "Clipboard", "Clipboard");
                badge(ui, st.timer_active, "Timer 0,5 ms", "Timer 0,5 ms");
            });
            ui.add_space(6.0);
            if !st.throttled.is_empty() {
                let names: Vec<String> = st.throttled.iter().map(|(p, n)| format!("{} ({})", n, p)).collect();
                ui.label(RichText::new(format!("Dibatasi Governor: {}", names.join(", "))).size(11.5).color(AMBER));
            }
            if let Some((p, n)) = &st.boosted {
                ui.label(RichText::new(format!("Jendela aktif dinaikkan: {} ({})", n, p)).size(11.5).color(GREEN));
            }
            if !st.frozen.is_empty() {
                ui.horizontal(|ui| {
                    let names: Vec<String> = st.frozen.iter().map(|(_, n)| n.clone()).collect();
                    ui.label(RichText::new(format!("Dibekukan: {}", names.join(", "))).size(11.5).color(AMBER));
                    if ui.small_button("Lanjutkan semua").clicked() {
                        app.send(Request::ResumeAll);
                    }
                });
            }
            if !st.last_trim.is_empty() {
                muted(ui, &format!("Trim terakhir: {}", st.last_trim));
            }
        });
        if !app.elevated {
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    warn(ui, "MODE PENGGUNA");
                    muted(ui, "Defender, Service Guard, DNS, Firewall, Purge Standby dan tweak sistem terkunci. Aksi proses hanya untuk aplikasi milikmu.");
                });
                if ui.button("🔓 Jalankan sebagai Admin").clicked() {
                    ask_elevate(app);
                }
            });
        }
    });
}

// ====================================================================== Task Manager

fn task_manager(app: &mut App, ui: &mut egui::Ui) {
    let snap = app.mon.lock().map(|m| m.clone()).unwrap_or_default();
    let st = app.status().unwrap_or_default();
    let frozen: std::collections::HashSet<u32> = st.frozen.iter().map(|(p, _)| *p).collect();
    let throttled: std::collections::HashSet<u32> = st.throttled.iter().map(|(p, _)| *p).collect();
    ui.horizontal(|ui| {
        heading(ui, "Task Manager");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            pill(ui, "LIVE 1 dtk", GREEN, GREEN_BG);
        });
    });
    ui.columns(2, |c| {
        graph(
            &mut c[0],
            "CPU",
            &format!("{:.1}%", snap.cpu),
            &format!("{} proses", snap.procs.len()),
            &snap.cpu_hist,
            CYAN,
            46.0,
        );
        graph(
            &mut c[1],
            "MEMORI",
            &format!("{}%", snap.mem.load_pct),
            &format!("{} / {} MB", snap.mem.used_mb, snap.mem.total_mb),
            &snap.ram_hist,
            PURPLE,
            46.0,
        );
    });
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.t.tm_search)
                .hint_text("Cari proses (brave, svchost, ...)")
                .desired_width(260.0),
        );
        if !app.t.tm_search.is_empty() && ui.button("✕").clicked() {
            app.t.tm_search.clear();
        }
        muted(
            ui,
            "Kolom Memori = private working set (sama seperti Task Manager Windows).",
        );
    });

    let q = app.t.tm_search.to_lowercase();
    let mut rows: Vec<_> = snap
        .procs
        .iter()
        .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.pid.to_string() == q)
        .cloned()
        .collect();
    let (col, desc) = (app.t.tm_sort, app.t.tm_desc);
    rows.sort_by(|a, b| {
        let o = match col {
            SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortCol::Pid => a.pid.cmp(&b.pid),
            SortCol::Cpu => a
                .cpu
                .partial_cmp(&b.cpu)
                .unwrap_or(std::cmp::Ordering::Equal),
            SortCol::Mem => a.mem.cmp(&b.mem),
            SortCol::Threads => a.threads.cmp(&b.threads),
        };
        if desc {
            o.reverse()
        } else {
            o
        }
    });

    let widths = [230.0, 70.0, 70.0, 100.0, 70.0, 110.0];
    egui::Frame::none()
        .fill(Color32::from_rgb(29, 37, 54))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut head = |ui: &mut egui::Ui, c: SortCol, title: &str, w: f32| {
                    let arrow = if app.t.tm_sort == c {
                        if app.t.tm_desc {
                            " ▼"
                        } else {
                            " ▲"
                        }
                    } else {
                        ""
                    };
                    let r = ui.add_sized(
                        [w, 20.0],
                        egui::Button::new(
                            RichText::new(format!("{}{}", title, arrow))
                                .strong()
                                .size(12.0),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(egui::Stroke::NONE),
                    );
                    if r.clicked() {
                        if app.t.tm_sort == c {
                            app.t.tm_desc = !app.t.tm_desc;
                        } else {
                            app.t.tm_sort = c;
                            app.t.tm_desc =
                                matches!(c, SortCol::Cpu | SortCol::Mem | SortCol::Threads);
                        }
                    }
                };
                head(ui, SortCol::Name, "Nama", widths[0]);
                head(ui, SortCol::Pid, "PID", widths[1]);
                head(ui, SortCol::Cpu, "CPU", widths[2]);
                head(ui, SortCol::Mem, "Memori", widths[3]);
                head(ui, SortCol::Threads, "Thread", widths[4]);
                ui.add_sized(
                    [widths[5], 20.0],
                    egui::Label::new(RichText::new("Prioritas").strong().size(12.0)),
                );
                ui.label(RichText::new("Status").strong().size(12.0));
            });
        });
    let table_h = (ui.available_height() - 92.0).max(140.0);
    let mut clicked: Option<u32> = None;
    egui::ScrollArea::vertical()
        .id_salt("tm")
        .max_height(table_h)
        .auto_shrink([false, false])
        .show_rows(ui, 24.0, rows.len(), |ui, range| {
            for i in range {
                let p = &rows[i];
                let sel = app.t.tm_selected == Some(p.pid);
                let bg = if sel {
                    Color32::from_rgba_unmultiplied(56, 189, 248, 45)
                } else if i % 2 == 1 {
                    Color32::from_rgb(21, 27, 40)
                } else {
                    Color32::TRANSPARENT
                };
                let r = egui::Frame::none()
                    .fill(bg)
                    .inner_margin(egui::Margin::symmetric(10.0, 2.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [widths[0], 20.0],
                                egui::Label::new(
                                    RichText::new(&p.name).size(12.5).color(if p.accessible {
                                        TEXT
                                    } else {
                                        MUTED
                                    }),
                                )
                                .truncate(),
                            );
                            ui.add_sized(
                                [widths[1], 20.0],
                                egui::Label::new(
                                    RichText::new(p.pid.to_string()).size(12.0).color(MUTED),
                                ),
                            );
                            let cc = if p.cpu >= 25.0 {
                                RED
                            } else if p.cpu >= 8.0 {
                                AMBER
                            } else {
                                TEXT
                            };
                            ui.add_sized(
                                [widths[2], 20.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.1}%", p.cpu)).size(12.0).color(cc),
                                ),
                            );
                            let mc = if p.mem >= 300 * 1024 * 1024 {
                                AMBER
                            } else {
                                TEXT
                            };
                            ui.add_sized(
                                [widths[3], 20.0],
                                egui::Label::new(RichText::new(fmt_mb(p.mem)).size(12.0).color(mc)),
                            );
                            ui.add_sized(
                                [widths[4], 20.0],
                                egui::Label::new(
                                    RichText::new(p.threads.to_string()).size(12.0).color(MUTED),
                                ),
                            );
                            ui.add_sized(
                                [widths[5], 20.0],
                                egui::Label::new(RichText::new(p.priority).size(12.0).color(MUTED)),
                            );
                            if frozen.contains(&p.pid) {
                                ui.label(RichText::new("❄ Beku").size(11.5).color(AMBER));
                            } else if throttled.contains(&p.pid) {
                                ui.label(RichText::new("Dibatasi").size(11.5).color(AMBER));
                            } else if !p.accessible && p.pid > 4 {
                                ui.label(RichText::new("Terlindungi").size(11.5).color(MUTED));
                            }
                        });
                    });
                if r.response.interact(egui::Sense::click()).clicked() {
                    clicked = Some(p.pid);
                }
            }
        });
    if clicked.is_some() {
        app.t.tm_selected = clicked;
    }
    ui.add_space(6.0);
    let selected = app
        .t
        .tm_selected
        .and_then(|pid| snap.procs.iter().find(|p| p.pid == pid).cloned());
    card(ui, |ui| {
        match selected {
        None => muted(ui, "Klik satu proses untuk Trim, Freeze, Batasi, ubah prioritas, blokir internet, atau End Task."),
        Some(p) => {
            let freeze_block = procs::protection_reason(&p.name, p.pid, procs::Action::Freeze);
            let kill_block = procs::protection_reason(&p.name, p.pid, procs::Action::Kill);
            let tune_block = procs::protection_reason(&p.name, p.pid, procs::Action::Tune);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} (PID {})", p.name, p.pid)).strong().color(CYAN));
                ui.separator();
                let en = tune_block.is_none();
                if ui.add_enabled(en, egui::Button::new("🧹 Trim")).clicked() {
                    let (pid, name) = (p.pid, p.name.clone());
                    app.task(move || if procs::trim(pid) { Ok(format!("Trim {}", name)) } else { Err(format!("Gagal trim {} (butuh Admin?)", name)) });
                }
                if frozen.contains(&p.pid) {
                    if ui.button("▶ Lanjutkan").clicked() {
                        app.send(Request::Resume { pid: p.pid });
                    }
                } else if ui.add_enabled(freeze_block.is_none(), egui::Button::new("❄ Freeze")).on_disabled_hover_text(freeze_block.unwrap_or("")).clicked() {
                    app.send(Request::Freeze { pid: p.pid, name: p.name.clone() });
                }
                if ui.add_enabled(en, egui::Button::new("🍃 Batasi")).on_hover_text("Prioritas rendah + EcoQoS + I/O sangat rendah + setengah core").clicked() {
                    let (pid, name) = (p.pid, p.name.clone());
                    app.task(move || match procs::throttle(pid, &name) {
                        Some(_) => Ok(format!("{} dibatasi (tombol Normal untuk mengembalikan)", name)),
                        None => Err(format!("Gagal membatasi {} (butuh Admin?)", name)),
                    });
                }
                if ui.add_enabled(en, egui::Button::new("↺ Normal")).on_hover_text("Kembalikan prioritas, EcoQoS, I/O dan semua core").clicked() {
                    let (pid, name) = (p.pid, p.name.clone());
                    app.task(move || if procs::reset_normal(pid) { Ok(format!("{} kembali normal", name)) } else { Err(format!("Gagal mengubah {}", name)) });
                }
                ui.add_enabled_ui(en, |ui| {
                    ui.menu_button("Prioritas ▾", |ui| {
                        for (label, cls) in [("Rendah", procs::PRIO_IDLE), ("Di bawah normal", procs::PRIO_BELOW), ("Normal", procs::PRIO_NORMAL), ("Di atas normal", procs::PRIO_ABOVE)] {
                            if ui.button(label).clicked() {
                                let (pid, name) = (p.pid, p.name.clone());
                                app.task(move || if procs::set_priority(pid, cls) { Ok(format!("{} -> {}", name, label)) } else { Err(format!("Gagal mengubah prioritas {}", name)) });
                                ui.close_menu();
                            }
                        }
                    });
                });
                let rule = crate::sys::firewall::rule_name(&p.name);
                let blocked = app.cfg.firewall_blocked.iter().any(|b| b.rule == rule);
                if blocked {
                    if ui.add_enabled(app.elevated, egui::Button::new("🌐 Buka blokir")).clicked() {
                        unblock_app(app, rule);
                    }
                } else if ui.add_enabled(app.elevated && en, egui::Button::new("🚫 Blokir internet")).on_disabled_hover_text("Butuh Admin").clicked() {
                    block_app(app, p.pid, p.name.clone());
                }
                if ui.add_enabled(kill_block.is_none(), egui::Button::new(RichText::new("✖ End Task").color(Color32::WHITE)).fill(Color32::from_rgb(153, 27, 27)))
                    .on_disabled_hover_text(kill_block.unwrap_or(""))
                    .clicked()
                {
                    let (pid, name) = (p.pid, p.name.clone());
                    app.ask("End Task", &format!("Hentikan paksa {} (PID {})? Pekerjaan yang belum disimpan di aplikasi ini akan hilang.", name, pid), "End Task", move |app| {
                        app.task(move || if procs::kill(pid) { Ok(format!("End Task: {}", name)) } else { Err(format!("Gagal menghentikan {} (butuh Admin?)", name)) });
                        app.t.tm_selected = None;
                    });
                }
            });
        }
    }
    });
}

fn block_app(app: &mut App, pid: u32, name: String) {
    let Some(path) = procs::exe_path_of(pid) else {
        app.toast("Lokasi file program tidak bisa dibaca", false);
        return;
    };
    // netsh bisa ~1 detik: jalankan di latar supaya jendela tidak macet.
    let tx = app.ipc_tx.clone();
    app.task(move || {
        let rule = crate::sys::firewall::rule_name(&name);
        crate::sys::firewall::block(&rule, &path)?;
        let entry = crate::common::config::BlockedApp {
            name: name.clone(),
            path,
            rule,
        };
        crate::common::config::AppConfig::update(|c| {
            if !c.firewall_blocked.iter().any(|b| b.rule == entry.rule) {
                c.firewall_blocked.push(entry.clone());
            }
        });
        let _ = tx.send(Request::ReloadConfig);
        Ok(format!("Internet {} diblokir", name))
    });
}

fn unblock_app(app: &mut App, rule: String) {
    let tx = app.ipc_tx.clone();
    app.task(move || {
        crate::sys::firewall::unblock(&rule)?;
        crate::common::config::AppConfig::update(|c| c.firewall_blocked.retain(|b| b.rule != rule));
        let _ = tx.send(Request::ReloadConfig);
        Ok(format!("Blokir internet dibuka: {}", rule))
    });
}

// ====================================================================== Optimasi

fn optimize(app: &mut App, ui: &mut egui::Ui) {
    let el = app.elevated;
    egui::ScrollArea::vertical().show(ui, |ui| {
        heading(ui, "Optimasi CPU & RAM");
        ui.add_space(6.0);
        card(ui, |ui| {
            section(ui, "CPU");
            let mut v = app.cfg.governor_enabled;
            if toggle_row(ui, "CPU Governor", "Membatasi proses latar berat (Windows Update, installer, indexer, updater) yang TIDAK sedang kamu pakai: prioritas rendah + EcoQoS + I/O rendah + setengah core. Dicek tiap 15 detik (bukan terus-menerus). Begitu proses itu kamu pakai, atau fitur dimatikan, kondisinya dikembalikan persis. Tanpa Admin hanya berlaku untuk proses milikmu.", &mut v, true) {
                app.set_cfg(|c| c.governor_enabled = v);
            }
            ui.collapsing("Daftar proses target Governor", |ui| {
                muted(ui, "Satu nama .exe per baris.");
                ui.add(egui::TextEdit::multiline(&mut app.t.gov_targets).desired_rows(6).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    if ui.button("Simpan daftar").clicked() {
                        let list: Vec<String> = app.t.gov_targets.lines().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
                        app.set_cfg(|c| c.governor_targets = list);
                        app.toast("Daftar target disimpan", true);
                    }
                    if ui.button("Kembalikan default").clicked() {
                        app.t.gov_targets = crate::common::config::DEFAULT_GOVERNOR_TARGETS.join("\n");
                    }
                });
            });
            ui.separator();
            let mut v = app.cfg.foreground_boost;
            if toggle_row(ui, "Boost jendela aktif", "Aplikasi yang sedang kamu pakai dinaikkan dari Normal ke 'Di atas normal', dan dikembalikan saat kamu pindah jendela. Berbasis event Windows (0% CPU saat diam).", &mut v, true) {
                app.set_cfg(|c| c.foreground_boost = v);
            }
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "RAM");
            let mut v = app.cfg.trimmer_enabled;
            if toggle_row(ui, "Auto Trim RAM", "Saat RAM tersedia di bawah ambang, working set aplikasi latar dikosongkan (jendela aktif tidak disentuh). Jujur: angka RAM turun sementara lalu terisi lagi saat aplikasi dipakai; berguna saat RAM benar-benar hampir penuh, bukan untuk dipakai terus.", &mut v, true) {
                app.set_cfg(|c| c.trimmer_enabled = v);
            }
            ui.horizontal(|ui| {
                ui.label("Ambang RAM tersedia:");
                let mut t = app.cfg.trim_threshold_mb;
                if ui.add(egui::DragValue::new(&mut t).range(256..=16384).speed(32).suffix(" MB")).changed() {
                    app.set_cfg(|c| c.trim_threshold_mb = t);
                }
                ui.label("Cek tiap:");
                let mut i = app.cfg.trim_interval_sec;
                if ui.add(egui::DragValue::new(&mut i).range(30..=3600).speed(10).suffix(" dtk")).changed() {
                    app.set_cfg(|c| c.trim_interval_sec = i);
                }
            });
            ui.separator();
            let mut v = app.cfg.purge_standby;
            if toggle_row(ui, "Ikut kosongkan Standby List", "Membuang cache file Windows saat trim. Cache ini sebenarnya RAM 'tersedia', jadi mengosongkannya membuat file dibaca ulang dari disk. Matikan kecuali ada game/aplikasi yang tersendat karena standby penuh.", &mut v, el) {
                app.set_cfg(|c| c.purge_standby = v);
            }
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "Timer");
            let mut v = app.cfg.timer_res_enabled;
            if toggle_row(ui, "Resolusi timer 0,5 ms", "Jujur: sejak Windows 10 versi 2004, permintaan timer berlaku per-proses. Jadi ini hampir tidak berefek ke game/video lain dan sedikit menambah pemakaian daya. Disediakan supaya bisa kamu uji sendiri.", &mut v, true) {
                app.set_cfg(|c| c.timer_res_enabled = v);
            }
        });
    });
}

// ====================================================================== Defender

fn defender_tab(app: &mut App, ui: &mut egui::Ui) {
    let el = app.elevated;
    let (loading, status, edit) = match app.t.def.lock() {
        Ok(d) => (d.loading, d.status.clone(), d.edit.clone()),
        Err(_) => (false, None, None),
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal(|ui| {
            heading(ui, "Microsoft Defender");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!loading, egui::Button::new("🔄 Baca ulang status")).clicked() {
                    refresh_defender(app);
                }
            });
        });
        muted(ui, "Dibaca langsung lewat WMI (tanpa PowerShell, jadi tidak memicu lonjakan CPU Defender).");
        ui.add_space(6.0);
        lock_note(ui, el);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section(ui, "Status");
                match &status {
                    None => warn(ui, "MEMBACA..."),
                    Some(Err(e)) => warn(ui, e),
                    Some(Ok(s)) => {
                        badge(ui, s.antivirus_enabled, "Defender aktif", "Defender mati");
                        badge(ui, s.realtime_enabled, "Real-time ON", "Real-time OFF");
                        if s.tamper_protected {
                            warn(ui, "Tamper Protection ON");
                        } else {
                            pill(ui, "Tamper Protection OFF", MUTED, BG_MAIN);
                        }
                    }
                }
                if loading {
                    ui.spinner();
                }
            });
            if let Some(Ok(s)) = &status {
                if s.tamper_protected {
                    muted(ui, "Tamper Protection menolak perubahan DisableBehaviorMonitoring secara diam-diam. Status di bawah selalu dibaca ulang setelah diterapkan, jadi yang tampil adalah kondisi asli Windows.");
                }
            }
        });
        ui.add_space(8.0);
        if let Some(mut e) = edit {
            let before = e.clone();
            card(ui, |ui| {
                section(ui, "Pengaturan pemindaian");
                ui.add_enabled_ui(el, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Batas CPU saat scan (ScanAvgCPULoadFactor):");
                        ui.add(egui::Slider::new(&mut e.scan_cpu_limit, 5..=100).suffix("%"));
                    });
                });
                let mut v = e.low_cpu_priority;
                if toggle_row(ui, "Prioritas CPU rendah saat scan (EnableLowCpuPriority)", "Pemindaian terjadwal berjalan di prioritas rendah.", &mut v, el) {
                    e.low_cpu_priority = v;
                }
                let mut v = !e.throttle_scheduled_only;
                if toggle_row(ui, "Batas CPU berlaku untuk semua scan", "ThrottleForScheduledScanOnly = False. Default Windows hanya membatasi scan terjadwal.", &mut v, el) {
                    e.throttle_scheduled_only = !v;
                }
                let mut v = e.disable_archive_scanning;
                if toggle_row(ui, "Lewati isi arsip ZIP/RAR saat scan (DisableArchiveScanning)", "⚠ Menurunkan perlindungan. Catatan jujur: file hasil ekstrak tetap dipindai real-time, jadi lonjakan saat ekstrak biasanya tidak hilang.", &mut v, el) {
                    e.disable_archive_scanning = v;
                }
                let mut v = e.disable_behavior_monitoring;
                if toggle_row(ui, "Matikan Behavior Monitoring", "⚠ Menurunkan perlindungan cukup besar (deteksi perilaku/ransomware). Butuh Tamper Protection OFF.", &mut v, el) {
                    e.disable_behavior_monitoring = v;
                }
                ui.add_space(6.0);
                if ui.add_enabled(el && !loading, egui::Button::new(RichText::new("💾 Terapkan & verifikasi").strong()).fill(Color32::from_rgb(20, 83, 128))).clicked() {
                    let st = e.clone();
                    let dv = app.t.def.clone();
                    let weakening = st.disable_behavior_monitoring || st.disable_archive_scanning;
                    let run = move |app: &mut App| {
                        app.task(move || {
                            let r = defender::apply(&st).map(|via| format!("Setting Defender diterapkan {}", via));
                            if let Ok(mut d) = dv.lock() {
                                d.loading = false;
                            }
                            r
                        });
                        // baca ulang beberapa detik kemudian untuk verifikasi
                        let dv2 = app.t.def.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_secs(3));
                            if let Ok(r) = Ok::<_, ()>(defender::read()) {
                                if let Ok(mut d) = dv2.lock() {
                                    if let Ok(s) = &r {
                                        d.edit = Some(defender::Settings {
                                            scan_cpu_limit: s.scan_cpu_limit.clamp(5, 100) as u8,
                                            low_cpu_priority: s.low_cpu_priority,
                                            throttle_scheduled_only: s.throttle_scheduled_only,
                                            disable_archive_scanning: s.disable_archive_scanning,
                                            disable_behavior_monitoring: s.disable_behavior_monitoring,
                                        });
                                    }
                                    d.status = Some(r);
                                }
                            }
                        });
                    };
                    if weakening {
                        app.ask("Kurangi perlindungan Defender?", "Pengaturan ini menurunkan perlindungan antivirus. Lanjutkan hanya bila kamu paham risikonya.", "Terapkan", run);
                    } else {
                        run(app);
                    }
                }
            });
            if e != before {
                if let Ok(mut d) = app.t.def.lock() {
                    d.edit = Some(e);
                }
            }
            ui.add_space(8.0);
        }
        card(ui, |ui| {
            section(ui, "Folder exclusion");
            muted(ui, "Folder yang dikecualikan tidak dipindai. Gunakan seperlunya (mis. folder kerja skrip/portable).");
            ui.add_enabled_ui(el, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut app.t.new_excl).hint_text(r"Contoh: D:\Portable").desired_width(340.0));
                    if ui.button("+ Tambah").clicked() {
                        let p = app.t.new_excl.trim().to_string();
                        app.t.new_excl.clear();
                        let dv = app.t.def.clone();
                        app.task(move || {
                            let r = defender::add_exclusion(&p).map(|via| format!("Exclusion ditambah: {} ({})", p, via));
                            if let Ok(s) = defender::read() {
                                if let Ok(mut d) = dv.lock() {
                                    d.status = Some(Ok(s));
                                }
                            }
                            r
                        });
                    }
                    let brave = defender::brave_cache_dirs();
                    if !brave.is_empty() && ui.button("⚡ Cache Brave").on_hover_text(brave.join("\n")).clicked() {
                        let dv = app.t.def.clone();
                        app.task(move || {
                            let mut msgs = Vec::new();
                            for p in &brave {
                                match defender::add_exclusion(p) {
                                    Ok(_) => msgs.push(format!("OK: {}", p)),
                                    Err(e) => return Err(e),
                                }
                            }
                            if let Ok(s) = defender::read() {
                                if let Ok(mut d) = dv.lock() {
                                    d.status = Some(Ok(s));
                                }
                            }
                            Ok(format!("Exclusion cache Brave ditambah ({})", msgs.len()))
                        });
                    }
                });
            });
            if let Some(Ok(s)) = &status {
                if s.exclusions_hidden {
                    muted(ui, "Windows menyembunyikan daftar exclusion untuk pengguna non-admin.");
                } else if s.exclusions.is_empty() {
                    muted(ui, "Belum ada folder exclusion.");
                }
                for ex in &s.exclusions {
                    ui.horizontal(|ui| {
                        pill(ui, "EXCLUDED", CYAN, Color32::from_rgb(16, 44, 60));
                        ui.label(ex);
                        if ui.add_enabled(el, egui::Button::new("Hapus").small()).clicked() {
                            let p = ex.clone();
                            let dv = app.t.def.clone();
                            app.task(move || {
                                let r = defender::remove_exclusion(&p).map(|via| format!("Exclusion dihapus: {} ({})", p, via));
                                if let Ok(s) = defender::read() {
                                    if let Ok(mut d) = dv.lock() {
                                        d.status = Some(Ok(s));
                                    }
                                }
                                r
                            });
                        }
                    });
                }
            }
        });
    });
}

// ====================================================================== Layanan & Sistem

fn system_tab(app: &mut App, ui: &mut egui::Ui) {
    let el = app.elevated;
    let (loading, svcs, tw, mc, plans, auto) = match app.t.sys.lock() {
        Ok(s) => (
            s.loading,
            s.services.clone(),
            s.tweaks.clone(),
            s.mem_comp.clone(),
            s.plans.clone(),
            s.autostart.clone(),
        ),
        Err(_) => return,
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal(|ui| {
            heading(ui, "Layanan & Sistem");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!loading, egui::Button::new("🔄 Segarkan")).clicked() {
                    refresh_system(app, true);
                }
                if loading {
                    ui.spinner();
                }
            });
        });
        ui.add_space(6.0);
        lock_note(ui, el);

        // --- Service Guard
        card(ui, |ui| {
            section(ui, "Service Guard");
            muted(ui, "Start type asli disimpan sebelum diubah, dan 'Kembalikan' memulihkannya persis.");
            ui.add_space(4.0);
            for (i, (name, label, warning)) in services::GUARDED.iter().enumerate() {
                let info = svcs.get(i).cloned().flatten();
                let original = app.cfg.service_original.get(*name).copied();
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 260.0).max(220.0));
                        ui.label(RichText::new(format!("{} ({})", label, name)).strong());
                        let detail = match &info {
                            Some(inf) => format!("Mulai: {}{}", services::start_type_label(inf.start_type), original.map(|o| format!(" · asli: {}", services::start_type_label(o))).unwrap_or_default()),
                            None => "Tidak ditemukan di PC ini".into(),
                        };
                        muted(ui, &detail);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let Some(inf) = info.clone() else { return };
                        let disabled = inf.start_type == services::START_DISABLED;
                        if disabled {
                            let target = original.unwrap_or(services::START_MANUAL);
                            let lbl = if original.is_some() { "Kembalikan" } else { "Nyalakan (Manual)" };
                            if ui.add_enabled(el, egui::Button::new(lbl)).clicked() {
                                let n = name.to_string();
                                let tx = app.ipc_tx.clone();
                                // Nilai asli baru dihapus dari config SETELAH berhasil dikembalikan.
                                app.task(move || {
                                    services::restore(&n, target)?;
                                    crate::common::config::AppConfig::update(|c| {
                                        c.service_original.remove(&n);
                                    });
                                    let _ = tx.send(Request::ReloadConfig);
                                    Ok(format!("{} dikembalikan ({})", n, services::start_type_label(target)))
                                });
                                refresh_later(app);
                            }
                        } else if ui.add_enabled(el, egui::Button::new("Matikan")).clicked() {
                            let n = name.to_string();
                            let w = warning.to_string();
                            app.ask(&format!("Matikan {}?", label), &format!("{}\n\nService akan dihentikan dan diset Nonaktif. Bisa dikembalikan kapan saja dari sini.", w), "Matikan", move |app| {
                                let tx = app.ipc_tx.clone();
                                // Start type asli disimpan HANYA bila service berhasil dimatikan.
                                app.task(move || {
                                    let orig = services::disable(&n)?;
                                    crate::common::config::AppConfig::update(|c| {
                                        c.service_original.entry(n.clone()).or_insert(orig);
                                    });
                                    let _ = tx.send(Request::ReloadConfig);
                                    Ok(format!("{} dimatikan (asli: {})", n, services::start_type_label(orig)))
                                });
                                refresh_later(app);
                            });
                        }
                        let (txt, fg, bg) = match inf.state {
                            services::State::Running => ("● Berjalan", GREEN, GREEN_BG),
                            services::State::Stopped => ("○ Berhenti", RED, RED_BG),
                            services::State::Pending => ("… Proses", AMBER, AMBER_BG),
                            services::State::Unknown => ("?", MUTED, BG_MAIN),
                        };
                        pill(ui, txt, fg, bg);
                    });
                });
                ui.separator();
            }
        });
        ui.add_space(8.0);

        // --- Tweaks
        card(ui, |ui| {
            section(ui, "Tweak sistem");
            for (i, t) in tweaks::TWEAKS.iter().enumerate() {
                let mut on = tw.get(i).copied().unwrap_or(false);
                if toggle_row(ui, t.title, t.desc, &mut on, el) {
                    let key = t.key.to_string();
                    if on {
                        match tweaks::tweak_enable(t) {
                            Ok(orig) => {
                                app.set_cfg(|c| {
                                    c.tweak_original.entry(key.clone()).or_insert(orig);
                                });
                                app.log(format!("Tweak aktif: {}", t.title));
                            }
                            Err(e) => app.toast(e, false),
                        }
                    } else {
                        let default = if t.key == "ntfs_8dot3" { 2 } else { 10 };
                        let orig = app.cfg.tweak_original.get(&key).copied().unwrap_or(default);
                        match tweaks::tweak_restore(t, orig) {
                            Ok(()) => {
                                app.set_cfg(|c| {
                                    c.tweak_original.remove(&key);
                                });
                                app.log(format!("Tweak dikembalikan: {}", t.title));
                            }
                            Err(e) => app.toast(e, false),
                        }
                    }
                    refresh_later(app);
                }
                ui.separator();
            }
            // Memory Compression
            match &mc {
                Some(Ok(on)) => {
                    let mut v = *on;
                    if toggle_row(ui, "Memory Compression", "Mengompres RAM yang jarang dipakai. ON = RAM lebih lega, sedikit beban CPU. OFF = CPU lebih ringan, RAM lebih cepat penuh. Butuh service SysMain menyala.", &mut v, el) {
                        let sv = app.t.sys.clone();
                        app.task(move || {
                            let r = tweaks::set_memory_compression(v).map(|_| format!("Memory Compression {}", if v { "ON" } else { "OFF" }));
                            if let Ok(mut s) = sv.lock() {
                                s.mem_comp = Some(tweaks::memory_compression());
                            }
                            r
                        });
                    }
                }
                Some(Err(e)) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Memory Compression").strong());
                        warn(ui, &format!("Tidak terbaca: {}", e.chars().take(80).collect::<String>()));
                    });
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Memory Compression").strong());
                        if el {
                            muted(ui, "Status dibaca saat Segarkan (memakai PowerShell sesaat).");
                        } else {
                            admin_lock(ui);
                        }
                    });
                }
            }
        });
        ui.add_space(8.0);

        // --- Power plan
        card(ui, |ui| {
            section(ui, "Power Plan");
            ui.horizontal_wrapped(|ui| {
                for p in &plans {
                    let r = ui.selectable_label(p.active, RichText::new(&p.name).strong());
                    if r.clicked() && !p.active {
                        let g = p.guid;
                        let name = p.name.clone();
                        app.task(move || tweaks::set_power_plan(&g).map(|_| format!("Power Plan: {}", name)));
                        refresh_later(app);
                    }
                }
                if plans.is_empty() {
                    muted(ui, "Daftar Power Plan tidak terbaca.");
                }
            });
        });
        ui.add_space(8.0);

        // --- Autostart
        card(ui, |ui| {
            section(ui, "Jalankan saat login");
            let st = auto.unwrap_or_default();
            let mut on = st.user_run || st.admin_task;
            let desc = if el {
                "Mode Admin: lewat Task Scheduler (hak tertinggi, tanpa pop-up UAC, tetap jalan saat pakai baterai, tidak berhenti setelah 3 hari)."
            } else {
                "Mode pengguna: lewat registry Run milikmu (tanpa Admin). Fitur Admin tidak aktif saat dijalankan dengan cara ini."
            };
            if toggle_row(ui, "Autostart WinCore", desc, &mut on, true) {
                app.task(move || if on { tweaks::enable_autostart(el) } else { tweaks::disable_autostart(el) });
                refresh_later(app);
            }
            if st.admin_task {
                muted(ui, "Terdaftar di Task Scheduler (Admin).");
            } else if st.user_run {
                muted(ui, "Terdaftar di registry Run (pengguna).");
            }
        });
        ui.add_space(8.0);

        // --- Temp cleaner
        card(ui, |ui| {
            section(ui, "Bersihkan file sementara");
            muted(ui, &format!(
                "Folder: {}. Hanya file yang lebih tua dari batas umur; tidak pernah mengikuti shortcut/junction.",
                tweaks::temp_dirs(el).iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
            ));
            ui.horizontal(|ui| {
                ui.label("Umur minimal:");
                let mut h = app.cfg.temp_min_age_hours;
                if ui.add(egui::DragValue::new(&mut h).range(1..=720).suffix(" jam")).changed() {
                    app.set_cfg(|c| c.temp_min_age_hours = h);
                }
                if primary_button(ui, "🧹 Bersihkan").clicked() {
                    let age = app.cfg.temp_min_age_hours;
                    app.task(move || {
                        let (n, b) = tweaks::clean_temp(el, age);
                        Ok(format!("Temp: {} file dihapus ({:.1} MB)", n, b as f64 / 1048576.0))
                    });
                }
            });
        });
    });
}

fn refresh_later(app: &App) {
    let sv = app.t.sys.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let svcs = services::GUARDED
            .iter()
            .map(|(n, _, _)| services::query(n))
            .collect();
        let tw = tweaks::TWEAKS.iter().map(tweaks::tweak_is_on).collect();
        let plans = tweaks::power_plans();
        let auto = tweaks::autostart_status();
        if let Ok(mut s) = sv.lock() {
            s.services = svcs;
            s.tweaks = tw;
            s.plans = plans;
            s.autostart = Some(auto);
        }
    });
}

// ====================================================================== Jaringan

fn network(app: &mut App, ui: &mut egui::Ui) {
    let el = app.elevated;
    let st = app.status().unwrap_or_default();
    egui::ScrollArea::vertical().show(ui, |ui| {
        heading(ui, "Jaringan & DNS");
        ui.add_space(6.0);
        lock_note(ui, el);
        card(ui, |ui| {
            let mut v = app.cfg.dns_enabled;
            if toggle_row(ui, "DNS Adblock & sinkhole telemetri", "Server DNS lokal (127.0.0.1 / ::1) memblokir domain iklan/telemetri untuk semua aplikasi. DNS asli tiap adapter disimpan dan dikembalikan persis saat dimatikan / WinCore keluar. Catatan: Brave dengan 'DNS aman' aktif tidak lewat sini (Brave sudah punya adblock sendiri).", &mut v, el) {
                app.set_cfg(|c| c.dns_enabled = v);
            }
            let mut s = app.cfg.dns_safe_mode;
            if toggle_row(ui, "Mode aman (DNS cadangan)", "DNS asli dipasang sebagai cadangan kedua: kalau WinCore tertutup paksa/crash, internet tetap jalan. Iklan mungkin sesekali lolos lewat cadangan.", &mut s, el) {
                app.set_cfg(|c| c.dns_safe_mode = s);
                if app.cfg.dns_enabled {
                    app.toast("Berlaku setelah DNS Adblock dimatikan lalu dinyalakan lagi", true);
                }
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                badge(ui, st.dns.active, "SERVER BERJALAN", "SERVER MATI");
                pill(ui, &format!("Diblokir: {}", st.dns.blocked), AMBER, AMBER_BG);
                pill(ui, &format!("Diteruskan: {}", st.dns.forwarded), CYAN, Color32::from_rgb(16, 44, 60));
                if st.dns.failed > 0 {
                    pill(ui, &format!("Gagal: {}", st.dns.failed), RED, RED_BG);
                }
                if st.dns.active {
                    pill(ui, &format!("{} domain di blocklist", st.dns.blocklist_size), MUTED, BG_MAIN);
                }
            });
            if !st.dns.upstreams.is_empty() {
                muted(ui, &format!("Upstream: {} · Adapter: {}", st.dns.upstreams.join(", "), st.dns.adapters.join(", ")));
            }
            if let Some(e) = &st.dns.error {
                ui.label(RichText::new(format!("⚠ {}", e)).color(RED));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(el, egui::Button::new("🛟 Pulihkan DNS sekarang")).on_hover_text("Matikan DNS Adblock dan kembalikan DNS asli semua adapter").clicked() {
                    app.send(Request::RestoreDns);
                }
                muted(ui, "Darurat tanpa WinCore berjalan: jalankan  wincore.exe --restore-dns");
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "Blocklist");
            let path = crate::common::paths::blocklist_path();
            let mut f = app.cfg.dns_use_blocklist_file;
            if toggle_row(ui, "Pakai file blocklist.txt", &format!("Format hosts (0.0.0.0 domain) atau satu domain per baris, mis. dari OISD/StevenBlack. Letakkan di: {}. 100 ribu domain ≈ 6-10 MB RAM. {}", path.display(), if path.exists() { "File ditemukan." } else { "File belum ada." }), &mut f, true) {
                app.set_cfg(|c| c.dns_use_blocklist_file = f);
            }
            ui.horizontal(|ui| {
                if ui.button("📂 Buka folder").clicked() {
                    crate::sys::shell::open_folder(&crate::common::paths::data_dir());
                }
                ui.add(egui::TextEdit::singleline(&mut app.t.new_domain).hint_text("domain.com").desired_width(240.0));
                if ui.button("+ Blokir domain").clicked() {
                    let d = app.t.new_domain.trim().trim_start_matches("*.").to_lowercase();
                    if d.contains('.') {
                        app.set_cfg(|c| {
                            if !c.dns_custom_domains.contains(&d) {
                                c.dns_custom_domains.push(d.clone());
                            }
                        });
                        app.t.new_domain.clear();
                    } else {
                        app.toast("Domain tidak valid", false);
                    }
                }
            });
            let list = app.cfg.dns_custom_domains.clone();
            for d in list {
                ui.horizontal(|ui| {
                    ui.label(&d);
                    if ui.small_button("Hapus").clicked() {
                        app.set_cfg(|c| c.dns_custom_domains.retain(|x| x != &d));
                    }
                });
            }
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "Aplikasi yang diblokir dari internet");
            muted(ui, "Blokir dari tab Task Manager (pilih proses -> Blokir internet).");
            let list = app.cfg.firewall_blocked.clone();
            if list.is_empty() {
                muted(ui, "Belum ada.");
            }
            for b in list {
                ui.horizontal(|ui| {
                    pill(ui, "DIBLOKIR", RED, RED_BG);
                    ui.label(RichText::new(&b.name).strong());
                    muted(ui, &b.path);
                    if ui.add_enabled(el, egui::Button::new("Buka blokir").small()).clicked() {
                        unblock_app(app, b.rule.clone());
                    }
                });
            }
        });
    });
}

// ====================================================================== Utilitas

fn utilities(app: &mut App, ui: &mut egui::Ui) {
    let st = app.status().unwrap_or_default();
    egui::ScrollArea::vertical().show(ui, |ui| {
        heading(ui, "Utilitas");
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                section(ui, "Cari aplikasi / file & kalkulator");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("📷 Screenshot").on_hover_text("Jendela ini diperkecil dulu, lalu layar ditangkap, disimpan sebagai PNG dan disalin ke clipboard").clicked() {
                        app.send(Request::Screenshot { delay_ms: 700 });
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                    if ui.button("📂 Folder screenshot").clicked() {
                        crate::sys::shell::open_folder(&crate::common::paths::screenshot_dir());
                    }
                });
            });
            ui.add(egui::TextEdit::singleline(&mut app.t.query).hint_text("Ketik nama aplikasi, atau hitungan seperti 150*24+(10/4)").desired_width(f32::INFINITY));
            if let Some(v) = crate::sys::calc::eval(&app.t.query) {
                ui.horizontal(|ui| {
                    let s = crate::sys::calc::format(v);
                    ui.label(RichText::new(format!("= {}", s)).size(16.0).strong().color(GREEN));
                    if ui.small_button("Salin").clicked() {
                        crate::sys::clipboard::set_text(&s);
                    }
                });
            }
            let q = app.t.query.to_lowercase();
            let items = app.t.items.lock().map(|i| i.clone()).unwrap_or_default();
            egui::ScrollArea::vertical().id_salt("launch").max_height(190.0).show(ui, |ui| {
                let mut shown = 0;
                for it in items.iter().filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q)) {
                    let icon = if it.is_app { "▶" } else { "📄" };
                    if ui.button(format!("{}  {}", icon, it.name)).on_hover_text(&it.path).clicked() {
                        let (p, el) = (it.path.clone(), app.elevated);
                        let name = it.name.clone();
                        app.task(move || crate::sys::shell::open(&p, el).map(|_| format!("Membuka {}", name)));
                    }
                    shown += 1;
                    if shown >= 40 {
                        break;
                    }
                }
                if items.is_empty() {
                    muted(ui, "Mengindeks...");
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Folder tambahan:").color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut app.t.index_dir).hint_text(r"D:\Dokumen").desired_width(280.0));
                if ui.button("Indeks ulang").clicked() {
                    let d = app.t.index_dir.trim().to_string();
                    app.set_cfg(|c| c.extra_index_dir = d);
                    reindex(app);
                }
            });
            if app.elevated {
                muted(ui, "WinCore berjalan sebagai Admin, tetapi aplikasi dibuka lewat Explorer supaya tidak ikut mendapat hak Admin.");
            }
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            let mut v = app.cfg.clipboard_enabled;
            if toggle_row(ui, "Riwayat clipboard", "Disimpan di RAM inti saja (hilang saat keluar). Teks dari password manager yang menandai 'jangan direkam' dilewati. Item > 32 ribu karakter tidak disimpan.", &mut v, true) {
                app.set_cfg(|c| c.clipboard_enabled = v);
            }
            ui.horizontal(|ui| {
                ui.label("Maksimal item:");
                let mut n = app.cfg.clipboard_max_items;
                if ui.add(egui::DragValue::new(&mut n).range(5..=200)).changed() {
                    app.set_cfg(|c| c.clipboard_max_items = n);
                }
                if ui.button("Hapus semua").clicked() {
                    app.send(Request::ClipClear);
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt("clip").max_height(220.0).show(ui, |ui| {
                if st.clip.is_empty() {
                    muted(ui, "Belum ada riwayat.");
                }
                for (i, c) in st.clip.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("✕").clicked() {
                            app.send(Request::ClipDelete { index: i });
                        }
                        let preview: String = c.replace(['\n', '\r'], " ").chars().take(110).collect();
                        if ui.button(preview).on_hover_text("Klik untuk menyalin lagi").clicked() {
                            app.send(Request::ClipCopy { index: i });
                        }
                    });
                }
            });
        });
    });
}

// ====================================================================== Diagnostik

fn diagnostics(app: &mut App, ui: &mut egui::Ui) {
    let st = app.status().unwrap_or_default();
    let snap = app.mon.lock().map(|m| m.clone()).unwrap_or_default();
    let logs: Vec<String> = app
        .core
        .lock()
        .map(|c| c.logs.iter().cloned().collect())
        .unwrap_or_default();
    egui::ScrollArea::vertical().show(ui, |ui| {
        heading(ui, "Diagnostik & Log");
        ui.add_space(6.0);
        card(ui, |ui| {
            let mut v = app.cfg.diagnostics;
            if toggle_row(ui, "Rekam pemakaian RAM", "Inti mencatat RAM-nya sendiri dan RAM sistem tiap 1 menit (maks. 4 jam, hanya di RAM). Untuk membuktikan angka hemat RAM secara nyata.", &mut v, true) {
                app.set_cfg(|c| c.diagnostics = v);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                pill(ui, &format!("Inti: {:.1} MB private / {:.1} MB WS", st.core_private_kb as f64 / 1024.0, st.core_ws_kb as f64 / 1024.0), CYAN, Color32::from_rgb(16, 44, 60));
                pill(ui, &format!("UI: {:.1} MB private / {:.1} MB WS", snap.ui_private_kb as f64 / 1024.0, snap.ui_ws_kb as f64 / 1024.0), PURPLE, Color32::from_rgb(44, 26, 66));
                pill(ui, &format!("Sistem: {} / {} MB", snap.mem.used_mb, snap.mem.total_mb), MUTED, BG_MAIN);
                pill(ui, &format!("Inti aktif {} menit", st.uptime_sec / 60), MUTED, BG_MAIN);
            });
            if !st.diag.is_empty() {
                let pv: Vec<u64> = st.diag.iter().map(|d| d.core_private_kb).collect();
                let (mn, mx) = (pv.iter().min().copied().unwrap_or(0), pv.iter().max().copied().unwrap_or(0));
                let avg = pv.iter().sum::<u64>() / pv.len() as u64;
                muted(ui, &format!("{} sampel · RAM inti min {:.1} / rata-rata {:.1} / maks {:.1} MB", pv.len(), mn as f64 / 1024.0, avg as f64 / 1024.0, mx as f64 / 1024.0));
            }
            if primary_button(ui, "📋 Salin laporan performa").clicked() {
                let report = build_report(app, &st, &snap);
                if crate::sys::clipboard::set_text(&report) {
                    app.toast("Laporan disalin - tinggal tempel (Ctrl+V)", true);
                }
            }
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                section(ui, "Log aktivitas");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Salin log").clicked() {
                        let mut l = logs.clone();
                        l.reverse();
                        crate::sys::clipboard::set_text(&l.join("\r\n"));
                    }
                });
            });
            egui::ScrollArea::vertical().id_salt("logs").max_height(360.0).show(ui, |ui| {
                for l in &logs {
                    ui.label(RichText::new(l).size(12.0).color(Color32::from_rgb(203, 213, 225)));
                }
            });
        });
    });
}

fn build_report(
    app: &App,
    st: &crate::common::ipc::CoreStatus,
    snap: &super::monitor::Snapshot,
) -> String {
    let c = &app.cfg;
    let mut r = String::new();
    r.push_str(&format!(
        "WinCore {} - laporan performa\r\n",
        crate::common::VERSION
    ));
    r.push_str(&format!(
        "Mode: {}\r\n",
        if app.elevated { "Admin" } else { "Pengguna" }
    ));
    r.push_str(&format!("Windows build: {}\r\n", windows_build()));
    r.push_str(&format!(
        "RAM sistem: {} / {} MB terpakai, tersedia {} MB, commit {} / {} MB\r\n",
        snap.mem.used_mb,
        snap.mem.total_mb,
        snap.mem.avail_mb,
        snap.mem.commit_used_mb,
        snap.mem.commit_limit_mb
    ));
    r.push_str(&format!(
        "RAM inti WinCore: {:.1} MB private, {:.1} MB working set (aktif {} menit)\r\n",
        st.core_private_kb as f64 / 1024.0,
        st.core_ws_kb as f64 / 1024.0,
        st.uptime_sec / 60
    ));
    r.push_str(&format!(
        "RAM UI WinCore: {:.1} MB private, {:.1} MB working set\r\n",
        snap.ui_private_kb as f64 / 1024.0,
        snap.ui_ws_kb as f64 / 1024.0
    ));
    r.push_str(&format!(
        "Fitur: governor={} boost={} autotrim={} (ambang {} MB) standby={} timer={} dns={} clipboard={}\r\n",
        c.governor_enabled, c.foreground_boost, c.trimmer_enabled, c.trim_threshold_mb, c.purge_standby, st.timer_active, st.dns.active, c.clipboard_enabled
    ));
    r.push_str(&format!(
        "DNS: diblokir {}, diteruskan {}, gagal {}\r\n",
        st.dns.blocked, st.dns.forwarded, st.dns.failed
    ));
    let mut top: Vec<_> = snap.procs.clone();
    top.sort_by_key(|p| std::cmp::Reverse(p.mem));
    r.push_str("10 proses RAM terbesar:\r\n");
    for p in top.iter().take(10) {
        r.push_str(&format!(
            "  {:<32} {:>9}  CPU {:.1}%\r\n",
            p.name,
            fmt_mb(p.mem),
            p.cpu
        ));
    }
    if !st.diag.is_empty() {
        r.push_str("Sampel per menit (waktu, inti private KB, sistem terpakai MB):\r\n");
        for d in st.diag.iter().rev().take(30) {
            r.push_str(&format!(
                "  {} {} {}\r\n",
                d.t, d.core_private_kb, d.sys_used_mb
            ));
        }
    }
    r
}

fn windows_build() -> String {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let sub = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let name = tweaks::reg_get_string(HKEY_LOCAL_MACHINE, sub, "ProductName").unwrap_or_default();
    let disp =
        tweaks::reg_get_string(HKEY_LOCAL_MACHINE, sub, "DisplayVersion").unwrap_or_default();
    let build = tweaks::reg_get_string(HKEY_LOCAL_MACHINE, sub, "CurrentBuild").unwrap_or_default();
    let ubr = tweaks::reg_get_dword(HKEY_LOCAL_MACHINE, sub, "UBR")
        .map(|u| format!(".{}", u))
        .unwrap_or_default();
    format!("{} {} (build {}{})", name, disp, build, ubr)
}

// ====================================================================== Tentang & Update

fn about(app: &mut App, ui: &mut egui::Ui) {
    let st = app.status().unwrap_or_default();
    let (busy, avail, msg) = match app.t.upd.lock() {
        Ok(u) => (u.busy, u.available.clone(), u.msg.clone()),
        Err(_) => (false, None, String::new()),
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        heading(ui, "Tentang & Update");
        ui.add_space(6.0);
        card(ui, |ui| {
            section(ui, &format!("WinCore {}", crate::common::VERSION));
            muted(ui, &format!("Windows: {}", windows_build()));
            muted(ui, &format!("Mode: {} · Akun: {}", if app.elevated { "Administrator" } else { "Pengguna biasa" }, crate::sys::privilege::user_label()));
            muted(ui, &format!("Program: {}", crate::common::paths::exe_path().display()));
            muted(ui, &format!("Data & config: {}", crate::common::paths::data_dir().display()));
            ui.horizontal(|ui| {
                if ui.button("📂 Buka folder data").clicked() {
                    crate::sys::shell::open_folder(&crate::common::paths::data_dir());
                }
                if ui.button("GitHub").clicked() {
                    let _ = crate::sys::shell::open(&format!("https://github.com/{}", crate::common::REPO), app.elevated);
                }
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "Update");
            let mut v = app.cfg.auto_update;
            if toggle_row(ui, "Pasang update otomatis", "Inti mengecek GitHub Releases sekali sehari. Saat jendela tertutup, update diunduh, dicek SHA-256, lalu dipasang dan WinCore dimulai ulang sendiri.", &mut v, true) {
                app.set_cfg(|c| c.auto_update = v);
            }
            if !st.update_note.is_empty() {
                ui.label(RichText::new(&st.update_note).color(AMBER));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("🔍 Cek update")).clicked() {
                    let uv = app.t.upd.clone();
                    if let Ok(mut u) = uv.lock() {
                        u.busy = true;
                        u.msg = "Mengecek...".into();
                    }
                    std::thread::spawn(move || {
                        let r = update::check();
                        if let Ok(mut u) = uv.lock() {
                            u.busy = false;
                            match r {
                                Ok(Some(av)) => {
                                    u.msg = format!("Versi {} tersedia", av.version);
                                    u.available = Some(av);
                                }
                                Ok(None) => {
                                    u.msg = "Sudah versi terbaru".into();
                                    u.available = None;
                                }
                                Err(e) => u.msg = format!("Gagal cek update: {}", e),
                            }
                        }
                    });
                }
                if busy {
                    ui.spinner();
                }
                ui.label(&msg);
            });
            if let Some(av) = avail {
                if !av.notes.trim().is_empty() {
                    ui.collapsing("Catatan rilis", |ui| {
                        muted(ui, &av.notes);
                    });
                }
                if ui.add_enabled(!busy, egui::Button::new(RichText::new(format!("⬇ Pasang v{} sekarang", av.version)).strong()).fill(Color32::from_rgb(20, 83, 128))).clicked() {
                    let uv = app.t.upd.clone();
                    let tx = app.ipc_tx.clone();
                    if let Ok(mut u) = uv.lock() {
                        u.busy = true;
                        u.msg = "Mengunduh...".into();
                    }
                    std::thread::spawn(move || {
                        let r = update::download(&av);
                        if let Ok(mut u) = uv.lock() {
                            match r {
                                Ok(p) => {
                                    u.msg = "Memasang & memulai ulang...".into();
                                    let _ = tx.send(Request::ApplyUpdate { new_exe: p.to_string_lossy().to_string(), version: av.version.clone() });
                                }
                                Err(e) => {
                                    u.busy = false;
                                    u.msg = format!("Gagal: {}", e);
                                }
                            }
                        }
                    });
                }
            }
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            section(ui, "Keluar");
            muted(ui, "Menutup jendela ini TIDAK menghentikan WinCore (inti tetap di tray dengan RAM kecil). Keluar total akan mengembalikan semua perubahan sementara: proses beku dilanjutkan, batasan Governor dilepas, DNS dikembalikan.");
            if danger_button(ui, "Keluar dari WinCore").clicked() {
                app.ask("Keluar dari WinCore?", "Ikon tray hilang dan semua fitur latar berhenti.", "Keluar", |app| app.send(Request::Quit));
            }
        });
    });
}
