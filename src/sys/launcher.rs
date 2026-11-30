//! Indeks aplikasi (Start Menu + Desktop) dan satu folder tambahan pilihan pengguna.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub path: String,
    pub is_app: bool,
}

const APP_EXT: &[&str] = &["lnk", "url", "exe", "appref-ms", "bat", "cmd", "msc"];

fn roots() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(pd) = std::env::var_os("ProgramData") {
        v.push(Path::new(&pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(ad) = std::env::var_os("APPDATA") {
        v.push(Path::new(&ad).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(up) = std::env::var_os("USERPROFILE") {
        v.push(Path::new(&up).join("Desktop"));
    }
    if let Some(pub_) = std::env::var_os("PUBLIC") {
        v.push(Path::new(&pub_).join("Desktop"));
    }
    v
}

pub fn build(extra_dir: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for r in roots() {
        walk(&r, &mut items, 0, true);
    }
    let extra = extra_dir.trim();
    if !extra.is_empty() {
        walk(Path::new(extra), &mut items, 0, false);
    }
    let mut seen = std::collections::HashSet::new();
    items.retain(|i: &Item| seen.insert((i.name.to_lowercase(), i.is_app)));
    items.sort_by_key(|a| a.name.to_lowercase());
    items
}

fn walk(dir: &Path, items: &mut Vec<Item>, depth: u32, apps_only: bool) {
    use std::os::windows::fs::MetadataExt;
    if depth > 4 || items.len() > 6000 {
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
        if md.file_attributes() & 0x400 != 0 {
            continue;
        }
        if md.is_dir() {
            walk(&p, items, depth + 1, apps_only);
            continue;
        }
        let ext = p
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_lowercase();
        let is_app = APP_EXT.contains(&ext.as_str());
        if apps_only && !is_app {
            continue;
        }
        let name = if is_app {
            p.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        } else {
            p.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        };
        if name.is_empty() || name.eq_ignore_ascii_case("desktop") {
            continue;
        }
        items.push(Item {
            name,
            path: p.to_string_lossy().to_string(),
            is_app,
        });
    }
}
