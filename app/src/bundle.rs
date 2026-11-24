// Everything the app needs to print is inside the executable: the original
// 2007 Canon LBP-810 package (the self-extracting archive the person gave us)
// and the signed 64-bit CAPT driver set that speaks to the same printer
// language. Nothing is downloaded and nothing has to be found in Downloads.

use std::io::{Cursor, Read};
use std::path::PathBuf;

/// The untouched original package, byte for byte.
pub static ORIGINAL_SFX: &[u8] = include_bytes!("../assets/lbp810-original.exe");

/// The 64-bit Canon CAPT driver set (CNAB8STD.INF + signed catalog + modules),
/// expanded from the LBP3010/3018/3050 package and packed as a zip.
pub static CAPT_ZIP: &[u8] = include_bytes!("../assets/capt64.zip");

/// A photograph of the machine itself (transparent PNG), so the window shows
/// the LBP-810 instead of a drawing of it.
pub static PRINTER_PNG: &[u8] = include_bytes!("../assets/printer.png");

/// The same photograph made into a Windows icon (16…256 px) by build.rs: it is
/// linked into the executable as the program's icon and read back here so the
/// tray can put the same picture next to the clock.
pub static ICON_ICO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.ico"));

/// Published model name inside CNAB8STD.INF — this is the name Windows
/// registers the driver under, so it must match exactly.
pub const CAPT_MODEL: &str = "Canon LBP3010/LBP3018/LBP3050";
pub const CAPT_INF: &str = "CNAB8STD.INF";
pub const CAPT_CAT: &str = "CNAB8STD.CAT";
pub const CAPT_DRIVER_VERSION: &str = "1.10.0.0";
pub const CAPT_DRIVER_DATE: &str = "29.10.2012";
pub const CAPT_ENGINE: &str = "CAPT 3";
pub const CAPT_FILES: usize = 41;
pub const CAPT_BYTES: usize = 19_686_980;
pub const ORIGINAL_BYTES: usize = 1_954_816;

/// The queue the app creates and looks for.
pub const QUEUE_NAME: &str = "Canon LBP-810";

/// The queue other programs print to: the receiving desk of the capsule. Its
/// driver is the PDF writer Windows already carries, and its port is a file, so
/// a finished page waits on disk instead of being played into a printer driver.
pub const RECEIVER_NAME: &str = "Некромант";
pub const RECEIVER_DRIVER: &str = "Microsoft Print To PDF";

/// The port whose name is a path: Windows writes the page into this file.
pub fn receiver_port_file() -> PathBuf {
    let base = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    PathBuf::from(base)
        .join("Necromant-LBP810")
        .join("port")
        .join("job.pdf")
}

pub fn original_file_name() -> &'static str {
    "LBP-810_R110_V110_Win_x32_RU_7.exe"
}

fn bundled_dir() -> PathBuf {
    crate::sys::app_dir().join("bundled")
}

/// Write the original package out of the executable once, so the reader and
/// the unpacker work exactly as they did with the person's own copy.
pub fn ensure_original() -> Result<PathBuf, String> {
    let dir = bundled_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку программы: {e}"))?;
    let path = dir.join(original_file_name());
    let ok = std::fs::metadata(&path)
        .map(|m| m.len() == ORIGINAL_SFX.len() as u64)
        .unwrap_or(false);
    if !ok {
        std::fs::write(&path, ORIGINAL_SFX)
            .map_err(|e| format!("Не удалось распаковать оригинальный архив: {e}"))?;
    }
    Ok(path)
}

/// The driver folder handed to Windows. Written from the executable, so the
/// installer always has every file it needs, whatever is in Downloads.
pub fn capt_dir() -> PathBuf {
    crate::sys::app_dir().join("capt64")
}

pub fn capt_inf() -> PathBuf {
    capt_dir().join(CAPT_INF)
}

pub fn capt_ready() -> bool {
    capt_inf().is_file() && capt_dir().join(CAPT_CAT).is_file()
}

/// Unpack the bundled driver set. Returns the folder. A marker file records
/// the bundle size, so a newer build replaces an older copy on disk.
pub fn ensure_capt() -> Result<PathBuf, String> {
    let dir = capt_dir();
    let marker = dir.join("bundle.size");
    let want = CAPT_ZIP.len().to_string();
    let current = std::fs::read_to_string(&marker).unwrap_or_default();
    if capt_ready() && current.trim() == want {
        return Ok(dir);
    }
    if dir.exists() {
        std::fs::remove_dir_all(&dir).ok();
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку драйвера: {e}"))?;

    let mut archive = zip::ZipArchive::new(Cursor::new(CAPT_ZIP))
        .map_err(|e| format!("Встроенный набор драйверов повреждён: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Не удалось прочитать набор драйверов: {e}"))?;
        let name = entry.name().to_string();
        // The bundle is flat; refuse anything that tries to leave the folder.
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            continue;
        }
        if name.is_empty() {
            continue;
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Не удалось распаковать {name}: {e}"))?;
        std::fs::write(dir.join(&name), &bytes)
            .map_err(|e| format!("Не удалось записать {name}: {e}"))?;
    }
    if !capt_ready() {
        return Err("Во встроенном наборе нет установочного файла драйвера".into());
    }
    std::fs::write(dir.join("bundle.size"), want).ok();
    Ok(dir)
}

/// The library folder (docs and help) is not needed for printing but proves
/// the original package is intact; keep the size handy for the sheet.
pub fn original_len() -> usize {
    ORIGINAL_SFX.len()
}
