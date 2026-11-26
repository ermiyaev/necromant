// Everything the program needs to print is its own code: the printer is found
// on the USB cable by its ids and the page is sent straight to it over CAPT 1.
// No file made by Canon ships inside this executable — the driver is not needed
// for printing, and passing it on would be passing on somebody else's software.

use std::path::PathBuf;

/// The app's own mark (the printer with the N), used for the title bar and
/// task switcher; the same artwork becomes the .exe icon in build.rs.
pub static ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// A photograph of the machine itself (transparent PNG), so the window shows
/// the LBP-810 instead of a drawing of it.
pub static PRINTER_PNG: &[u8] = include_bytes!("../assets/printer.png");

/// A cog for the network chip, drawn once and shipped with the program so the
/// interface does not depend on a font glyph that may be missing.
pub static GEAR_PNG: &[u8] = include_bytes!("../assets/gear.png");

/// A wifi antenna for the network chip, drawn in the same weight as the cog.
pub static WIFI_PNG: &[u8] = include_bytes!("../assets/wifi.png");

/// The easter egg: a looping burning skull (animated WebP with transparency)
/// shown instead of the printer after ten quick pokes at its picture.
pub static SKULL_WEBP: &[u8] = include_bytes!("../assets/skull.webp");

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

/// The original Canon package is no longer carried inside the program: it is not
/// needed to print, and shipping it would mean passing on software that belongs
/// to Canon. The caller shows this line instead of a package card.
pub fn ensure_original() -> Result<PathBuf, String> {
    Err("Оригинальный пакет Canon в программу больше не входит и для печати не нужен.".into())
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

/// The driver folder is kept only for a person who installs Canon's own driver
/// outside this program. Nothing is unpacked from the executable any more, so the
/// folder is created empty and the setup script simply skips the driver steps.
pub fn ensure_capt() -> Result<PathBuf, String> {
    let dir = capt_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку драйвера: {e}"))?;
    Ok(dir)
}

/// Kept for the report sheet; the original package is no longer shipped.
pub fn original_len() -> usize {
    0
}
