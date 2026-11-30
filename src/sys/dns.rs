//! Pengaturan DNS adapter jaringan untuk fitur DNS Adblock (butuh Admin).
//! DNS asli tiap adapter disimpan di config sebelum diubah, dan dikembalikan persis saat dimatikan.
use crate::common::config::SavedAdapterDns;
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

pub const LOCAL_V4: &str = "127.0.0.1";
pub const LOCAL_V6: &str = "::1";

#[derive(Clone, Debug)]
pub struct Adapter {
    pub alias: String,
    pub guid: String,
    pub v4_current: Vec<String>,
    pub v6_current: Vec<String>,
}

fn sockaddr_to_string(p: *const u8, len: i32) -> Option<String> {
    if p.is_null() || len < 8 {
        return None;
    }
    unsafe {
        let family = u16::from_le_bytes([*p, *p.add(1)]);
        match family {
            2 => {
                let b = std::slice::from_raw_parts(p.add(4), 4);
                Some(std::net::Ipv4Addr::new(b[0], b[1], b[2], b[3]).to_string())
            }
            23 if len >= 24 => {
                let mut b = [0u8; 16];
                b.copy_from_slice(std::slice::from_raw_parts(p.add(8), 16));
                let ip = std::net::Ipv6Addr::from(b);
                // Lewati alamat site-local lama (fec0::) yang dipakai Windows sebagai placeholder.
                if ip.segments()[0] == 0xfec0 {
                    None
                } else {
                    Some(ip.to_string())
                }
            }
            _ => None,
        }
    }
}

/// Adapter aktif (bukan loopback/tunnel) beserta DNS yang sedang dipakai.
pub fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    unsafe {
        let mut size: u32 = 32 * 1024;
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buf = vec![0u64; size as usize / 8 + 1];
            let r = GetAdaptersAddresses(
                0, // AF_UNSPEC
                GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            );
            if r == 0 {
                break;
            }
            if r != 111 {
                // 111 = ERROR_BUFFER_OVERFLOW
                return out;
            }
        }
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let a = &*cur;
            let if_type = a.IfType;
            let up = a.OperStatus.0 == 1;
            // 24 = loopback, 131 = tunnel
            if up && if_type != 24 && if_type != 131 {
                let alias = a.FriendlyName.to_string().unwrap_or_default();
                let guid = a.AdapterName.to_string().unwrap_or_default();
                let mut v4 = Vec::new();
                let mut v6 = Vec::new();
                let mut d = a.FirstDnsServerAddress;
                while !d.is_null() {
                    let s = &*d;
                    if let Some(ip) = sockaddr_to_string(
                        s.Address.lpSockaddr as *const u8,
                        s.Address.iSockaddrLength,
                    ) {
                        if ip.contains(':') {
                            v6.push(ip);
                        } else {
                            v4.push(ip);
                        }
                    }
                    d = s.Next;
                }
                out.push(Adapter {
                    alias,
                    guid,
                    v4_current: v4,
                    v6_current: v6,
                });
            }
            cur = a.Next;
        }
    }
    out
}

fn static_servers(guid: &str, v6: bool) -> Vec<String> {
    let base = if v6 { "Tcpip6" } else { "Tcpip" };
    let sub = format!(
        r"SYSTEM\CurrentControlSet\Services\{}\Parameters\Interfaces\{}",
        base, guid
    );
    super::tweaks::reg_get_string(HKEY_LOCAL_MACHINE, &sub, "NameServer")
        .map(|s| {
            s.split([',', ' '])
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn is_local(ip: &str) -> bool {
    ip == LOCAL_V4 || ip == LOCAL_V6
}

/// Snapshot DNS asli sebuah adapter (sebelum diarahkan ke WinCore).
pub fn snapshot(a: &Adapter) -> SavedAdapterDns {
    SavedAdapterDns {
        alias: a.alias.clone(),
        guid: a.guid.clone(),
        v4_static: static_servers(&a.guid, false)
            .into_iter()
            .filter(|s| !is_local(s))
            .collect(),
        v6_static: static_servers(&a.guid, true)
            .into_iter()
            .filter(|s| !is_local(s))
            .collect(),
        v4_current: a
            .v4_current
            .iter()
            .filter(|s| !is_local(s))
            .cloned()
            .collect(),
        v6_current: a
            .v6_current
            .iter()
            .filter(|s| !is_local(s))
            .cloned()
            .collect(),
    }
}

pub fn points_to_local(a: &Adapter) -> bool {
    a.v4_current.first().map(|s| s == LOCAL_V4).unwrap_or(false)
}

fn netsh(args: &[&str]) -> Result<(), String> {
    let (ok, out) = super::run_hidden("netsh.exe", args);
    if ok {
        Ok(())
    } else {
        Err(out)
    }
}

/// Arahkan DNS adapter ke WinCore. Mode aman: DNS asli dipasang sebagai cadangan kedua,
/// jadi internet tetap jalan walau WinCore tertutup paksa (iklan mungkin sesekali lolos).
pub fn point_to_local(saved: &SavedAdapterDns, safe_mode: bool) -> Result<(), String> {
    let a = saved.alias.as_str();
    netsh(&[
        "interface",
        "ipv4",
        "set",
        "dnsservers",
        a,
        "static",
        LOCAL_V4,
        "none",
        "validate=no",
    ])?;
    if safe_mode {
        if let Some(up) = saved.v4_current.first() {
            let _ = netsh(&[
                "interface",
                "ipv4",
                "add",
                "dnsservers",
                a,
                up,
                "index=2",
                "validate=no",
            ]);
        }
    }
    // IPv6: arahkan juga supaya iklan tidak lolos lewat DNS IPv6.
    if netsh(&[
        "interface",
        "ipv6",
        "set",
        "dnsservers",
        a,
        "static",
        LOCAL_V6,
        "none",
        "validate=no",
    ])
    .is_ok()
        && safe_mode
    {
        if let Some(up) = saved.v6_current.first() {
            let _ = netsh(&[
                "interface",
                "ipv6",
                "add",
                "dnsservers",
                a,
                up,
                "index=2",
                "validate=no",
            ]);
        }
    }
    Ok(())
}

/// Kembalikan DNS adapter persis seperti sebelum diubah (statis atau DHCP).
pub fn restore(saved: &SavedAdapterDns) -> Result<(), String> {
    let a = saved.alias.as_str();
    let mut errs = Vec::new();
    for (fam, list) in [("ipv4", &saved.v4_static), ("ipv6", &saved.v6_static)] {
        let r = if list.is_empty() {
            netsh(&["interface", fam, "set", "dnsservers", a, "dhcp"])
        } else {
            let mut r = netsh(&[
                "interface",
                fam,
                "set",
                "dnsservers",
                a,
                "static",
                &list[0],
                "none",
                "validate=no",
            ]);
            for (i, ip) in list.iter().enumerate().skip(1) {
                let idx = format!("index={}", i + 1);
                if r.is_ok() {
                    r = netsh(&[
                        "interface",
                        fam,
                        "add",
                        "dnsservers",
                        a,
                        ip,
                        &idx,
                        "validate=no",
                    ]);
                }
            }
            r
        };
        if let Err(e) = r {
            if fam == "ipv4" {
                errs.push(format!("{} {}: {}", a, fam, e));
            }
        }
    }
    let _ = super::run_hidden("ipconfig.exe", &["/flushdns"]);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("; "))
    }
}

/// Upstream untuk server DNS lokal: DNS asli adapter; cadangan publik bila kosong.
pub fn upstreams(saved: &[SavedAdapterDns]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for s in saved {
        for ip in s.v4_current.iter().chain(s.v6_current.iter()) {
            if !is_local(ip) && !v.contains(ip) {
                v.push(ip.clone());
            }
        }
    }
    if v.is_empty() {
        v.push("1.1.1.1".into());
        v.push("8.8.8.8".into());
    }
    v
}
