//! Clipboard teks. Menghormati penanda privasi dari password manager
//! (ExcludeClipboardContentFromMonitorProcessing / CanIncludeInClipboardHistory = 0).
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

const CF_UNICODETEXT: u32 = 13;
/// Item lebih besar dari ini tidak disimpan di riwayat (hemat RAM).
pub const MAX_ITEM_CHARS: usize = 32 * 1024;

fn fmt(name: &str) -> u32 {
    let w = crate::common::wide(name);
    unsafe { RegisterClipboardFormatW(PCWSTR(w.as_ptr())) }
}

fn open(owner: Option<HWND>) -> bool {
    for _ in 0..10 {
        if unsafe { OpenClipboard(owner.unwrap_or_default()) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    false
}

pub enum ReadResult {
    Text(String),
    Private,
    TooBig,
    None,
}

pub fn read_text(owner: Option<HWND>) -> ReadResult {
    unsafe {
        let excl = fmt("ExcludeClipboardContentFromMonitorProcessing");
        let ignore = fmt("Clipboard Viewer Ignore");
        if IsClipboardFormatAvailable(excl).is_ok() || IsClipboardFormatAvailable(ignore).is_ok() {
            return ReadResult::Private;
        }
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return ReadResult::None;
        }
        if !open(owner) {
            return ReadResult::None;
        }
        let mut result = ReadResult::None;
        let hist = fmt("CanIncludeInClipboardHistory");
        let mut allowed = true;
        if IsClipboardFormatAvailable(hist).is_ok() {
            if let Ok(h) = GetClipboardData(hist) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u32;
                if !p.is_null() {
                    allowed = *p != 0;
                    let _ = GlobalUnlock(g);
                }
            }
        }
        if !allowed {
            result = ReadResult::Private;
        } else if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let g = HGLOBAL(h.0);
            let size = GlobalSize(g) / 2;
            if size > MAX_ITEM_CHARS + 1 {
                result = ReadResult::TooBig;
            } else {
                let p = GlobalLock(g) as *const u16;
                if !p.is_null() {
                    let s = std::slice::from_raw_parts(p, size);
                    result = ReadResult::Text(crate::common::from_wide(s));
                    let _ = GlobalUnlock(g);
                }
            }
        }
        let _ = CloseClipboard();
        result
    }
}

pub fn set_text(text: &str) -> bool {
    let w = crate::common::wide(text);
    unsafe {
        if !open(None) {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(g);
                ok = SetClipboardData(CF_UNICODETEXT, HANDLE(g.0)).is_ok();
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Salin gambar (DIB 32-bit, baris bawah ke atas) ke clipboard.
pub fn set_dib(width: u32, height: u32, bgra_top_down: &[u8]) -> bool {
    const CF_DIB: u32 = 8;
    let header = 40usize;
    let row = width as usize * 4;
    let total = header + row * height as usize;
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, total) else {
            return false;
        };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            return false;
        }
        let buf = std::slice::from_raw_parts_mut(p, total);
        buf[..header].fill(0);
        buf[0..4].copy_from_slice(&40u32.to_le_bytes());
        buf[4..8].copy_from_slice(&(width as i32).to_le_bytes());
        buf[8..12].copy_from_slice(&(height as i32).to_le_bytes());
        buf[12..14].copy_from_slice(&1u16.to_le_bytes());
        buf[14..16].copy_from_slice(&32u16.to_le_bytes());
        buf[20..24].copy_from_slice(&((row * height as usize) as u32).to_le_bytes());
        for y in 0..height as usize {
            let src = &bgra_top_down[y * row..(y + 1) * row];
            let dst_y = height as usize - 1 - y;
            buf[header + dst_y * row..header + (dst_y + 1) * row].copy_from_slice(src);
        }
        let _ = GlobalUnlock(g);
        if !open(None) {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_DIB, HANDLE(g.0)).is_ok();
        let _ = CloseClipboard();
        ok
    }
}
