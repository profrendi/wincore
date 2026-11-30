//! Pemantau proses untuk Task Manager & grafik. Hanya hidup selama jendela UI terbuka
//! (proses UI keluar = pemantau ikut berhenti, jadi 0% CPU saat WinCore di tray).
use crate::sys::procs;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem: u64,
    pub threads: u32,
    pub priority: &'static str,
    pub accessible: bool,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub cpu: f32,
    pub mem: procs::MemInfo,
    pub cpu_hist: VecDeque<f32>,
    pub ram_hist: VecDeque<f32>,
    pub procs: Vec<Proc>,
    pub ui_ws_kb: u64,
    pub ui_private_kb: u64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            cpu: 0.0,
            mem: procs::MemInfo::default(),
            cpu_hist: std::iter::repeat_n(0.0, 60).collect(),
            ram_hist: std::iter::repeat_n(0.0, 60).collect(),
            procs: Vec::new(),
            ui_ws_kb: 0,
            ui_private_kb: 0,
        }
    }
}

pub fn spawn(shared: Arc<Mutex<Snapshot>>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let (mut prev_idle, mut prev_total) = procs::system_times();
        let mut prev: HashMap<u32, u64> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let (idle, total) = procs::system_times();
            let d_total = total.saturating_sub(prev_total);
            let d_idle = idle.saturating_sub(prev_idle);
            prev_idle = idle;
            prev_total = total;
            let cpu = if d_total > 0 {
                (d_total.saturating_sub(d_idle) as f64 / d_total as f64 * 100.0).clamp(0.0, 100.0)
                    as f32
            } else {
                0.0
            };
            let mem = procs::memory();
            let mut next = HashMap::new();
            let mut list = Vec::new();
            for e in procs::list() {
                let d = procs::detail(e.pid);
                let pcpu = match prev.get(&e.pid) {
                    Some(&p) if d_total > 0 && d.cpu_time >= p => {
                        ((d.cpu_time - p) as f64 / d_total as f64 * 100.0).clamp(0.0, 100.0) as f32
                    }
                    _ => 0.0,
                };
                if d.cpu_time > 0 {
                    next.insert(e.pid, d.cpu_time);
                }
                list.push(Proc {
                    pid: e.pid,
                    name: if e.pid == 0 {
                        "Idle Sistem".into()
                    } else {
                        e.name
                    },
                    cpu: pcpu,
                    mem: d.private_ws,
                    threads: e.threads,
                    priority: if d.accessible {
                        procs::priority_label(d.priority)
                    } else {
                        "-"
                    },
                    accessible: d.accessible,
                });
            }
            prev = next;
            let (ws, private) = procs::mem_of(std::process::id());
            if let Ok(mut s) = shared.lock() {
                s.cpu = cpu;
                s.mem = mem;
                s.cpu_hist.pop_front();
                s.cpu_hist.push_back(cpu);
                s.ram_hist.pop_front();
                s.ram_hist.push_back(mem.load_pct as f32);
                s.procs = list;
                s.ui_ws_kb = ws;
                s.ui_private_kb = private;
            }
            ctx.request_repaint();
        }
    });
}
