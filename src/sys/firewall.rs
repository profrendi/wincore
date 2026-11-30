//! Blokir/Buka akses internet per aplikasi lewat Windows Firewall (butuh Admin).
//! Aturan diberi nama unik "WinCore_Block_<nama>" dan dicatat di config supaya bisa dibuka lagi.

pub fn rule_name(exe_name: &str) -> String {
    let clean: String = exe_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("WinCore_Block_{}", clean)
}

pub fn rule_exists(rule: &str) -> bool {
    let name = format!("name={}", rule);
    super::run_hidden(
        "netsh.exe",
        &["advfirewall", "firewall", "show", "rule", &name],
    )
    .0
}

pub fn block(rule: &str, exe_path: &str) -> Result<(), String> {
    if rule_exists(rule) {
        return Ok(());
    }
    let name = format!("name={}", rule);
    let program = format!("program={}", exe_path);
    let (ok, out) = super::run_hidden(
        "netsh.exe",
        &[
            "advfirewall",
            "firewall",
            "add",
            "rule",
            &name,
            "dir=out",
            "action=block",
            &program,
            "enable=yes",
        ],
    );
    if ok {
        Ok(())
    } else {
        Err(format!("Firewall menolak (butuh Admin?): {}", out))
    }
}

pub fn unblock(rule: &str) -> Result<(), String> {
    let name = format!("name={}", rule);
    let (ok, out) = super::run_hidden(
        "netsh.exe",
        &["advfirewall", "firewall", "delete", "rule", &name],
    );
    if ok || !rule_exists(rule) {
        Ok(())
    } else {
        Err(out)
    }
}
