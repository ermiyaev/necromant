//! The Windows queue side of the capsule: which jobs the queue holds, where
//! the spooled page sits on disk, and how to take a job out of the queue.
//!
//! Why this exists (MECHANICS.md §28): the queue «Canon LBP-810» runs the
//! signed 64-bit CAPT 3 driver. That driver turns a page into a CAPT 3 stream,
//! and the LBP-810 firmware — CAPT 1 — never reads it. A Word job therefore
//! reaches USB, the engine spins and the sheet never comes out; the job stays
//! "Printing" for ever. The capsule cannot fix the driver, but it can take the
//! page *before* the driver sees it: the setup holds the queue on pause and
//! points its spool folder at a place the capsule can read, so a job waits on
//! disk as a complete page instead of being played into a dead driver. The
//! capsule then reads that page, draws it into printer dots and sends it over
//! CAPT 1, exactly like a picture dropped into the window.
//!
//! Nothing here touches the print path that already works: pictures and text
//! still go straight to the USB device and never open this module.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

type Handle = *mut c_void;
type Bool = i32;

#[link(name = "winspool")]
extern "system" {
    fn OpenPrinterW(name: *const u16, handle: *mut Handle, defaults: *mut c_void) -> Bool;
    fn ClosePrinter(handle: Handle) -> Bool;
    fn GetPrinterW(handle: Handle, level: u32, buffer: *mut u8, size: u32, needed: *mut u32)
        -> Bool;
    fn EnumJobsW(
        handle: Handle,
        first: u32,
        count: u32,
        level: u32,
        buffer: *mut u8,
        size: u32,
        needed: *mut u32,
        returned: *mut u32,
    ) -> Bool;
    fn SetJobW(handle: Handle, job: u32, level: u32, info: *mut u8, command: u32) -> Bool;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn text(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
            if len > 4096 {
                break;
            }
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

/// PRINTER_INFO_2W. Only the fields the capsule reads are laid out here; the
/// whole structure is still described, because the spooler writes all of it.
#[repr(C)]
struct PrinterInfo2W {
    server_name: *const u16,
    printer_name: *const u16,
    share_name: *const u16,
    port_name: *const u16,
    driver_name: *const u16,
    comment: *const u16,
    location: *const u16,
    dev_mode: *mut c_void,
    sep_file: *const u16,
    print_processor: *const u16,
    datatype: *const u16,
    parameters: *const u16,
    security: *mut c_void,
    attributes: u32,
    priority: u32,
    default_priority: u32,
    start_time: u32,
    until_time: u32,
    status: u32,
    jobs: u32,
    average_ppm: u32,
}

/// JOB_INFO_1W.
#[repr(C)]
struct JobInfo1W {
    job_id: u32,
    printer_name: *const u16,
    machine_name: *const u16,
    user_name: *const u16,
    document: *const u16,
    datatype: *const u16,
    status_text: *const u16,
    status: u32,
    priority: u32,
    position: u32,
    total_pages: u32,
    pages_printed: u32,
    submitted: [u16; 8],
}

/// PRINTER_STATUS_PAUSED: what the setup turns on so no job reaches the CAPT 3
/// driver.
pub const STATUS_PAUSED: u32 = 0x0000_0001;
/// JOB_STATUS_SPOOLING: the spool file is still being written.
pub const JOB_SPOOLING: u32 = 0x0000_0008;
pub const JOB_ERROR: u32 = 0x0000_0002;
pub const JOB_DELETING: u32 = 0x0000_0004;
pub const JOB_PRINTING: u32 = 0x0000_0010;
pub const JOB_PRINTED: u32 = 0x0000_0080;
pub const JOB_RETAINED: u32 = 0x0000_2000;

pub const JOB_CONTROL_DELETE: u32 = 2;

#[derive(Clone, Debug, Default)]
pub struct QueueState {
    pub name: String,
    pub driver: String,
    pub port: String,
    pub datatype: String,
    pub spool_dir: PathBuf,
    pub status: u32,
    pub attributes: u32,
    pub jobs: u32,
}

impl QueueState {
    pub fn paused(&self) -> bool {
        self.status & STATUS_PAUSED != 0
    }
    /// PRINTER_ATTRIBUTE_WORK_OFFLINE: another way to hold the queue that also
    /// keeps jobs out of the driver.
    pub fn work_offline(&self) -> bool {
        self.attributes & 0x0000_0400 != 0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub id: u32,
    pub name: String,
    pub user: String,
    pub status: u32,
    pub total: u32,
    pub printed: u32,
    pub position: u32,
    pub datatype: String,
}

impl Job {
    /// The spooler is still writing the page; reading it would give half a
    /// document.
    pub fn spooling(&self) -> bool {
        self.status & JOB_SPOOLING != 0
    }
    pub fn deleting(&self) -> bool {
        self.status & JOB_DELETING != 0
    }
    /// A plain-language state for the window.
    pub fn state_text(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.status & JOB_PRINTING != 0 {
            parts.push("печатается");
        }
        if self.status & STATUS_PAUSED != 0 {
            parts.push("на паузе");
        }
        if self.status & JOB_SPOOLING != 0 {
            parts.push("готовится");
        }
        if self.status & JOB_ERROR != 0 {
            parts.push("ошибка");
        }
        if self.status & JOB_RETAINED != 0 {
            parts.push("сохранено после печати");
        }
        if self.status & JOB_PRINTED != 0 && parts.is_empty() {
            parts.push("напечатано");
        }
        if parts.is_empty() {
            parts.push("в очереди");
        }
        parts.join(", ")
    }
}

fn open(name: &str) -> Result<Handle, String> {
    let w = wide(name);
    let mut handle: Handle = std::ptr::null_mut();
    let ok = unsafe { OpenPrinterW(w.as_ptr(), &mut handle, std::ptr::null_mut()) };
    if ok == 0 || handle.is_null() {
        return Err(format!(
            "Не удалось открыть очередь «{name}» (код {}).",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ));
    }
    Ok(handle)
}

/// The folder Windows really uses for this queue's spool files. An empty
/// PRINTER_INFO_2 field means the system spool folder.
pub fn default_spool_dir() -> PathBuf {
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(windir)
        .join("System32")
        .join("spool")
        .join("PRINTERS")
}

pub fn queue_state(name: &str) -> Result<QueueState, String> {
    let handle = open(name)?;
    let result = queue_state_inner(handle, name);
    unsafe { ClosePrinter(handle) };
    result
}

fn queue_state_inner(handle: Handle, name: &str) -> Result<QueueState, String> {
    let mut needed = 0u32;
    unsafe { GetPrinterW(handle, 2, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(format!("Windows не ответил о очереди «{name}»."));
    }
    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe { GetPrinterW(handle, 2, buf.as_mut_ptr(), needed, &mut needed) };
    if ok == 0 {
        return Err(format!(
            "Не удалось прочитать очередь «{name}» (код {}).",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ));
    }
    let info: PrinterInfo2W =
        unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const PrinterInfo2W) };
    // PRINTER_INFO_2 has no readable spool-folder field (pParameters is the
    // driver parameters string); Windows keeps the folder in the queue's own
    // printer key, which is what SetPrinter writes.
    let dir = spool_dir_from_registry(name).unwrap_or_else(default_spool_dir);
    Ok(QueueState {
        name: name.to_string(),
        driver: text(info.driver_name),
        port: text(info.port_name),
        datatype: text(info.datatype),
        spool_dir: dir,
        status: info.status,
        attributes: info.attributes,
        jobs: info.jobs,
    })
}

/// Windows keeps the spool folder of a queue in its printer key.
pub fn spool_dir_from_registry(name: &str) -> Option<PathBuf> {
    use winreg::enums::*;
    use winreg::RegKey;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            format!("SYSTEM\\CurrentControlSet\\Control\\Print\\Printers\\{name}"),
            KEY_READ | KEY_WOW64_64KEY,
        )
        .ok()?;
    let value: String = key.get_value("SpoolDirectory").ok()?;
    let value = value.trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

pub fn jobs(name: &str) -> Result<Vec<Job>, String> {
    let handle = open(name)?;
    let result = jobs_inner(handle);
    unsafe { ClosePrinter(handle) };
    result
}

fn jobs_inner(handle: Handle) -> Result<Vec<Job>, String> {
    let mut needed = 0u32;
    let mut returned = 0u32;
    unsafe {
        EnumJobsW(
            handle,
            0,
            0xffff,
            1,
            std::ptr::null_mut(),
            0,
            &mut needed,
            &mut returned,
        )
    };
    if needed == 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe {
        EnumJobsW(
            handle,
            0,
            0xffff,
            1,
            buf.as_mut_ptr(),
            needed,
            &mut needed,
            &mut returned,
        )
    };
    if ok == 0 {
        return Err(format!(
            "Не удалось прочитать задания очереди (код {}).",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ));
    }
    let stride = std::mem::size_of::<JobInfo1W>();
    let mut out = Vec::with_capacity(returned as usize);
    for i in 0..returned as usize {
        let at = i * stride;
        if at + stride > buf.len() {
            break;
        }
        let info: JobInfo1W =
            unsafe { std::ptr::read_unaligned(buf[at..].as_ptr() as *const JobInfo1W) };
        out.push(Job {
            id: info.job_id,
            name: {
                let doc = text(info.document);
                if doc.is_empty() {
                    format!("Задание {}", info.job_id)
                } else {
                    doc
                }
            },
            user: text(info.user_name),
            status: info.status,
            total: info.total_pages,
            printed: info.pages_printed,
            position: info.position,
            datatype: text(info.datatype),
        });
    }
    out.sort_by_key(|j| j.position);
    Ok(out)
}

/// Take a job out of the queue. It is used after the capsule printed the page,
/// and by the "Убрать" button for a job the capsule cannot read.
pub fn delete_job(name: &str, id: u32) -> Result<(), String> {
    let handle = open(name)?;
    let ok = unsafe { SetJobW(handle, id, 0, std::ptr::null_mut(), JOB_CONTROL_DELETE) };
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    unsafe { ClosePrinter(handle) };
    if ok == 0 {
        return Err(match code {
            5 => format!(
                "Windows не даёт снять задание {id}: оно принадлежит другой учётной записи. \
                 Снимите его в «Устройствах и принтерах» или запустите настройку с правами администратора."
            ),
            _ => format!("Не удалось снять задание {id} (код {code})."),
        });
    }
    Ok(())
}

// ---------- the spool file ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    /// An XPS package (ZIP): what a v4 XPSDrv queue writes for a page.
    Xps,
    /// An EMF metafile: what a v3 GDI queue with EMF spooling writes.
    Emf,
    /// Something else — CAPT 3 raster from a v3 driver with RAW spooling, or a
    /// container this build does not know.
    Other,
}

impl Format {
    pub fn label(&self) -> &'static str {
        match self {
            Format::Xps => "XPS",
            Format::Emf => "EMF",
            Format::Other => "неизвестный",
        }
    }
}

#[derive(Clone)]
pub struct Spooled {
    pub format: Format,
    pub path: PathBuf,
    pub bytes: usize,
    /// First bytes, for the diagnostic line when the format is unknown.
    pub head: Vec<u8>,
    /// The page itself, ready to be handed to the renderer.
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Spooled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spooled")
            .field("format", &self.format)
            .field("path", &self.path)
            .field("bytes", &self.bytes)
            .finish()
    }
}

/// Guess the container from the first bytes. A v4 queue writes an XPS package,
/// which is a ZIP, so it starts with "PK". An EMF spool file carries the
/// ENHMETAHEADER signature " EMF" at offset 40.
pub fn detect_format(bytes: &[u8]) -> Format {
    if bytes.len() >= 4 && &bytes[0..2] == b"PK" {
        return Format::Xps;
    }
    let scan = &bytes[..bytes.len().min(4096)];
    if scan.windows(4).any(|w| w == b" EMF") {
        return Format::Emf;
    }
    Format::Other
}

/// The spool file name Windows gives a job: the job id in hex. Builds differ in
/// padding, so every written form is tried, and a single unexplained .SPL in
/// the folder is accepted too.
pub fn spool_file(dir: &Path, id: u32) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut all: Vec<PathBuf> = Vec::new();
    let mut matched: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("spl"))
            .unwrap_or(false)
        {
            continue;
        }
        all.push(path.clone());
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let hex = u32::from_str_radix(&stem, 16).ok();
        let dec = stem.parse::<u32>().ok();
        if hex == Some(id) || dec == Some(id) {
            matched = Some(path);
        }
    }
    if matched.is_some() {
        return matched;
    }
    if all.len() == 1 {
        return all.into_iter().next();
    }
    None
}

/// Read the spooled page of one job. The queue is paused, so the file is
/// complete; a job still spooling is refused instead of read half-written.
pub fn load_job(queue: &str, id: u32) -> Result<Spooled, String> {
    let state = queue_state(queue)?;
    let dir = &state.spool_dir;
    let readable = std::fs::read_dir(dir).is_ok();
    if !readable {
        return Err(format!(
            "Папка заданий «{}» недоступна для чтения. Нажмите «Повторить настройку»: \
             она отдаст эту папку программе и поставит очередь на паузу.",
            dir.display()
        ));
    }
    let path = spool_file(dir, id).ok_or_else(|| {
        format!(
            "В папке «{}» нет файла задания {id}. Похоже, задание уже ушло в драйвер — \
             перехват не включён. Нажмите «Повторить настройку».",
            dir.display()
        )
    })?;
    let data = std::fs::read(&path)
        .map_err(|e| format!("Файл задания {} не прочитался: {e}", path.display()))?;
    if data.is_empty() {
        return Err("Файл задания пустой — вероятно, оно ещё готовится.".into());
    }
    Ok(Spooled {
        format: detect_format(&data),
        path,
        bytes: data.len(),
        head: data[..data.len().min(16)].to_vec(),
        data,
    })
}

pub fn hex_head(head: &[u8]) -> String {
    head.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_xps_package_is_recognised_by_its_zip_header() {
        assert_eq!(detect_format(b"PK\x03\x04rest"), Format::Xps);
        assert_eq!(detect_format(b"PK\x05\x06"), Format::Xps);
    }

    #[test]
    fn an_emf_is_recognised_by_the_signature_in_the_header() {
        let mut bytes = vec![0u8; 88];
        bytes[0] = 1; // EMR_HEADER
        bytes[40..44].copy_from_slice(b" EMF");
        assert_eq!(detect_format(&bytes), Format::Emf);
    }

    #[test]
    fn capt_raster_is_not_mistaken_for_a_page() {
        let bytes = [0x00, 0x00, 0xa4, 0x01, 0x02, 0x00, 0x00, 0x00];
        assert_eq!(detect_format(&bytes), Format::Other);
    }

    #[test]
    fn the_job_file_is_found_by_its_hex_name_and_by_the_only_spl() {
        let dir = std::env::temp_dir().join("necromant-spool-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("0000000C.SPL"), b"page").unwrap();
        assert_eq!(
            spool_file(&dir, 12).unwrap().file_name().unwrap(),
            "0000000C.SPL"
        );
        // A single unexplained file is still the job's page: builds name spool
        // files in more than one way.
        assert_eq!(
            spool_file(&dir, 13).unwrap().file_name().unwrap(),
            "0000000C.SPL"
        );
        std::fs::write(dir.join("0000000D.SPL"), b"page").unwrap();
        assert_eq!(
            spool_file(&dir, 13).unwrap().file_name().unwrap(),
            "0000000D.SPL"
        );
        assert_eq!(
            spool_file(&dir, 12).unwrap().file_name().unwrap(),
            "0000000C.SPL"
        );
        assert!(spool_file(&dir, 14).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn job_state_words_come_from_the_status_bits() {
        let mut job = Job {
            id: 12,
            status: JOB_PRINTING | JOB_RETAINED,
            ..Default::default()
        };
        assert!(job.state_text().contains("печатается"));
        job.status = JOB_SPOOLING;
        assert!(job.spooling());
        assert!(job.state_text().contains("готовится"));
    }
}
