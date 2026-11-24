// Facts about the drivers the app carries, and the one Windows fact the app
// cannot get from PowerShell cheaply: which USB port the LBP-810 landed on.
//
// The old version of this file patched a modern INF to add the printer's USB
// hardware ID. That breaks the catalog signature, Windows refuses the package
// ("недопустимые аргументы") and the driver name never exists, which is what
// the person saw at step 6. Nothing here edits an INF: the signed driver is
// installed as it is and the queue is bound to the port Windows gave the
// printer.

use std::path::PathBuf;
use winreg::enums::*;
use winreg::RegKey;

/// Hardware IDs the original 2007 INF lists for the LBP-810 (CAP1ASTK.INF).
pub const LBP810_USB_HWID: &str = "USBPRINT\\CanonLBP-810AC2D";
pub const LBP810_LPT_HWID: &str = "LPTENUM\\CanonLBP-810AC2D";

/// The original INF is NTx86 only: XP (5.1) and Vista (6.0).
pub const ORIGINAL_INF_ARCH: &str = "только 32-бит (NTx86.5.1, NTx86.6.0)";
pub const ORIGINAL_DRIVER_VERSION: &str = "1.10.1.014";

#[derive(Clone, Debug, Default)]
pub struct PortInfo {
    /// Windows name of the port, e.g. USB001.
    pub port: String,
    /// Instance key under USBPRINT, e.g. CanonLBP-810AC2D.
    pub instance: String,
    /// Friendly description when Windows has one.
    pub description: String,
    /// Full device instance path, e.g. USBPRINT\CANONLBP-810AC2D\6&1a2b3c4d&0&USB001.
    /// This is the string Get-PnpDevice reports, so it can be matched against
    /// the devices Windows says are attached right now.
    pub path: String,
    /// Windows currently reports this device as attached.
    pub present: bool,
}

/// Look for the printer under Enum\USBPRINT and read the port Windows assigned.
/// This is where usbprint.sys stores the name ("USB001") the spooler uses.
///
/// The port name is never a choice the person has to make: Windows numbers the
/// socket the cable is in. A printer moved to another socket leaves its old
/// entry behind in the same registry key, so every entry is collected here and
/// the caller picks the one that is attached now.
pub fn lbp810_ports() -> Vec<PortInfo> {
    let mut out = Vec::new();
    let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            "SYSTEM\\CurrentControlSet\\Enum\\USBPRINT",
            KEY_READ | KEY_WOW64_64KEY,
        )
    else {
        return out;
    };
    for id in root.enum_keys().flatten() {
        let dev = match root.open_subkey_with_flags(&id, KEY_READ | KEY_WOW64_64KEY) {
            Ok(k) => k,
            Err(_) => continue,
        };
        for inst in dev.enum_keys().flatten() {
            let key = match dev.open_subkey_with_flags(&inst, KEY_READ | KEY_WOW64_64KEY) {
                Ok(k) => k,
                Err(_) => continue,
            };
            let port: String = key
                .open_subkey_with_flags("Device Parameters", KEY_READ | KEY_WOW64_64KEY)
                .ok()
                .and_then(|p| p.get_value::<String, _>("PortName").ok())
                .unwrap_or_default();
            let desc: String = key.get_value("DeviceDesc").unwrap_or_default();
            let friendly: String = key.get_value("FriendlyName").unwrap_or_default();
            let upper = id.to_ascii_uppercase();
            let is_ours = upper.contains("LBP-810")
                || desc.to_ascii_uppercase().contains("LBP-810")
                || friendly.to_ascii_uppercase().contains("LBP-810");
            if !is_ours {
                continue;
            }
            out.push(PortInfo {
                port,
                instance: id.clone(),
                description: if friendly.is_empty() { desc } else { friendly },
                path: format!("USBPRINT\\{id}\\{inst}"),
                present: false,
            });
        }
    }
    // Entries with a port name first: an instance Windows never finished
    // setting up has nothing to offer.
    out.sort_by_key(|p| p.port.is_empty());
    out
}

/// The port to use, preferring the entry Windows reports as attached.
/// `present` holds the instance paths from Get-PnpDevice (see diag::Live);
/// `usb_attached` says the printer's own USB device is enumerated right now.
pub fn lbp810_port_with(present: &[String], usb_attached: bool) -> Option<PortInfo> {
    let mut all = lbp810_ports();
    if all.is_empty() {
        return None;
    }
    for p in all.iter_mut() {
        p.present = present.iter().any(|id| id.eq_ignore_ascii_case(&p.path));
    }
    // One remembered entry plus a live cable means the same socket: the port
    // name Windows wrote does not change while the cable stays in place.
    if usb_attached && all.iter().filter(|p| !p.port.is_empty()).count() == 1 {
        if let Some(p) = all.iter_mut().find(|p| !p.port.is_empty()) {
            p.present = true;
        }
    }
    all.iter()
        .find(|p| p.present && !p.port.is_empty())
        .cloned()
        .or_else(|| all.iter().find(|p| !p.port.is_empty()).cloned())
        .or_else(|| all.first().cloned())
}

pub fn lbp810_port() -> Option<PortInfo> {
    lbp810_port_with(&[], false)
}

/// Every USB printer port Windows currently has, used to explain what the app
/// sees when the printer itself is not attached.
pub fn usb_ports() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            "SYSTEM\\CurrentControlSet\\Control\\Print\\Monitors\\USB Monitor\\Ports",
            KEY_READ | KEY_WOW64_64KEY,
        )
    {
        for name in root.enum_keys().flatten() {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// The number of files in the unpacked driver folder (what Windows will see).
pub fn capt_file_count() -> usize {
    std::fs::read_dir(crate::bundle::capt_dir())
        .map(|r| {
            r.flatten()
                .filter(|e| e.path().is_file())
                .filter(|e| {
                    !e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("bundle.size")
                })
                .count()
        })
        .unwrap_or(0)
}

/// A short list of the files Windows needs, for the "what is inside" page.
pub fn capt_highlights() -> Vec<(&'static str, &'static str)> {
    vec![
        ("CNAB8STD.INF", "описание драйвера"),
        ("CNAB8STD.CAT", "подпись Microsoft"),
        ("CNAB8M.DLL", "сам драйвер печати (x64)"),
        ("CNAB8MUI.DLL", "окна настроек"),
        ("CNAP2LMD.DLL", "монитор состояния"),
        ("LB3050AK.XPD", "описание модели"),
        ("CNAB8UND.EXE", "программа удаления"),
    ]
}

pub fn missing_highlights() -> Vec<&'static str> {
    capt_highlights()
        .into_iter()
        .filter(|(name, _)| !crate::bundle::capt_dir().join(name).is_file())
        .map(|(name, _)| name)
        .collect()
}

pub fn capt_path_string() -> String {
    let p: PathBuf = crate::bundle::capt_dir();
    p.display().to_string()
}
