//! Server DNS lokal kecil (127.0.0.1 / ::1 port 53, UDP + TCP) yang memblokir domain iklan/telemetri
//! dan meneruskan sisanya ke DNS asli. Buffer 4096 byte (EDNS) dan dukungan TCP supaya jawaban besar
//! tidak hilang. Thread pool tetap (bukan satu thread per query).
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub const BUILTIN_BLOCKLIST: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "googletagservices.com",
    "ads.youtube.com",
    "taboola.com",
    "outbrain.com",
    "adnxs.com",
    "criteo.com",
    "criteo.net",
    "scorecardresearch.com",
    "moatads.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "ads.tiktok.com",
    "analytics.tiktok.com",
    "pixel.facebook.com",
    "an.facebook.com",
    "vortex.data.microsoft.com",
    "vortex-win.data.microsoft.com",
    "watson.telemetry.microsoft.com",
    "oca.telemetry.microsoft.com",
    "sqm.telemetry.microsoft.com",
    "telemetry.microsoft.com",
];

#[derive(Default)]
pub struct Stats {
    pub blocked: AtomicU64,
    pub forwarded: AtomicU64,
    pub failed: AtomicU64,
}

pub struct Blocklist {
    set: HashSet<String>,
}

impl Blocklist {
    pub fn build(custom: &[String], file: Option<&std::path::Path>) -> Self {
        let mut set: HashSet<String> = BUILTIN_BLOCKLIST.iter().map(|s| s.to_string()).collect();
        for d in custom {
            let d = d.trim().trim_start_matches("*.").to_lowercase();
            if !d.is_empty() {
                set.insert(d);
            }
        }
        if let Some(path) = file {
            if let Ok(text) = std::fs::read_to_string(path) {
                for line in text.lines() {
                    let line = line.split('#').next().unwrap_or("").trim();
                    if line.is_empty() {
                        continue;
                    }
                    // Format hosts ("0.0.0.0 domain") atau satu domain per baris / "||domain^".
                    let token = line.split_whitespace().last().unwrap_or("");
                    let d = token
                        .trim_start_matches("||")
                        .trim_end_matches('^')
                        .trim_end_matches('.')
                        .to_lowercase();
                    if d.contains('.')
                        && d != "localhost"
                        && !d.starts_with("0.0.0.0")
                        && !d.starts_with("127.")
                    {
                        set.insert(d);
                    }
                }
            }
        }
        set.shrink_to_fit();
        Self { set }
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    /// Cocokkan domain dan semua induknya (ads.x.com, x.com).
    pub fn is_blocked(&self, domain: &str) -> bool {
        let mut d = domain;
        loop {
            if self.set.contains(d) {
                return true;
            }
            match d.find('.') {
                Some(i) if d[i + 1..].contains('.') => d = &d[i + 1..],
                _ => return false,
            }
        }
    }
}

/// Ambil nama yang ditanyakan (lowercase) dari paket DNS.
fn qname(pkt: &[u8]) -> Option<(String, usize)> {
    if pkt.len() < 17 {
        return None;
    }
    let mut i = 12;
    let mut labels: Vec<String> = Vec::new();
    loop {
        let len = *pkt.get(i)? as usize;
        if len == 0 {
            i += 1;
            break;
        }
        if len > 63 {
            return None;
        }
        let lab = pkt.get(i + 1..i + 1 + len)?;
        labels.push(String::from_utf8_lossy(lab).to_lowercase());
        i += 1 + len;
    }
    // i sekarang di QTYPE; akhir pertanyaan = i + 4
    let end = i + 4;
    if end > pkt.len() {
        return None;
    }
    Some((labels.join("."), end))
}

/// Jawaban NXDOMAIN: header + pertanyaan saja.
fn nxdomain(req: &[u8], q_end: usize) -> Vec<u8> {
    let mut r = req[..q_end].to_vec();
    r[2] = 0x80 | (req[2] & 0x01); // QR=1, RD disalin
    r[3] = 0x80 | 0x03; // RA=1, RCODE=3
    r[6..12].copy_from_slice(&[0, 0, 0, 0, 0, 0]); // AN/NS/AR = 0
    r
}

struct Shared {
    stop: AtomicBool,
    blocklist: Mutex<Arc<Blocklist>>,
    upstreams: Vec<SocketAddr>,
    stats: Arc<Stats>,
}

fn forward_udp(req: &[u8], ups: &[SocketAddr]) -> Option<Vec<u8>> {
    for up in ups {
        let bind = if up.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
        let Ok(s) = UdpSocket::bind(bind) else {
            continue;
        };
        let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
        if s.send_to(req, up).is_err() {
            continue;
        }
        let mut buf = [0u8; 4096];
        if let Ok((n, _)) = s.recv_from(&mut buf) {
            if n >= 2 && buf[0] == req[0] && buf[1] == req[1] {
                return Some(buf[..n].to_vec());
            }
        }
    }
    None
}

fn forward_tcp(req: &[u8], ups: &[SocketAddr]) -> Option<Vec<u8>> {
    for up in ups {
        let Ok(mut s) = TcpStream::connect_timeout(up, Duration::from_millis(1500)) else {
            continue;
        };
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let mut msg = (req.len() as u16).to_be_bytes().to_vec();
        msg.extend_from_slice(req);
        if s.write_all(&msg).is_err() {
            continue;
        }
        let mut lenb = [0u8; 2];
        if s.read_exact(&mut lenb).is_err() {
            continue;
        }
        let mut resp = vec![0u8; u16::from_be_bytes(lenb) as usize];
        if s.read_exact(&mut resp).is_ok() {
            return Some(resp);
        }
    }
    None
}

fn answer(sh: &Shared, req: &[u8], tcp: bool) -> Option<Vec<u8>> {
    if let Some((name, end)) = qname(req) {
        let bl = sh.blocklist.lock().ok()?.clone();
        if bl.is_blocked(&name) {
            sh.stats.blocked.fetch_add(1, Ordering::Relaxed);
            return Some(nxdomain(req, end));
        }
    }
    let r = if tcp {
        forward_tcp(req, &sh.upstreams)
    } else {
        forward_udp(req, &sh.upstreams)
    };
    match &r {
        Some(_) => sh.stats.forwarded.fetch_add(1, Ordering::Relaxed),
        None => sh.stats.failed.fetch_add(1, Ordering::Relaxed),
    };
    r
}

type Job = (Vec<u8>, SocketAddr, Arc<UdpSocket>);

pub struct DnsServer {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl DnsServer {
    pub fn start(
        upstreams: &[String],
        blocklist: Blocklist,
        stats: Arc<Stats>,
    ) -> Result<Self, String> {
        let ups: Vec<SocketAddr> = upstreams
            .iter()
            .filter_map(|ip| ip.parse::<std::net::IpAddr>().ok())
            .map(|ip| SocketAddr::new(ip, 53))
            .collect();
        if ups.is_empty() {
            return Err("Tidak ada DNS upstream".into());
        }
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            blocklist: Mutex::new(Arc::new(blocklist)),
            upstreams: ups,
            stats,
        });
        // Wajib: UDP 127.0.0.1:53. Opsional: ::1 dan TCP.
        let udp4 = UdpSocket::bind("127.0.0.1:53").map_err(|e| {
            format!(
                "Port 53 sudah dipakai program lain atau butuh Admin ({})",
                e
            )
        })?;
        let mut udps = vec![Arc::new(udp4)];
        if let Ok(u6) = UdpSocket::bind("[::1]:53") {
            udps.push(Arc::new(u6));
        }
        let mut tcps = Vec::new();
        for addr in ["127.0.0.1:53", "[::1]:53"] {
            if let Ok(t) = TcpListener::bind(addr) {
                let _ = t.set_nonblocking(true);
                tcps.push(t);
            }
        }

        let (tx, rx): (SyncSender<Job>, Receiver<Job>) = sync_channel(256);
        let rx = Arc::new(Mutex::new(rx));
        let mut threads = Vec::new();
        for _ in 0..4 {
            let rx = rx.clone();
            let sh = shared.clone();
            threads.push(std::thread::spawn(move || loop {
                let job = {
                    let Ok(guard) = rx.lock() else { return };
                    guard.recv_timeout(Duration::from_millis(500))
                };
                match job {
                    Ok((req, src, sock)) => {
                        if let Some(resp) = answer(&sh, &req, false) {
                            let _ = sock.send_to(&resp, src);
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if sh.stop.load(Ordering::Relaxed) {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }));
        }
        for sock in udps {
            let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
            let tx = tx.clone();
            let sh = shared.clone();
            threads.push(std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while !sh.stop.load(Ordering::Relaxed) {
                    match sock.recv_from(&mut buf) {
                        Ok((n, src)) if n >= 12 => {
                            // Antrian penuh = beban berlebih: lewati paket (klien akan mengulang).
                            let _ = tx.try_send((buf[..n].to_vec(), src, sock.clone()));
                        }
                        _ => {}
                    }
                }
            }));
        }
        drop(tx);
        for l in tcps {
            let sh = shared.clone();
            threads.push(std::thread::spawn(move || {
                while !sh.stop.load(Ordering::Relaxed) {
                    match l.accept() {
                        Ok((mut s, _)) => {
                            let sh2 = sh.clone();
                            std::thread::spawn(move || {
                                let _ = s.set_nonblocking(false);
                                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                                loop {
                                    let mut lenb = [0u8; 2];
                                    if s.read_exact(&mut lenb).is_err() {
                                        break;
                                    }
                                    let mut req = vec![0u8; u16::from_be_bytes(lenb) as usize];
                                    if req.len() < 12 || s.read_exact(&mut req).is_err() {
                                        break;
                                    }
                                    let Some(resp) = answer(&sh2, &req, true) else {
                                        break;
                                    };
                                    let mut out = (resp.len() as u16).to_be_bytes().to_vec();
                                    out.extend_from_slice(&resp);
                                    if s.write_all(&out).is_err() {
                                        break;
                                    }
                                }
                            });
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(200)),
                    }
                }
            }));
        }
        Ok(Self { shared, threads })
    }

    pub fn blocklist_len(&self) -> usize {
        self.shared.blocklist.lock().map(|b| b.len()).unwrap_or(0)
    }

    pub fn set_blocklist(&self, b: Blocklist) {
        if let Ok(mut g) = self.shared.blocklist.lock() {
            *g = Arc::new(b);
        }
    }

    pub fn upstreams(&self) -> Vec<String> {
        self.shared
            .upstreams
            .iter()
            .map(|a| a.ip().to_string())
            .collect()
    }

    pub fn is_alive(&self) -> bool {
        !self.threads.iter().any(|t| t.is_finished())
    }

    pub fn stop(self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let _ = t.join();
        }
    }
}
