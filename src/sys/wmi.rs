//! Akses WMI langsung lewat COM (tanpa PowerShell, jadi tidak memicu pemindaian AMSI Defender).
//! Selalu dipakai dari thread latar yang sudah memanggil `com_init()`.
use windows::core::{BSTR, PCWSTR, VARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CoUninitialize,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayCreateVector, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayPutElement,
};
use windows::Win32::System::Variant::{VT_ARRAY, VT_BSTR};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};

pub struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn com_init() -> ComGuard {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // Bisa gagal (RPC_E_TOO_LATE) bila sudah diset; aman diabaikan karena ada CoSetProxyBlanket.
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
    }
    ComGuard
}

pub struct Wmi {
    svc: IWbemServices,
}

fn err(e: windows::core::Error) -> String {
    format!("{} (0x{:08X})", e.message(), e.code().0)
}

impl Wmi {
    pub fn connect(namespace: &str) -> Result<Self, String> {
        unsafe {
            let loc: IWbemLocator =
                CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(err)?;
            let svc = loc
                .ConnectServer(
                    &BSTR::from(namespace),
                    &BSTR::new(),
                    &BSTR::new(),
                    &BSTR::new(),
                    0,
                    &BSTR::new(),
                    None,
                )
                .map_err(err)?;
            CoSetProxyBlanket(
                &svc,
                10, // RPC_C_AUTHN_WINNT
                0,  // RPC_C_AUTHZ_NONE
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
            .map_err(err)?;
            Ok(Self { svc })
        }
    }

    /// Ambil objek pertama dari `SELECT * FROM class`.
    pub fn first(&self, class: &str) -> Result<IWbemClassObject, String> {
        unsafe {
            let q = format!("SELECT * FROM {}", class);
            let en = self
                .svc
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from(q.as_str()),
                    WBEM_GENERIC_FLAG_TYPE(
                        WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0,
                    ),
                    None,
                )
                .map_err(err)?;
            let mut objs = [None];
            let mut n = 0u32;
            en.Next(WBEM_INFINITE, &mut objs, &mut n)
                .ok()
                .map_err(err)?;
            objs[0]
                .take()
                .filter(|_| n > 0)
                .ok_or_else(|| format!("{} kosong", class))
        }
    }

    /// Jalankan method statis WMI (mis. MSFT_MpPreference.Set) dengan parameter.
    pub fn call_static(
        &self,
        class: &str,
        method: &str,
        params: &[(&str, VARIANT)],
    ) -> Result<(), String> {
        unsafe {
            let mut cls: Option<IWbemClassObject> = None;
            self.svc
                .GetObject(
                    &BSTR::from(class),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    Some(&mut cls),
                    None,
                )
                .map_err(err)?;
            let cls = cls.ok_or("kelas WMI tidak ada")?;
            let mw = crate::common::wide(method);
            let mut in_sig: Option<IWbemClassObject> = None;
            let mut out_sig: Option<IWbemClassObject> = None;
            cls.GetMethod(PCWSTR(mw.as_ptr()), 0, &mut in_sig, &mut out_sig)
                .map_err(err)?;
            let inst = match in_sig {
                Some(sig) => Some(sig.SpawnInstance(0).map_err(err)?),
                None => None,
            };
            if let Some(inst) = &inst {
                for (name, val) in params {
                    let nw = crate::common::wide(name);
                    inst.Put(PCWSTR(nw.as_ptr()), 0, val, 0)
                        .map_err(|e| format!("{}: {}", name, err(e)))?;
                }
            }
            let mut out: Option<IWbemClassObject> = None;
            self.svc
                .ExecMethod(
                    &BSTR::from(class),
                    &BSTR::from(method),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    inst.as_ref(),
                    Some(&mut out),
                    None,
                )
                .map_err(err)?;
            if let Some(out) = out {
                if let Some(rv) = get_u32(&out, "ReturnValue") {
                    if rv != 0 {
                        return Err(format!("{}.{} gagal (kode {})", class, method, rv));
                    }
                }
            }
            Ok(())
        }
    }
}

fn get_raw(obj: &IWbemClassObject, name: &str) -> Option<VARIANT> {
    let w = crate::common::wide(name);
    let mut v = VARIANT::default();
    unsafe { obj.Get(PCWSTR(w.as_ptr()), 0, &mut v, None, None).ok()? };
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

pub fn get_bool(obj: &IWbemClassObject, name: &str) -> Option<bool> {
    let v = get_raw(obj, name)?;
    bool::try_from(&v).ok()
}

pub fn get_u32(obj: &IWbemClassObject, name: &str) -> Option<u32> {
    let v = get_raw(obj, name)?;
    i32::try_from(&v).ok().map(|x| x as u32)
}

pub fn get_strings(obj: &IWbemClassObject, name: &str) -> Vec<String> {
    let Some(v) = get_raw(obj, name) else {
        return Vec::new();
    };
    unsafe {
        let raw = v.as_raw();
        let vt = raw.Anonymous.Anonymous.vt;
        if vt != (VT_ARRAY.0 | VT_BSTR.0) {
            return BSTR::try_from(&v)
                .map(|b| vec![b.to_string()])
                .unwrap_or_default();
        }
        let psa = raw.Anonymous.Anonymous.Anonymous.parray as *const SAFEARRAY;
        if psa.is_null() {
            return Vec::new();
        }
        let (Ok(lo), Ok(hi)) = (SafeArrayGetLBound(psa, 1), SafeArrayGetUBound(psa, 1)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for i in lo..=hi {
            let mut b = BSTR::new();
            if SafeArrayGetElement(psa, &i, &mut b as *mut BSTR as *mut _).is_ok() {
                out.push(b.to_string());
            }
        }
        out
    }
}

/// Buat VARIANT berisi array string (string[] di WMI).
pub fn string_array(items: &[String]) -> Result<VARIANT, String> {
    unsafe {
        let psa = SafeArrayCreateVector(VT_BSTR, 0, items.len() as u32);
        if psa.is_null() {
            return Err("SafeArrayCreateVector gagal".into());
        }
        for (i, s) in items.iter().enumerate() {
            let b = BSTR::from(s.as_str());
            let idx = i as i32;
            // SafeArrayPutElement menyalin BSTR, jadi `b` aman di-drop setelahnya.
            SafeArrayPutElement(psa, &idx, b.as_ptr() as *const _).map_err(err)?;
        }
        let mut raw: windows::core::imp::VARIANT = std::mem::zeroed();
        raw.Anonymous.Anonymous.vt = VT_ARRAY.0 | VT_BSTR.0;
        raw.Anonymous.Anonymous.Anonymous.parray = psa as *mut _;
        Ok(VARIANT::from_raw(raw))
    }
}
