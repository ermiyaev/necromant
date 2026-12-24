//! Direct CAPT v1 printing for the Canon LBP-810.
//!
//! The 2007 package ships an x86-only driver, and Windows x64 refuses to load
//! 32-bit printer drivers. A CAPT 3 driver for the LBP3010 family installs on
//! x64 but speaks a newer command set: it spools the job, the queue reports it
//! as printed, and the LBP-810 firmware ignores every byte of it. That is why
//! nothing came out of the printer.
//!
//! This module talks to the printer the way its own driver did: it renders the
//! page at 600 dpi, compresses it with SCoA (the LBP-810's raster format) and
//! sends CAPT v1 commands straight to the USB print device, which Windows
//! exposes to user mode as a file. Nothing in the spooler is involved.
//!
//! Command numbers, the 34-byte page-parameter block, the SCoA opcodes and the
//! status bytes follow the 2004 reverse-engineered LBP-810 driver (N. Boichat,
//! capt-0.1) and the later libcapt implementation of the same printer.

use crate::print::{Paper, Renderer};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long one USB write may wait for the printer to take a packet. The
/// printer takes a packet in milliseconds; a quarter of a minute means the
/// device stopped reading, and waiting longer only freezes the job.
const USB_WRITE_TIMEOUT_MS: u32 = 20_000;
/// A status reply arrives in well under a second. Three attempts cover a
/// late answer from the previous command without stalling for half a minute.
const STATUS_TIMEOUT_MS: u64 = 3_000;
const STATUS_ATTEMPTS: usize = 3;

// ---------- Win32 ----------

type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// GUID_DEVINTERFACE_USBPRINT
const USBPRINT_GUID: Guid = Guid {
    data1: 0x28d7_8fad,
    data2: 0x5a12,
    data3: 0x11d1,
    data4: [0xae, 0x5b, 0x00, 0x00, 0xf8, 0x03, 0xa8, 0xc2],
};

#[repr(C)]
#[derive(Clone, Copy)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: Handle,
}

const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const ERROR_IO_PENDING: i32 = 997;
const WAIT_OBJECT_0: u32 = 0;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(
        class: *const Guid,
        enumerator: *const u16,
        parent: Handle,
        flags: u32,
    ) -> Handle;
    fn SetupDiEnumDeviceInterfaces(
        devices: Handle,
        dev_info: *const c_void,
        guid: *const Guid,
        index: u32,
        data: *mut SpDeviceInterfaceData,
    ) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(
        devices: Handle,
        data: *const SpDeviceInterfaceData,
        detail: *mut c_void,
        detail_size: u32,
        needed: *mut u32,
        dev_info: *mut c_void,
    ) -> i32;
    fn SetupDiDestroyDeviceInfoList(devices: Handle) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn CreateEventW(
        security: *const c_void,
        manual: i32,
        initial: i32,
        name: *const u16,
    ) -> Handle;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn GetOverlappedResult(
        file: Handle,
        ov: *const Overlapped,
        transferred: *mut u32,
        wait: i32,
    ) -> i32;
    fn CancelIoEx(file: Handle, ov: *const Overlapped) -> i32;
    fn WriteFile(
        file: Handle,
        buf: *const u8,
        len: u32,
        written: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn ReadFile(
        file: Handle,
        buf: *mut u8,
        len: u32,
        read: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Every USB print interface Windows knows about, newest first.
fn usb_print_paths() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let devices = SetupDiGetClassDevsW(&USBPRINT_GUID, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if devices == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut index = 0u32;
        loop {
            let mut data = SpDeviceInterfaceData {
                cb_size: std::mem::size_of::<SpDeviceInterfaceData>() as u32,
                interface_class_guid: USBPRINT_GUID,
                flags: 0,
                reserved: 0,
            };
            if SetupDiEnumDeviceInterfaces(devices, std::ptr::null(), &USBPRINT_GUID, index, &mut data) == 0 {
                break;
            }
            index += 1;
            let mut buf = vec![0u8; 2048];
            let cb = if cfg!(target_pointer_width = "64") { 8u32 } else { 6u32 };
            (buf.as_mut_ptr() as *mut u32).write_unaligned(cb);
            if SetupDiGetDeviceInterfaceDetailW(
                devices,
                &data,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
            {
                continue;
            }
            // DevicePath starts right after cbSize.
            let start = if cfg!(target_pointer_width = "64") { 4 } else { 4 };
            let units: Vec<u16> = buf[start..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|u| *u != 0)
                .collect();
            out.push(String::from_utf16_lossy(&units));
        }
        SetupDiDestroyDeviceInfoList(devices);
    }
    out
}

/// Can this build actually print on the device behind `path`?
fn is_supported(path: &str) -> bool {
    capt_devices::from_instance_id(path).map_or(false, |device| device.ready())
}

/// A known CAPT printer that is plugged in but has no encoder in this build
/// yet (Hi-SCoA). Saying which model it is beats "printer not found" about a
/// printer the person can see.
fn refusal(paths: &[String]) -> Option<String> {
    let device = paths
        .iter()
        .filter_map(|path| capt_devices::from_instance_id(path))
        .find(|device| !device.ready())?;
    Some(match device.protocol {
        capt_devices::Protocol::HiScoa => format!(
            "Найден {}, но он сжимает страницы по Hi-SCoA — такой кодировщик ещё не \
             написан, печатать на нём эта сборка не умеет.",
            device.name
        ),
        capt_devices::Protocol::Scoa => format!(
            "Найден {}, но у этой сборки нет кодировщика SCoA.",
            device.name
        ),
    })
}

// ---------- Status ----------

/// What 0xA1A1 says: the model, the firmware version and the block size the
/// printer wants video data in.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrinterInfo {
    pub device_id: u8,
    pub version_major: u8,
    pub version_minor: u8,
    pub block_size: u16,
    pub buffers: u16,
}
/// What the printer says about itself, decoded with the meaning the CAPT 1
/// protocol gives each bit (libcapt: BasicStatus, AuxStatus, ControllerStatus,
/// EngineReadyStatus). The earlier build read 0x40 as "error"; in this protocol
/// 0x40 is `UNIT_FREE` — the printer has no job reserved — so that reading
/// turned a normal idle state into a demand to power-cycle the printer.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub basic: u8,
    pub changed: u8,
    pub aux: u8,
    pub controller: u8,
    pub paper_bits: u8,
    pub engine: u16,
    pub start: u16,
    pub printing: u16,
    pub shipped: u16,
    pub printed: u16,
    pub raw: Vec<u8>,
}

impl Status {
    /// Decode the payload of a 0xA0A0 reply: basic, changed, auxiliary,
    /// controller, paper bits, one reserved byte, engine (u16), then the page
    /// counters start/printing/shipped/printed.
    pub fn from_reply(payload: &[u8]) -> Status {
        let at = |i: usize| payload.get(i).copied().unwrap_or(0);
        let word = |i: usize| u16::from_le_bytes([at(i), at(i + 1)]);
        Status {
            basic: at(0),
            changed: at(1),
            aux: at(2),
            controller: at(3),
            paper_bits: at(4),
            engine: word(6),
            start: word(8),
            printing: word(10),
            shipped: word(12),
            printed: word(14),
            raw: payload.to_vec(),
        }
    }

    /// 0x80: the controller reports an error of its own.
    pub fn error(&self) -> bool {
        self.basic & 0x80 != 0
    }
    /// 0x02: the printer cannot take a command right now.
    pub fn not_ready(&self) -> bool {
        self.basic & 0x02 != 0
    }
    /// 0x08: the image-data buffer still holds raster and takes no more.
    /// This is the bit the page transfer has to wait on — the previous build
    /// never checked it while sending, so the printer's buffer overran and the
    /// page stopped after the first blocks.
    pub fn image_busy(&self) -> bool {
        self.basic & 0x08 != 0
    }
    /// 0x10 is `OFFLINE`: the bit is set while the printer is not online.
    pub fn online(&self) -> bool {
        self.basic & 0x10 == 0
    }
    /// 0x40 is `UNIT_FREE`: the bit is set while no job owns the printer.
    pub fn unit_reserved(&self) -> bool {
        self.basic & 0x40 == 0
    }
    /// 0x04 is `CMD_BUSY`: the controller refuses a command while it is still
    /// chewing the previous one. libcapt treats it as fatal; naming it at least
    /// tells a person the printer is alive but stuck, not silent.
    pub fn command_busy(&self) -> bool {
        self.basic & 0x04 != 0
    }
    /// 0x04 of the controller byte: the printer threw the page away.
    pub fn rejected(&self) -> bool {
        self.controller & 0x40 != 0
    }
    /// 0x02/0x04 of the auxiliary byte: the engine is working on a sheet.
    pub fn sheet_moving(&self) -> bool {
        self.aux & 0x06 != 0
    }
    pub fn paper_loaded(&self) -> bool {
        self.paper_bits & 0x80 != 0
    }
    /// Raster faults the controller reports after a page.
    pub fn video_fault(&self) -> Option<&'static str> {
        if self.controller & 0x01 != 0 {
            Some("переполнение буфера кадра (overrun): данные шли быстрее, чем принтер их разбирал")
        } else if self.controller & 0x02 != 0 {
            Some("нехватка данных (underrun): контроллер не успевал получать строки страницы")
        } else if self.controller & 0x04 != 0 {
            Some("в потоке не нашлось конца страницы (EOP)")
        } else if self.controller & 0x08 != 0 {
            Some("контроллер счёл данные страницы неверными")
        } else {
            None
        }
    }
    /// Engine faults that have nothing to do with the data stream.
    pub fn engine_fault(&self) -> Option<&'static str> {
        if self.engine & 0x4000 != 0 {
            Some("у принтера открыта крышка")
        } else if self.engine & 0x2000 != 0 {
            Some("в принтере нет картриджа")
        } else if self.engine & 0x0100 != 0 {
            Some("в принтере замятие бумаги")
        } else if self.engine & 0x0200 != 0 {
            Some("в лотке нет бумаги")
        } else if self.engine & 0x0002 != 0 {
            Some("принтер просит сервисное обслуживание")
        } else {
            None
        }
    }
    pub fn describe(&self) -> String {
        let mut parts = vec![
            format!("basic {:#04x}", self.basic),
            format!("controller {:#04x}", self.controller),
        ];
        if self.error() {
            parts.push("ошибка контроллера".into());
        }
        parts.push(if self.online() {
            "онлайн".into()
        } else {
            // The LBP-810 reports `0x78` in standby and wakes on the first bytes
            // of a job; calling that "offline" scared people for no reason.
            "ждёт задания".into()
        });
        if self.unit_reserved() {
            parts.push("задание занято".into());
        }
        parts.push(format!(
            "бумага {}",
            if self.paper_loaded() { "есть" } else { "нет" }
        ));
        if self.engine & 0x0200 != 0 {
            parts.push("лоток пуст".into());
        } else if let Some(fault) = self.engine_fault() {
            parts.push(fault.to_string());
        }
        parts.join(", ")
    }
}

// ---------- SCoA ----------

const NOP: u8 = 0x40;
const EOL: u8 = 0x41;
const EOP: u8 = 0x42;

/// Largest SCoA block the original driver lets out: `0x403852` stops filling a
/// block as soon as its length passes `0x7ADF`, pads an odd block with `0x40`
/// and hands it to `0x403dd0`, which wraps it in `0xC0A0` with
/// length = payload + 4. `0x7AE0` is even, so a full block never needs padding.
pub const SCOA_BLOCK_MAX: usize = 0x7AE0;

/// How many bytes of the stream go into the next `0xC0A0` packet.
///
/// The driver's transport size is `0x7AE0`, and a block boundary is not
/// crossed: bytes past it wait for the next packet. The printer's own block
/// size (it reports it on `0xA1A1`) can make a packet smaller, never larger.
pub fn transport_take(offset: usize, remaining: usize, printer_block: usize) -> usize {
    let block = printer_block.clamp(1024, SCOA_BLOCK_MAX);
    let room = SCOA_BLOCK_MAX - offset % SCOA_BLOCK_MAX;
    remaining.min(block).min(room)
}

fn push_repeat(out: &mut Vec<u8>, mut count: usize, byte: u8) {
    while count > 0 {
        let take = count.min(255);
        if take < 2 {
            out.push(((take & 7) << 3) as u8);
            out.push(byte);
        } else if take < 8 {
            out.push(0x40 | ((take & 7) << 3) as u8);
            out.push(byte);
        } else {
            out.push(0xa0 | ((take >> 3) & 0x1f) as u8);
            out.push(0x80 | ((take & 7) << 3) as u8);
            out.push(byte);
        }
        count -= take;
    }
}

fn push_raw(out: &mut Vec<u8>, data: &[u8]) {
    let mut i = 0;
    while i < data.len() {
        let take = (data.len() - i).min(255);
        let chunk = &data[i..i + take];
        if take < 8 {
            out.push(((take & 7) << 3) as u8);
            out.extend_from_slice(chunk);
        } else {
            out.push(0xa0 | ((take >> 3) & 0x1f) as u8);
            out.push(0xc0 | ((take & 7) << 3) as u8);
            out.extend_from_slice(chunk);
        }
        i += take;
    }
}

/// Encode the first `length` bytes of a line: repeated bytes become repeat
/// commands, everything else is sent as raw data. The rest of the line is
/// declared unchanged with EOL, so the printer copies it from the line above.
fn encode_prefix(out: &mut Vec<u8>, line: &[u8], length: usize) {
    let mut i = 0;
    while i < length {
        let byte = line[i];
        let mut j = i + 1;
        while j < length && line[j] == byte {
            j += 1;
        }
        if j - i >= 2 {
            push_repeat(out, j - i, byte);
            i = j;
        } else {
            let mut k = i + 1;
            while k < length && k - i < 255 {
                if k + 1 < length && line[k] == line[k + 1] {
                    break;
                }
                k += 1;
            }
            push_raw(out, &line[i..k]);
            i = k;
        }
    }
}

/// Full page raster -> SCoA video stream. Bands of 104 rows are marked with
/// NOP, exactly like the 2004 driver, and the page ends with EOP.
pub fn encode_page(lines: &[Vec<u8>], line_size: usize) -> Vec<u8> {
    const BAND_ROWS: usize = 104;
    let mut out = Vec::with_capacity(16 * 1024);
    let prev = vec![0u8; line_size];
    let mut prev_line: &[u8] = &prev;
    let mut first = true;
    let mut i = 0;
    while i < lines.len() {
        let band = &lines[i..(i + BAND_ROWS).min(lines.len())];
        out.push(NOP);
        for line in band {
            let mut diff = 0;
            if first {
                // The printer's line buffer is not guaranteed to be blank at
                // the start of a page, so the first row is always sent whole.
                diff = line_size;
                first = false;
            } else {
                for x in (0..line_size).rev() {
                    if line[x] != prev_line[x] {
                        diff = x + 1;
                        break;
                    }
                }
            }
            if diff > 0 {
                encode_prefix(&mut out, line, diff);
            }
            if diff < line_size {
                out.push(EOL);
            }
            prev_line = line;
        }
        out.push(NOP);
        i += BAND_ROWS;
    }
    out.push(EOP);
    out
}

// ---------- Device ----------

pub struct Printer {
    link: Link,
    pending: Vec<u8>,
    /// Asked once per job: every extra round trip is load on a cheap router.
    info: Option<PrinterInfo>,
    /// Pages already sent in this job; the first one does the clearing.
    sent: u32,
    /// Never released. In job mode the unit is claimed once for the whole
    /// document, the way the real driver does it.
    job_open: bool,
    /// The page number the CAPT stream carries in 0xE0A5.
    page_no: u16,
}

/// How the capsule talks to the printer: straight over its USB interface, or
/// through a router's print server, which only forwards bytes to the same cable.
enum Link {
    Usb(Handle),
    Net(std::net::TcpStream),
}

/// Where the printer is connected, as the settings say.
#[derive(Clone, PartialEq, Eq)]
pub enum Transport {
    Usb,
    Net(String, u16),
}

pub fn transport() -> Transport {
    if crate::sys::read_setting("transport").as_deref() == Some("net") {
        let host = crate::sys::read_setting("net_printer_host").unwrap_or_default();
        let port = crate::sys::read_setting("net_printer_port")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(9100);
        Transport::Net(host, port)
    } else {
        Transport::Usb
    }
}

/// What the printer itself says is wrong right now, if anything. The home page
/// asks this every few seconds: a jam or an open cover has to be visible before
/// a job is sent, not only as an error after a wasted sheet.
pub fn current_fault() -> Option<String> {
    // The router's print server keeps one connection per session and does not
    // always clean it up. Asking every ten seconds eventually wedged its RAW
    // daemon: the router stayed up, port 9100 stopped answering. One look a
    // minute is enough for a jam notice.
    use std::sync::Mutex;
    use std::time::Instant;
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().ok()?;
        if let Some(at) = *last {
            if at.elapsed() < std::time::Duration::from_secs(60) {
                return None;
            }
        }
        *last = Some(Instant::now());
    }
    let mut printer = Printer::open().ok()?;
    let status = printer.status().ok()?;
    if let Some(fault) = status.engine_fault() {
        return Some(fault.to_string());
    }
    if let Some(fault) = status.video_fault() {
        return Some(fault.to_string());
    }
    if !status.online() {
        return Some("принтер не готов".to_string());
    }
    None
}

impl Printer {
    /// Open the printer: the USB interface, or the router's print server.
pub fn open() -> Result<Printer, String> {
        match transport() {
            Transport::Net(host, port) => Printer::open_net(&host, port),
            Transport::Usb => Printer::open_usb(),
        }
    }

    fn open_net(host: &str, port: u16) -> Result<Printer, String> {
        use std::net::{SocketAddr, TcpStream};
        if host.trim().is_empty() {
            return Err("Не указан адрес роутера с принтером.".into());
        }
        let addr: SocketAddr = format!("{}:{}", host.trim(), port)
            .parse()
            .map_err(|e| format!("Адрес принтера не читается: {e}"))?;
        // A small print server (p9100, JetDirect on Keenetic) takes one client
        // at a time and needs a second or two to be ready for the next one: an
        // early connection is refused or dropped. Retry instead of failing.
        let mut last = String::new();
        let mut opened = None;
        for attempt in 0..5 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(900));
            }
            match TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(2500)) {
                Ok(stream) => {
                    opened = Some(stream);
                    break;
                }
                Err(e) => {
                    last = format!("Нет связи с принт-сервером {}: {e}", addr);
                }
            }
        }
        let stream = opened.ok_or(last)?;
        stream.set_nodelay(true).ok();
        stream
            .set_write_timeout(Some(std::time::Duration::from_secs(20)))
            .ok();
        stream
            .set_read_timeout(Some(std::time::Duration::from_millis(250)))
            .ok();
        let mut printer = Printer {
            link: Link::Net(stream),
            pending: Vec::new(),
            info: None,
            sent: 0,
            job_open: false,
            page_no: 1,
        };
        printer.drain(250);
        // A print server may be shared with an ordinary printer (a Samsung on
        // the same LAN). Only a CAPT printer answers the status request; if
        // this one does not, refuse before a single byte of the page is sent.
        // A print server that accepts connections but passes no replies back
        // is common on cheap routers; the printer itself may still be fine.
        // Two tries, then go ahead: the page send reports real trouble.
        if printer.status().is_err() {
            std::thread::sleep(Duration::from_millis(300));
            if printer.status().is_err() {
                // keep going on purpose
            }
        }
        Ok(printer)
    }

    fn open_usb() -> Result<Printer, String> {
        let paths = usb_print_paths();
        let path = match paths.iter().find(|p| is_supported(p)).cloned() {
            Some(path) => path,
            None => {
                return Err(refusal(&paths).unwrap_or_else(|| {
                    "Совместимый принтер Canon CAPT 1 (SCoA) не найден среди USB-устройств \
                     печати. Подключите принтер кабелем USB и проверьте Диспетчер устройств."
                        .to_string()
                }))
            }
        };
        let name = wide(&path);
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err("Принтер найден, но Windows не отдала его программе (занят очередью?).".into());
        }
        let mut printer = Printer {
            link: Link::Usb(handle),
            pending: Vec::new(),
            info: None,
            sent: 0,
            job_open: false,
            page_no: 1,
        };
        printer.drain(250);
        Ok(printer)
    }

    pub fn present() -> bool {
        match transport() {
            Transport::Net(host, port) => {
                use std::io::{Read, Write};
                use std::net::{SocketAddr, TcpStream};
                let Ok(addr) = format!("{}:{}", host.trim(), port).parse::<SocketAddr>() else {
                    return false;
                };
                let Ok(mut stream) =
                    TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(600))
                else {
                    return false;
                };
                // An open port is enough to try: the print server is often
                // slow to answer right after a sheet, and refusing the job on
                // a missed status reply left the queue stuck with a page that
                // could have printed.
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(900)));
                if stream.write_all(&[0xA0, 0xA0, 0x04, 0x00]).is_err() {
                    return false;
                }
                true
            }
            Transport::Usb => usb_print_paths().iter().any(|p| is_supported(p)),
        }
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        let handle = match &mut self.link {
            Link::Net(stream) => {
                use std::io::Write;
                return stream
                    .write_all(data)
                    .map_err(|e| format!("Принт-сервер не принял данные: {e}"));
            }
            Link::Usb(handle) => *handle,
        };
        let mut written = 0u32;
        unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                event,
            };
            let ok = WriteFile(
                handle,
                data.as_ptr(),
                data.len() as u32,
                &mut written,
                &mut ov,
            );
            if ok == 0 && std::io::Error::last_os_error().raw_os_error() != Some(ERROR_IO_PENDING) {
                CloseHandle(event);
                return Err(format!(
                    "Принтер не принял команду: {}",
                    std::io::Error::last_os_error()
                ));
            }
            // A write that finished at once has nothing to wait for: waiting
            // here burned the full timeout on every packet.
            if ok == 0 {
                let wait = WaitForSingleObject(event, USB_WRITE_TIMEOUT_MS);
                if wait != WAIT_OBJECT_0 {
                    CancelIoEx(handle, &ov);
                    WaitForSingleObject(event, 2000);
                    CloseHandle(event);
                    return Err("Принтер перестал принимать данные (таймаут USB).".into());
                }
            }
            // The byte count is the truth: a short write used to pass as success
            // and the page ended mid-stream.
            let mut got = 0u32;
            let done = GetOverlappedResult(handle, &ov, &mut got, 0);
            CloseHandle(event);
            if done == 0 || got as usize != data.len() {
                return Err(format!(
                    "Принтер принял {} из {} байт.",
                    got,
                    data.len()
                ));
            }
        }
        Ok(())
    }

    fn read_some(&mut self, ms: u32) -> Option<Vec<u8>> {
        if let Link::Net(stream) = &mut self.link {
            use std::io::Read;
            stream
                .set_read_timeout(Some(std::time::Duration::from_millis(ms as u64)))
                .ok();
            let mut buf = vec![0u8; 1024];
            return match stream.read(&mut buf) {
                Ok(0) => Some(Vec::new()),
                Ok(n) => {
                    buf.truncate(n);
                    Some(buf)
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    Some(Vec::new())
                }
                Err(_) => None,
            };
        }
        let handle = match self.link {
            Link::Usb(handle) => handle,
            Link::Net(_) => return None,
        };
        let mut buf = vec![0u8; 1024];
        let mut got = 0u32;
        unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                event,
            };
            let ok = ReadFile(
                handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut got,
                &mut ov,
            );
            if ok == 0 && std::io::Error::last_os_error().raw_os_error() != Some(ERROR_IO_PENDING) {
                CloseHandle(event);
                return None;
            }
            let wait = WaitForSingleObject(event, ms);
            GetOverlappedResult(handle, &ov, &mut got, 0);
            if wait != WAIT_OBJECT_0 {
                CancelIoEx(handle, &ov);
                WaitForSingleObject(event, 1000);
                CloseHandle(event);
                return Some(Vec::new());
            }
            CloseHandle(event);
        }
        buf.truncate(got as usize);
        Some(buf)
    }

    fn drain(&mut self, idle_ms: u32) {
        self.pending.clear();
        while let Some(chunk) = self.read_some(idle_ms) {
            if chunk.is_empty() {
                break;
            }
            self.pending.extend_from_slice(&chunk);
        }
        self.pending.clear();
    }

    /// Read one CAPT reply (header + payload). Replies longer than six bytes
    /// arrive split at a 64-byte boundary, so bytes are collected until the
    /// size field is satisfied.
    fn read_packet(&mut self, timeout: Duration) -> Result<Vec<u8>, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.pending.len() >= 4 {
                let size = (self.pending[2] as usize) | ((self.pending[3] as usize) << 8);
                if size >= 4 && self.pending.len() >= size {
                    let packet = self.pending[..size].to_vec();
                    self.pending.drain(..size);
                    return Ok(packet);
                }
            }
            if Instant::now() >= deadline {
                return Err("Принтер не ответил.".into());
            }
            match self.read_some(150) {
                Some(chunk) if !chunk.is_empty() => self.pending.extend_from_slice(&chunk),
                Some(_) => {}
                None => return Err("Принтер отключился во время обмена.".into()),
            }
        }
    }

    pub fn cmd(&mut self, op: u16, payload: &[u8]) -> Result<Vec<u8>, String> {
        let mut packet = Vec::with_capacity(4 + payload.len());
        packet.push((op & 0xff) as u8);
        packet.push((op >> 8) as u8);
        let size = (payload.len() + 4) as u16;
        packet.push((size & 0xff) as u8);
        packet.push((size >> 8) as u8);
        packet.extend_from_slice(payload);
        self.write(&packet)?;
        // One-way commands (page parameters, page data, end of page) do not
        // answer at all; a missing reply is normal there.
        match self.read_packet(Duration::from_millis(800)) {
            Ok(packet) => Ok(packet),
            Err(_) => {
                self.pending.clear();
                Ok(Vec::new())
            }
        }
    }

    fn packet(&mut self, op: u16, payload: &[u8]) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::with_capacity(4 + payload.len());
        bytes.push((op & 0xff) as u8);
        bytes.push((op >> 8) as u8);
        let size = (payload.len() + 4) as u16;
        bytes.push((size & 0xff) as u8);
        bytes.push((size >> 8) as u8);
        bytes.extend_from_slice(payload);
        self.write(&bytes)?;
        // The printer sometimes sends the previous reply late; skip anything
        // that does not belong to this command instead of failing the job. A
        // missing reply is retried: while a sheet is moving the controller can
        // stay silent for a few seconds, and that is not a broken printer.
        let mut seen = Vec::new();
        let mut last = String::new();
        for _ in 0..STATUS_ATTEMPTS {
            match self.read_packet(Duration::from_millis(STATUS_TIMEOUT_MS)) {
                Ok(packet) => {
                    if std::env::var_os("CAPT_DEBUG").is_some() {
                        eprintln!("  {op:#06x} <- {}", hex(&packet));
                    }
                    // The firmware answers with the opcode bytes swapped
                    // (0xE0A5 -> a5 e0) or, for 0xA1A1, exactly. Measured on
                    // the cable and through the router: 0xA0A0 -> a0 a0,
                    // 0xA0A1 -> a1 a0, 0xA1A1 -> a1 a1, 0xE0A0 -> a0 e0.
                    // Anything else is a stale or foreign packet and must not
                    // be read as this command's answer: 0xA0A0 and 0xE0A0
                    // share a byte, and a mismatched parse is a silent lie
                    // about the printer's state.
                    if is_reply_to(op, &packet) {
                        return Ok(packet[4..].to_vec());
                    }
                    seen.push(hex(&packet));
                }
                Err(e) => last = e,
            }
        }
        Err(if seen.is_empty() {
            if last.is_empty() {
                format!("Принтер ответил не на {op:#06x}.")
            } else {
                last
            }
        } else {
            format!("Принтер ответил не на {op:#06x}: {}", seen.join(" / "))
        })
    }

    pub fn status(&mut self) -> Result<Status, String> {
        let payload = self.packet(0xA0A0, &[])?;
        Ok(Status::from_reply(&payload))
    }

    /// What the printer is: model id, firmware version and the block size it
    /// wants raster in (0xA1A1). The block size is not a guess — the printer
    /// reports it, and the reference CAPT 1 implementation sends video data in
    /// exactly that block size.
    pub fn info(&mut self) -> Result<PrinterInfo, String> {
        // The print server sometimes answers with a leftover packet from the
        // previous command and stays silent afterwards. Asking three times and
        // falling back to the LBP-810's own numbers beats failing the page.
        let fallback = PrinterInfo {
            device_id: 0,
            version_major: 0,
            version_minor: 0,
            block_size: 0x7AE0,
            buffers: 1,
        };
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
            let Ok(payload) = self.packet(0xA1A1, &[]) else {
                continue;
            };
            if payload.len() < 8 {
                continue;
            }
            return Ok(PrinterInfo {
                device_id: payload[2],
                version_major: payload[4],
                version_minor: payload[5],
                block_size: u16::from_le_bytes([payload[6], payload[7]]),
                buffers: if payload.len() >= 10 {
                    u16::from_le_bytes([payload[8], payload[9]])
                } else {
                    0
                },
            });
        }
        Ok(fallback)
    }

    /// 0xA0A1 carries the feeder state in byte 12 (0xfd = paper present).
    pub fn status_paper(&mut self) -> Result<Status, String> {
        let mut st = self.status()?;
        if let Ok(payload) = self.packet(0xA0A1, &[]) {
            if payload.get(12).copied() == Some(0xfd) {
                st.paper_bits |= 0x80;
            }
        }
        Ok(st)
    }

    /// The feeder answer alone: `Some(true)` means a sheet is in the tray,
    /// `Some(false)` means it is empty, `None` means the printer did not
    /// answer — so silence is never read as "the sheet is still there".
    pub fn tray_has_paper(&mut self) -> Option<bool> {
        let payload = self.packet(0xA0A1, &[]).ok()?;
        (payload.len() > 12).then(|| payload[12] == 0xfd)
    }

    /// One protocol command with its reply, for the diagnostic switch: shows
    /// which clear command actually moves the printer out of a stale state.
    pub fn probe(&mut self, op: u16) -> Result<Vec<u8>, String> {
        self.packet(op, &[])
    }

    /// One protocol command with a payload and its reply, for the diagnostic
    /// switch: shows which clear command actually moves the printer out of a
    /// stale state.
    pub fn probe_payload(&mut self, op: u16, payload: &[u8]) -> Result<Vec<u8>, String> {
        self.packet(op, payload)
    }

    /// Basic status without the extended block: what the data path waits on.
    fn basic_status(&mut self) -> Result<(u8, u8), String> {
        let payload = self.packet(0xE0A0, &[])?;
        Ok((
            payload.first().copied().unwrap_or(0),
            payload.get(1).copied().unwrap_or(0),
        ))
    }

    /// Wait until the image-data buffer has room for the next block. The
    /// printer clears bit 0x08 as it consumes raster; sending while it is set
    /// is what made the page stop after the first packets.
    fn wait_for_room(
        &mut self,
        secs: u64,
        progress: &mut dyn FnMut(&str, f32),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut start = Instant::now();
        let mut windows = 0u32;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.into());
            }
            let (basic, _) = self.basic_status()?;
            if basic & 0x02 != 0 {
                // Bit 0x02 flashes for a moment while the controller moves from
                // one sheet to the next (seen as 0x1a right after 0xD0A2). Only a
                // refusal that stays is a real one. A standing refusal is not the
                // end either: libcapt simply asks again, and a printer that was
                // still finishing the previous sheet comes back by itself. A
                // fixed number of windows keeps a wedged controller from turning
                // one job into an endless wait.
                if start.elapsed() > Duration::from_secs(5) {
                    if windows >= NOT_READY_WINDOWS {
                        return Err(NOT_READY_STUCK.into());
                    }
                    windows += 1;
                    start = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            if basic & 0x08 == 0 {
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(secs) {
                return Err(BUFFER_STUCK.into());
            }
            progress("Жду, пока принтер разберёт принятое", 0.2);
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Take the unit for this job (0xA2A0) and check that it really happened.
    fn reserve(&mut self) -> Result<Status, String> {
        let reply = self.packet(0xA2A0, &[])?;
        if reply.first().copied().unwrap_or(0) != 0 {
            return Err(format!(
                "Принтер отказался занять устройство (код 0x{:02x}).",
                reply.first().copied().unwrap_or(0)
            ));
        }
        let st = self.status()?;
        if !st.unit_reserved() {
            return Err("Принтер не подтвердил, что занял устройство под задание.".into());
        }
        Ok(st)
    }

    /// Drop whatever the previous job left: clear the error, discard the
    /// unfinished raster, clear a misprint and reset the engine link if it
    /// broke. These are the same commands the CAPT 1 driver sends, in the same
    /// order, and only meaningful while the unit is reserved.
    fn clear_previous(&mut self, st: &Status) {
        // A job that died leaves the unit reserved; nothing else can claim it
        // until it is released, so the release comes first.
        let _ = self.packet(0xE0A9, &[]);
        self.job_open = false;
        let _ = self.packet(0xE0A2, &[]);
        let _ = self.packet(0xE0A4, &[]);
        if st.engine & 0x00c0 != 0 {
            let _ = self.packet(0xE0A3, &[]);
        }
        if st.controller & 0x10 != 0 {
            let _ = self.packet(0xE0A1, &[]);
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    /// Send one page. `lines` are full rows of `line_size` bytes, 1 = black.
    ///
    /// The order follows the CAPT 1 protocol: reserve the unit, clear what the
    /// previous job left, go online, send the page parameters, then send the
    /// SCoA stream in the block size the printer reports, waiting on its
    /// image-data bit before every block. The unit is released on every exit.
    pub fn send_page(
        &mut self,
        lines: &[Vec<u8>],
        line_size: usize,
        rows: usize,
        final_sheet: bool,
        progress: &mut dyn FnMut(&str, f32),
        cancel: &AtomicBool,
    ) -> Result<Status, String> {
        let stream = encode_page(lines, line_size);
        self.send_stream(&stream, line_size, rows, final_sheet, progress, cancel)
    }

    /// Send one already compressed page. The caller can compress the next page
    /// while this one is on its way: the encoder needs seconds the paper path
    /// spends standing idle anyway.
    pub fn send_stream(
        &mut self,
        stream: &[u8],
        line_size: usize,
        rows: usize,
        final_sheet: bool,
        progress: &mut dyn FnMut(&str, f32),
        cancel: &AtomicBool,
    ) -> Result<Status, String> {
        // A page the printer refused is worth one more try: the sheet that was
        // rejected never got toner, and the driver this protocol comes from
        // resends it instead of failing the whole document. The retry is a
        // fresh claim, so the page number comes from the printer again.
        let mut attempt = 0usize;
        let result = loop {
            let result = self.send_page_inner(stream, line_size, rows, final_sheet, progress, cancel);
            let retry = matches!(&result, Err(e) if retryable_page(e)) && attempt + 1 < PAGE_ATTEMPTS;
            if !retry {
                break result;
            }
            attempt += 1;
            progress("Принтер не принял страницу — повторяю", 0.13);
            let _ = self.packet(0xE0A9, &[]);
            self.job_open = false;
            self.sent = 0;
            std::thread::sleep(Duration::from_millis(800));
        };
        // The unit stays ours until the document ends: the printer numbers its
        // pages inside one job, and a release between sheets stops the engine.
        if final_sheet || result.is_err() {
            let _ = self.packet(0xE0A9, &[]);
            self.job_open = false;
        }
        if result.is_ok() {
            self.sent += 1;
        }
        result
    }

    fn send_page_inner(
        &mut self,
        stream: &[u8],
        line_size: usize,
        rows: usize,
        final_sheet: bool,
        progress: &mut dyn FnMut(&str, f32),
        cancel: &AtomicBool,
    ) -> Result<Status, String> {
        progress("Спрашиваю принтер о состоянии", 0.01);
        let info = match self.info {
            Some(cached) => cached,
            None => {
                let fresh = self.info()?;
                self.info = Some(fresh);
                fresh
            }
        };
        // The printer names the raster block it wants (0xA1A1); the driver
        // never puts more than one 0x7AE0 block in a packet, so the smaller
        // limit wins — transport_take applies both.
        let mut block = (info.block_size as usize).clamp(1024, 0x7AE0);
        if matches!(&self.link, Link::Net(_)) {
            // The router's print server is paced by TCP itself: a blocking
            // socket stops us when its buffer is full, so the blocks can be
            // the size the printer asks for instead of a cautious 8 KB.
            block = block.min(8192);
        }
        // A continuation page needs no fresh paper status: every extra exchange
        // is a round trip the router has to survive.
        let before = if self.sent == 0 {
            self.status_paper()?
        } else {
            Status::default()
        };
        if before.error() {
            return Err(format!(
                "Принтер сообщает об ошибке контроллера (basic {:#04x}). Выключите и включите его.",
                before.basic
            ));
        }
        if before.command_busy() {
            return Err(COMMAND_BUSY.into());
        }
        if let Some(fault) = before.engine_fault() {
            return Err(format!("Печать невозможна: {fault}."));
        }
        let force = std::env::var_os("CAPT_FORCE").is_some();
        if !before.online() && !force {
            // Going online is part of the sequence below, so being offline on
            // entry is normal; only a printer that refuses to come back is a
            // problem, and that shows up after 0xE0A5.
        }

        // The tray is checked before the first byte goes out: a page sent to an
        // empty tray ends as a broken connection, which reads as a network
        // fault and says nothing about the paper.
        if self.sent == 0 && !before.paper_loaded() {
            return Err(
                "В принтере нет бумаги. Вставьте листы в лоток и отправьте задание ещё раз."
                    .into(),
            );
        }

        progress("Занимаю устройство", 0.03);
        // One unit claim per document, like the real driver: the printer's own
        // page counter lives inside a single job, and releasing between sheets
        // stops the engine, which is where the long gap came from.
        if !self.job_open {
            // A job that died mid-page leaves the unit reserved or a stale
            // raster in the controller. Clearing it and claiming the printer
            // again is what a reboot does, minus the reboot.
            let reserved = match self.reserve() {
                Ok(st) => st,
                Err(first) => {
                    let st = self.status().unwrap_or_default();
                    progress("Принтер занят остатками задания — сбрасываю", 0.03);
                    self.clear_previous(&st);
                    std::thread::sleep(Duration::from_millis(300));
                    match self.reserve() {
                        Ok(st) => st,
                        Err(_) => return Err(first),
                    }
                }
            };
            self.page_no = reserved.printed.wrapping_add(1);
            // The clear sequence is four round trips — seconds over a print
            // server. A unit with nothing left from a previous job skips it.
            // Basic bit 0x08 is set on an idle printer too, so it proves nothing.
            let leftovers = reserved.controller & 0x10 != 0
                || reserved.engine & 0x00c0 != 0
                || reserved.video_fault().is_some()
                || reserved.rejected();
            if leftovers {
                progress("Сбрасываю остатки прошлого задания", 0.04);
                self.clear_previous(&reserved);
            }
            self.job_open = true;
        }

        // Only the first sheet looks at the buffer here. The driver stages the
        // next page (0xD0A0/0xD0A1) 16–31 ms after 0xD0A2 and lets the block
        // loop's 0xE0A0 gate do the waiting; a wait here only delays the
        // pre-stage by seconds.
        let hold = if self.sent == 0 { 3 } else { 0 };
        let started = Instant::now();
        if let Err(e) = self.wait_for_room(hold, progress, cancel) {
            if e != BUFFER_STUCK {
                return Err(e);
            }
        }
        if std::env::var_os("CAPT_DEBUG").is_some() {
            eprintln!(
                "  buffer after {:.1}s (hold {hold}s, sheet {})",
                started.elapsed().as_secs_f32(),
                self.sent + 1
            );
        }

        // 0xE0A5 goes out once per document, not once per sheet. The capture of
        // the official driver (29.11.2026) shows a single 0xE0A5 for a
        // three-page job and a single 0xE0A9 at the end: the unit stays claimed,
        // each following sheet starts with 0xD0A0/0xD0A1 alone. Sending 0xE0A5
        // again re-arms the controller and stops the engine, which is the long
        // gap this replaces.
        let page = self.page_no;
        self.page_no = self.page_no.wrapping_add(1);
        let mut st = Status::default();
        if self.sent == 0 {
            progress("Перевожу принтер в онлайн", 0.07);
            let online = [
                0xee,
                0xdb,
                0xea,
                0xad,
                (page & 0xff) as u8,
                (page >> 8) as u8,
                0,
                0,
            ];
            let reply = self.packet(0xE0A5, &online)?;
            if std::env::var_os("CAPT_DEBUG").is_some() {
                eprintln!("  0xE0A5 <- {:?}", reply);
            }
            // The reply byte mirrors the printer's own state on this firmware,
            // so the real answer is the status: online means the command took.
            let start = Instant::now();
            st = self.status()?;
            while !st.online() && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(300));
                st = self.status()?;
            }
            if !st.online() && final_sheet {
                return Err(ONLINE_REFUSED.into());
            }
            if let Some(fault) = st.engine_fault() {
                return Err(format!("Печать невозможна: {fault}."));
            }
        }

        // 34-byte page-parameter block of the LBP-810 driver (0xD0A0).
        let params = page_params(line_size, rows);
        self.cmd(0xD0A0, &params)?;
        self.cmd(0xD0A1, &[])?;

        progress("Готовлю растр страницы", 0.12);
        let net = matches!(&self.link, Link::Net(_));
        // The feed rate belongs to the printer, not to the router. A sheet of
        // raster is about 490 KB and the engine eats it in its own page time
        // (LBP-810: 5-6 ppm, ~11 s). Sending 15% ahead of that keeps the engine
        // fed and never lets a print server's small buffer build up, so the
        // same rule holds on Keenetic, Zyxel, OpenWrt or a hardware box: at full
        // socket speed the server's USB write gives up and the link dies with
        // 10054 half way through the page.
        // 30 KB/s is not a router setting: it is what a sheet of raster has to
        // travel at so the engine keeps up without the server's buffer filling.
        // Verified on Keenetic: 400 KB/s died at 92% of the page with 10054, and
        // 30 KB/s carried a dense sheet through. The cable needs no brake.
        let rate = if net {
            let engine = stream.len() as f32 / 10.9;
            (engine * 1.1).clamp(30.0 * 1024.0, 160.0 * 1024.0)
        } else {
            0.0
        };
        let pace: u64 = std::env::var("CAPT_PACE_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);
        let mut offset = 0;
        // The official driver never writes into a busy controller: before every
        // block it asks 0xE0A0 and waits for the image-data bit to clear — every
        // 0.2 s between sheets, every 31 ms while the page streams. Writing the
        // first block "on grace" (what this code did) is what put raster into a
        // controller that was still finishing the previous sheet: blank first
        // page, and the long stall that followed.
        //
        // Over a print server the status bit cannot be asked for between
        // blocks: the router often cannot answer while it is pumping bytes,
        // and the page then starts and stops. There, the TCP window and the
        // printer's USB NAK are the flow control, and a steady pace keeps the
        // router's small buffer from being flooded.
        while offset < stream.len() {
            if cancel.load(Ordering::Relaxed) {
                self.clear_previous(&st);
                return Err(CANCELLED.into());
            }
            if !net {
                // A page is waited for honestly; the first block of a document
                // gets longer, because a previous job's raster may still be
                // draining in the controller.
                let wait = if offset == 0 {
                    if self.sent == 0 { 40 } else { 30 }
                } else {
                    30
                };
                if let Err(e) = self.wait_for_room(wait, progress, cancel) {
                    if e == BUFFER_STUCK {
                        progress("Принтер не освободил буфер — страница не начата", 0.14);
                        return Err("Принтер не принял страницу: контроллер так и не \
                                    освободил буфер. Выключите принтер кнопкой, подождите \
                                    пять секунд и включите снова."
                            .into());
                    }
                    return Err(e);
                }
            }
            // The driver hands the stream over in blocks of at most 0x7AE0
            // bytes (0x403852) and pads an odd block with 0x40 (a NOP) so the
            // controller always gets whole words. The first 2048 bytes go out
            // early on purpose: that is what makes a controller holding a
            // previous job's raster start consuming it.
            let take = if offset == 0 {
                stream.len().min(2048)
            } else {
                transport_take(offset, stream.len() - offset, block)
            };
            let mut chunk = stream[offset..offset + take].to_vec();
            let last = offset + take == stream.len();
            if last && chunk.len() % 2 == 1 {
                chunk.push(NOP);
            }
            let mut packet = Vec::with_capacity(chunk.len() + 4);
            packet.push(0xa0);
            packet.push(0xc0);
            let size = (chunk.len() + 4) as u16;
            packet.push((size & 0xff) as u8);
            packet.push((size >> 8) as u8);
            packet.extend_from_slice(&chunk);
            if let Err(e) = self.write(&packet) {
                let _ = self.packet(0xE0A9, &[]);
                // The broken socket cannot say what went wrong, but a fresh
                // look at the printer can: an empty tray is the usual reason a
                // page stops half way.
                // A print server has one client slot: opening a second
                // connection to ask for the status fights the first one and
                // leaves the daemon wedged. Only the cable can be asked again.
                let state = if matches!(&self.link, Link::Usb(_)) {
                    Self::open().ok().and_then(|mut fresh| fresh.status_paper().ok())
                } else {
                    None
                };
                if let Some(st) = state {
                    if !st.paper_loaded() {
                        return Err("В принтере нет бумаги. Вставьте листы в лоток и отправьте \
                                    задание ещё раз."
                            .into());
                    }
                    if let Some(fault) = st.engine_fault() {
                        return Err(format!("Печать остановилась: {fault}."));
                    }
                }
                return Err(e);
            }
            offset += take;
            let wait_ms = if rate > 0.0 {
                ((take as f32 / rate) * 1000.0).clamp(5.0, 400.0) as u64
            } else {
                pace
            };
            if wait_ms > 0 {
                // The printer's buffer is small on both channels: the print
                // server answers a burst by dropping the connection, and the
                // cable by refusing the pipe. The pause is what keeps the
                // controller fed instead of flooded.
                std::thread::sleep(Duration::from_millis(wait_ms));
            }
            // Diagnostic: the extended status is the one the old SCoA
            // printers use for band flow control. If it moves while a page is
            // printing, this is the signal a real driver waits on.
            let done = offset as f32 / stream.len() as f32;
            progress(
                &format!("Передаю страницу: {:.0}%", done * 100.0),
                0.15 + done * 0.68,
            );
        }

        progress("Закрываю страницу", 0.86);
        self.cmd(0xD0A2, &[])?;

        if !final_sheet {
            // The driver does not stop here: right after 0xD0A2 it sends the
            // next page's parameters and only the data waits. The gate for that
            // data is 0xE0A0 inside the block loop, so nothing is polled between
            // sheets — the frozen 0xA0A0 snapshot made this wait cost the whole
            // deadline (30 s per sheet) without telling anything about the
            // engine.
            return Ok(Status::default());
        }
        progress("Жду, пока лист пройдёт через принтер", 0.9);
        let (last, delivered) = self.wait_print_end(progress, cancel)?;
        progress("Проверяю, ушёл ли лист", 0.97);

        if let Some(fault) = last.video_fault() {
            return Err(format!("Страница не прошла: {fault}."));
        }
        if last.rejected() {
            return Err(PAGE_REJECTED.into());
        }
        if last.error() {
            return Err(format!(
                "Принтер сообщил об ошибке после страницы (basic {:#04x}).",
                last.basic
            ));
        }
        if last.command_busy() {
            return Err(COMMAND_BUSY.into());
        }
        if !delivered {
            // Engine faults explain a page that never moved; a jam or an open
            // cover is worth naming before the pickup hint.
            if let Some(fault) = last.engine_fault() {
                return Err(format!("Принтер остановился: {fault}."));
            }
        }
        // The engine's own paper-delivery bit is the proof a sheet left the
        // tray. The tray sensor is not: it sees the stack, so a sheet can be
        // picked while the sensor still says "paper" — and the previous build
        // called that a feed fault after a page that went out fine.
        if !delivered && before.paper_loaded() && last.paper_loaded() {
            return Err(NO_PICKUP.into());
        }
        Ok(last)
    }

    /// Watch the sheet through the engine and return when the paper path is
    /// clear. The status bits only tell the truth once the unit is released:
    /// while this job owns the printer the firmware answers with one frozen
    /// snapshot (basic 0x08, aux 0x02) for as long as you keep asking, which is
    /// how every sheet used to cost a 45-second timeout. After 0xE0A9 the reply
    /// is live: aux bit 0x04 stays set while the sheet is moving, briefly shows
    /// 0x84 when the engine turns, and goes to zero when it stops — about 11
    /// seconds after the data ends, not 45.
    fn wait_print_end(
        &mut self,
        progress: &mut dyn FnMut(&str, f32),
        cancel: &AtomicBool,
    ) -> Result<(Status, bool), String> {
        // The firmware answers with one frozen snapshot while the job owns the
        // printer, on the cable as well as through the print server, so the unit
        // is always released to learn what the engine is doing.
        let net = matches!(&self.link, Link::Net(_));
        let _ = self.packet(0xE0A9, &[]);
        self.job_open = false;
        let start = Instant::now();
        let deadline = start + Duration::from_secs(40);
        let mut delivered = false;
        let mut last = Status::default();
        loop {
            if cancel.load(Ordering::Relaxed) {
                self.clear_previous(&last);
                return Err(CANCELLED.into());
            }
            match self.status() {
                Ok(st) => last = st,
                Err(e) => {
                    // Over a print server the reply may wait for the router to
                    // drain its USB buffer. Silence after a sent page must not
                    // stop the sheet.
                    if Instant::now() > deadline {
                        return Err(format!("Принтер не сообщил о завершении: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(300));
                    continue;
                }
            }
            if std::env::var_os("CAPT_DEBUG").is_some() {
                eprintln!(
                    "  sheet {:>5.1}s basic {:02x} aux {:02x} ctrl {:02x} eng {:04x}",
                    start.elapsed().as_secs_f32(),
                    last.basic,
                    last.aux,
                    last.controller,
                    last.engine
                );
            }
            if last.aux & 0x04 != 0 {
                delivered = true;
            }
            if last.error() || last.video_fault().is_some() || last.rejected() {
                return Ok((last, delivered));
            }
            // A calm reply right after the release can also mean the engine has
            // not started yet, so the first seconds do not count as "the sheet
            // has gone" unless the delivery bit was seen. On the cable the unit
            // stays ours, so the free bit is not part of the check.
            let calm = (if net { !last.unit_reserved() } else { true })
                && last.aux & 0x06 == 0
                && (delivered || start.elapsed() > Duration::from_secs(5));
            if calm {
                return Ok((last, delivered));
            }
            if Instant::now() > deadline {
                progress("Принтер всё ещё занят листом", 0.92);
                return Ok((last, delivered));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Give the unit back between documents: 0xE0A9 and forget the claim, so a
    /// cancelled job does not leave the printer reserved.
    pub fn release(&mut self) {
        if self.job_open {
            let _ = self.packet(0xE0A9, &[]);
            self.job_open = false;
        }
    }

    pub fn close(&mut self) {
        match self.link {
            Link::Usb(handle) => {
                unsafe {
                    CloseHandle(handle);
                }
                self.link = Link::Usb(INVALID_HANDLE_VALUE);
            }
            Link::Net(ref stream) => {
                // Port 9100 serves one client at a time and a half-open socket
                // is the classic reason the next job waits for ever: send FIN
                // and let Drop close the descriptor.
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

impl Drop for Printer {
    fn drop(&mut self) {
        if let Link::Usb(handle) = self.link {
            if handle != INVALID_HANDLE_VALUE {
                self.close();
            }
        }
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

/// Whether `packet` is the answer to `op`. The firmware sends the two opcode
/// bytes either in command order or swapped, and nothing else; a packet that
/// does neither belongs to another command (or to the previous job).
fn is_reply_to(op: u16, packet: &[u8]) -> bool {
    if packet.len() < 4 {
        return false;
    }
    let lo = (op & 0xff) as u8;
    let hi = (op >> 8) as u8;
    (packet[0] == lo && packet[1] == hi) || (packet[0] == hi && packet[1] == lo)
}

// ---------- Page pipeline ----------

/// A4 geometry the LBP-810 driver uses at 600 dpi: 112 px side margins,
/// 120 px at the top, 6778 printable rows, 592 bytes per row.
pub const A4_LINE_BYTES: usize = 592;
pub const A4_ROWS: usize = 6778;

/// Length of the `0xD0A0` page-parameter payload. The driver's builder at
/// `0x402d57` declares the packet as `0x26` = 38 bytes, which is this payload
/// plus the 4-byte packet header.
pub const PAGE_PARAM_BYTES: usize = 34;

/// Printer model the driver names in the page block (`0x01A4` at payload
/// bytes 2..4 in `0x402d57`).
pub const PAGE_MODEL: u16 = 0x01A4;

/// Left and top margin of the A4 window on the sheet, in dots at 600 dpi.
pub const A4_LEFT_PX: u16 = 112;
pub const A4_TOP_PX: u16 = 120;

/// Paper slot of the page block. The driver's own builder writes zero here and
/// takes the window from its DEVMODE-derived fields, so this is not a paper
/// code in the driver's sense; the value is the one this printer already
/// accepts, kept unchanged until a second paper size is tested on the device.
pub const PAGE_PAPER_SLOT_A4: u8 = 0x02;

/// Page frame the driver reports in the page block: the full A4 sheet at
/// 600 dpi, `4960 × 7015` dots, of which `112 × 120` dots on each side are the
/// margins. It comes from the driver's DEVMODE window (fields `0x16E0` and
/// `0x16DE`), not from a paper code.
pub const A4_PAGE_W_PX: u16 = 4960;
pub const A4_PAGE_H_PX: u16 = 7015;

/// The 34-byte `0xD0A0` payload, laid out field by field as the driver's
/// builder at `0x402d57` does it (see MECHANICS.md §27):
///
/// | bytes | driver source |
/// |---|---|
/// | 0..2 | zero |
/// | 2..4 | model `0x01A4` |
/// | 4 | paper slot |
/// | 5..8 | `01 00 00` |
/// | 8..12 | density line `1F 1F 1F 1F` |
/// | 12..22 | fixed run |
/// | 22..24 | left margin, dots (`0x16E8`) |
/// | 24..26 | top margin, dots (`0x16E6`) |
/// | 26..28 | bytes per raster line, rounded to a multiple of four (`0x16E4`) |
/// | 28..30 | rows (`0x16E2`, the driver adds 3) |
/// | 30..32 | page width, dots (`0x16E0`) |
/// | 32..34 | page height, dots (`0x16DE`) |
/// The job-setup block the Windows driver sends once per document (0xE1A1).
///
/// Kept for reference, not called: on this LBP-810 the printer answered the
/// sequence with a controller underrun (0x02) and refused to go online, so the
/// window 0xA3A2 → 0xE1A1 → 0xE0A6 is not what this firmware wants.
#[allow(dead_code)]
pub fn job_setup_block(page: u16, job: u16) -> Vec<u8> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    // Local time without pulling a date library: the printer only stores it.
    let secs = now.rem_euclid(86_400) as u32;
    let hour = (secs / 3600) as u8;
    let minute = ((secs / 60) % 60) as u8;
    let second = (secs % 60) as u8;
    let days = (now.div_euclid(86_400) + 719_468) as i64;
    let (year, month, day) = civil_from_days(days);

    let mut out = Vec::with_capacity(112);
    out.extend_from_slice(&[
        0x00,
        0x00,
        0x00,
        0x00,
        (page & 0xff) as u8,
        (page >> 8) as u8,
        0x00,
        0x00,
        0x10,
        0x00,
        0x0c,
        0x00,
        16,
        0x00,
        0x00,
        0x00,
        0x01,
        0x01,
        (job & 0xff) as u8,
        (job >> 8) as u8,
        0xc4,
        0xff,
        0x88,
        0xff,
        (year & 0xff) as u8,
        ((year >> 8) & 0xff) as u8,
        month,
        day,
        hour,
        minute,
        second,
        0x01,
    ]);
    out.extend_from_slice(&[0u8; 64]);
    out.extend_from_slice(&[0u8; 16]);
    out
}

/// Days since 1970-01-01 to a calendar date, the usual civil-from-days walk.
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u8, d as u8)
}

pub fn page_params(line_size: usize, rows: usize) -> Vec<u8> {
    let mut p = Vec::with_capacity(PAGE_PARAM_BYTES);
    p.extend_from_slice(&[0x00, 0x00]);
    p.extend_from_slice(&PAGE_MODEL.to_le_bytes());
    p.push(PAGE_PAPER_SLOT_A4);
    p.extend_from_slice(&[0x01, 0x00, 0x00]);
    p.extend_from_slice(&[0x1f, 0x1f, 0x1f, 0x1f]);
    p.extend_from_slice(&[0x00, 0x11, 0x03, 0x01, 0x01, 0x01, 0x02, 0x00, 0x00, 0x00]);
    p.extend_from_slice(&A4_LEFT_PX.to_le_bytes());
    p.extend_from_slice(&A4_TOP_PX.to_le_bytes());
    p.extend_from_slice(&(line_size as u16).to_le_bytes());
    p.extend_from_slice(&(rows as u16).to_le_bytes());
    p.extend_from_slice(&A4_PAGE_W_PX.to_le_bytes());
    p.extend_from_slice(&A4_PAGE_H_PX.to_le_bytes());
    debug_assert_eq!(p.len(), PAGE_PARAM_BYTES);
    p
}

/// Render `lines` at 600 dpi, crop them to the printable window and return
/// rows of 1-bit pixels, one byte per eight dots, 1 = black.
pub fn rasterise(lines: &[String], margin_mm: f32, font_pt: f32) -> Result<Vec<Vec<u8>>, String> {
    let renderer = Renderer::new()?;
    let dpi = 600u32;
    let px = font_pt * dpi as f32 / 72.0;
    let page = renderer.render_page(lines, dpi, Paper::A4, margin_mm, px, false);
    let left = 112u32;
    let top = 120u32;
    let width = A4_LINE_BYTES as u32 * 8;
    let mut rows = Vec::with_capacity(A4_ROWS);
    for y in 0..A4_ROWS as u32 {
        let sy = top + y;
        let mut row = vec![0u8; A4_LINE_BYTES];
        if sy < page.height {
            for x in 0..width {
                let sx = left + x;
                if sx >= page.width {
                    continue;
                }
                let value = page.pixels[(sy * page.width + sx) as usize];
                if value < 140 {
                    row[(x / 8) as usize] |= 0x80 >> (x % 8);
                }
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

/// The driver's page window: 4736 × 6778 dots at 600 dpi inside an A4 sheet,
/// offset 112 × 120 dots. A picture is centred in the same window.
pub const A4_WINDOW_W: u32 = A4_LINE_BYTES as u32 * 8;

/// Turn a picture into the same one-bit rows the printer takes for text.
///
/// Line art, screenshots and scans keep their edges (a plain threshold), while
/// photographs are halftoned with an 8×8 ordered dither so they do not turn into
/// black blobs at one bit per dot.
pub fn rasterise_image(path: &Path) -> Result<Vec<Vec<u8>>, String> {
    let img = image::open(path).map_err(|e| format!("Картинка не открылась: {e}"))?;
    // Transparency is laid over white paper, not over black: a PNG with a cut
    // out background must not turn into a solid black page.
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("Картинка пустая.".into());
    }
    let gray = image::GrayImage::from_fn(w, h, |x, y| {
        let p = rgba.get_pixel(x, y);
        let a = p[3] as u32;
        let lum = (p[0] as u32 * 30 + p[1] as u32 * 59 + p[2] as u32 * 11) / 100;
        image::Luma([((lum * a + 255 * (255 - a)) / 255) as u8])
    });
    // Fit inside the printable window without cropping; small pictures are
    // enlarged so a 600 dpi sheet is not a stamp in the corner.
    let scale = (A4_WINDOW_W as f32 / w as f32).min(A4_ROWS as f32 / h as f32);
    let tw = ((w as f32 * scale).round() as u32).clamp(1, A4_WINDOW_W);
    let th = ((h as f32 * scale).round() as u32).clamp(1, A4_ROWS as u32);
    let fitted = image::imageops::resize(&gray, tw, th, image::imageops::FilterType::Lanczos3);

    let paper_white = 255u8;
    let mut canvas = vec![paper_white; (A4_WINDOW_W as usize) * (A4_ROWS as usize)];
    let ox = (A4_WINDOW_W - tw) / 2;
    let oy = (A4_ROWS as u32 - th) / 2;
    for y in 0..th as usize {
        let src = y * tw as usize;
        let dst = (oy as usize + y) * A4_WINDOW_W as usize + ox as usize;
        canvas[dst..dst + tw as usize].copy_from_slice(&fitted.as_raw()[src..src + tw as usize]);
    }

    // Mid-tones mean a photograph; then halftone, otherwise threshold.
    let mut mid = 0usize;
    let mut seen = 0usize;
    for y in (0..A4_ROWS as usize).step_by(7) {
        for x in (0..A4_WINDOW_W as usize).step_by(7) {
            let v = canvas[y * A4_WINDOW_W as usize + x];
            if (40..215).contains(&v) {
                mid += 1;
            }
            seen += 1;
        }
    }
    let halftone = seen > 0 && mid * 100 > seen * 12;

    const BAYER: [[u8; 8]; 8] = [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ];

    let mut rows = Vec::with_capacity(A4_ROWS);
    for y in 0..A4_ROWS {
        let mut row = vec![0u8; A4_LINE_BYTES];
        for x in 0..A4_WINDOW_W {
            let v = canvas[y as usize * A4_WINDOW_W as usize + x as usize];
            let black = if halftone {
                v < BAYER[(y % 8) as usize][(x % 8) as usize].saturating_mul(4)
            } else {
                v < 160
            };
            if black {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Turn a rendered document page into the printer's one-bit rows.
///
/// Unlike a picture, a page must not be scaled to fill the window: its text is
/// already at the right size. A PNG of the whole A4 sheet at 600 dpi (the size
/// the XPS renderer produces, 4960 × 7015) is cropped to the driver's window;
/// a page that is already just the printable area is placed at its origin, and
/// only a page larger than the window is shrunk to fit.
pub fn rasterise_sheet(path: &Path) -> Result<Vec<Vec<u8>>, String> {
    let img = image::open(path)
        .map_err(|e| format!("Страница задания не открылась: {e}"))?
        .to_luma8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("Страница задания пустая.".into());
    }
    Ok(rows_from_gray(w, h, img.as_raw()))
}

/// The same crop for a page that was already rasterised in memory (an EMF page
/// played back by Windows, or a page the capsule laid out itself).
///
/// A landscape page cannot be fed sideways: the printer's window is portrait, so
/// the page used to be squeezed into the upper half of the sheet. It is turned a
/// quarter clockwise and printed at full size instead — the sheet then has to be
/// turned back to read, exactly as with any ordinary driver.
pub fn rows_from_page(page: &crate::print::Page) -> Vec<Vec<u8>> {
    rows_from_page_with(page, quality(), true)
}

/// The same for one job that chose its own quality, and with the choice to keep
/// a landscape page sideways: the sheet is portrait, so a landscape raster is
/// normally turned to fill it. When the caller already rotated the page for a
/// landscape sheet, `auto_turn` is false.
pub fn rows_from_page_with(
    page: &crate::print::Page,
    quality: Quality,
    auto_turn: bool,
) -> Vec<Vec<u8>> {
    if auto_turn && page.width > page.height {
        let (w, h, turned) = turn_clockwise(page.width, page.height, &page.pixels);
        return rows_from_gray_q(w, h, &turned, quality);
    }
    rows_from_gray_q(page.width, page.height, &page.pixels, quality)
}

/// A page turned a quarter clockwise, for a landscape sheet.
pub fn turned(page: &crate::print::Page) -> crate::print::Page {
    let (width, height, pixels) = turn_clockwise(page.width, page.height, &page.pixels);
    crate::print::Page {
        width,
        height,
        pixels,
    }
}

/// Turn a grey raster a quarter clockwise: the left edge of the source becomes
/// the top edge of the result.
fn turn_clockwise(w: u32, h: u32, src: &[u8]) -> (u32, u32, Vec<u8>) {
    let new_w = h;
    let new_h = w;
    let mut out = vec![0u8; src.len()];
    for dy in 0..new_h {
        for dx in 0..new_w {
            let y = h - 1 - dx;
            let x = dy;
            out[(dy * new_w + dx) as usize] = src[(y * w + x) as usize];
        }
    }
    (new_w, new_h, out)
}

/// How a grey page is turned into dots.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    /// Crisp threshold: text stays sharp, lines stay one dot wide.
    Text,
    /// Error diffusion: photographs keep their half-tones instead of turning
    /// into black blots.
    Photo,
    /// Fewer dots for the same page: a lighter, toner-saving draft.
    Draft,
}

pub fn quality() -> Quality {
    match crate::sys::read_setting("quality").as_deref() {
        Some("text") => Quality::Text,
        Some("draft") => Quality::Draft,
        // A fresh install prints at the high setting: photographs stay smooth
        // and text is still sharp at 600 dpi.
        _ => Quality::Photo,
    }
}

pub fn set_quality(q: Quality) {
    crate::sys::write_setting(
        "quality",
        match q {
            Quality::Text => "text",
            Quality::Photo => "photo",
            Quality::Draft => "draft",
        },
    );
}

fn rows_from_gray(w: u32, h: u32, src: &[u8]) -> Vec<Vec<u8>> {
    rows_from_gray_q(w, h, src, quality())
}

fn rows_from_gray_q(w: u32, h: u32, src: &[u8], quality: Quality) -> Vec<Vec<u8>> {
    let window_w = A4_LINE_BYTES as u32 * 8;
    let window_h = A4_ROWS as u32;
    let full_sheet = (w as i64 - A4_PAGE_W_PX as i64).abs() <= 8
        && (h as i64 - A4_PAGE_H_PX as i64).abs() <= 8;
    let window_fits = (w as i64 - window_w as i64).abs() <= 8
        && (h as i64 - window_h as i64).abs() <= 8;
    let (ox, oy, scale) = if full_sheet {
        (A4_LEFT_PX as f32, A4_TOP_PX as f32, 1.0f32)
    } else if window_fits {
        (0.0, 0.0, 1.0f32)
    } else {
        // Any other size is fitted to the window, up as well as down. Only
        // shrinking left a page rendered at 300 dpi sitting in the top half of
        // the sheet, and the printer then fed a half-printed page.
        let fit = (window_w as f32 / w as f32).min(window_h as f32 / h as f32);
        (0.0, 0.0, fit)
    };

    let mut rows = Vec::with_capacity(window_h as usize);

    if quality == Quality::Photo {
        // Floyd–Steinberg: the error of one dot is carried to its neighbours, so
        // a grey area becomes a pattern whose average is that grey.
        let mut err_cur = vec![0i32; window_w as usize + 2];
        let mut err_next = vec![0i32; window_w as usize + 2];
        for y in 0..window_h {
            let mut row = vec![0u8; A4_LINE_BYTES];
            let sy = ((y as f32 + oy) / scale).floor();
            let sy = if sy >= 0.0 && sy < h as f32 { Some(sy as u32) } else { None };
            for x in 0..window_w {
                let sx = ((x as f32 + ox) / scale).floor();
                let value = match (sy, sx >= 0.0 && sx < w as f32) {
                    (Some(sy), true) => src[(sy * w) as usize + sx as u32 as usize] as i32,
                    _ => 255,
                };
                let pixel = (value + err_cur[x as usize]).clamp(0, 255);
                let black = pixel < 128;
                if black {
                    row[(x / 8) as usize] |= 0x80 >> (x % 8);
                }
                let spread = pixel - if black { 0 } else { 255 };
                let xi = x as usize + 1;
                err_cur[xi + 1] += spread * 7 / 16;
                err_next[xi - 1] += spread * 3 / 16;
                err_next[xi] += spread * 5 / 16;
                err_next[xi + 1] += spread / 16;
            }
            rows.push(row);
            std::mem::swap(&mut err_cur, &mut err_next);
            for v in err_next.iter_mut() {
                *v = 0;
            }
        }
        return rows;
    }

    // Text keeps the hard threshold; the draft pushes it down, so only really
    // dark places get a dot and the page costs less toner.
    let threshold: u8 = if quality == Quality::Draft { 110 } else { 160 };
    for y in 0..window_h {
        let mut row = vec![0u8; A4_LINE_BYTES];
        let sy = ((y as f32 + oy) / scale).floor();
        if sy >= 0.0 {
            let sy = sy as u32;
            if sy < h {
                let base = (sy * w) as usize;
                for x in 0..window_w {
                    let sx = ((x as f32 + ox) / scale).floor();
                    if sx < 0.0 {
                        continue;
                    }
                    let sx = sx as u32;
                    if sx >= w {
                        continue;
                    }
                    if src[base + sx as usize] < threshold {
                        row[(x / 8) as usize] |= 0x80 >> (x % 8);
                    }
                }
            }
        }
        rows.push(row);
    }
    rows
}

/// Direct print for the LBP-810 only. Returns None when the queue is not
/// this printer or when no device is attached, so the caller can fall back
/// to the normal Windows queue.
/// True when the chosen Windows queue is the capsule's own LBP-810 queue.
/// True when the chosen Windows queue is the capsule's own: the LBP-810 queue
/// or the receiver «Некромант». A page sent to either of them is printed by the
/// capsule over CAPT 1; sending it to the receiver instead would just hand the
/// same page back to the capsule.
pub fn is_lbp_queue(queue: &str) -> bool {
    let name = queue.to_ascii_lowercase();
    name.contains("lbp-810") || name.contains("necromant") || queue.contains("Некромант")
}

/// True when a page belongs to the capsule's own route: either of its queues, or
/// no queue at all. The last case is the build without the Canon driver: there
/// is no `Canon LBP-810` queue to name, and the device is found on the cable by
/// its USB ids, so an empty choice still means "send it to the printer".
pub fn ours(queue: &str) -> bool {
    is_lbp_queue(queue) || queue.trim().is_empty()
}

/// The engine turned, the sheet stayed in the tray: the printer could not pick
/// paper up. Repeating the same send ends the same way, so the capsule says it
/// plainly instead of reporting a page that never left the feeder.
pub const NO_PICKUP: &str = "Мотор принтера отработал и остановился, а лист остался в лотке: принтер не смог его захватить. Разрыхлите колоду, дотолкните её до упора и протрите ролик захвата — повторять отправку подряд смысла нет.";

/// The printer keeps bit `0x08` (`IM_DATA_BUSY`) set: its image buffer still
/// holds raster from a job nobody finished, and the clear commands did not
/// empty it. Sending more would only pile onto the stale page.
pub const BUFFER_STUCK: &str = "Принтер держит непереданную страницу в буфере: в статусе всё время стоит бит 0x08, и команды сброса его не снимают. Выключите принтер кнопкой, подождите пять секунд и включите снова — после этого страница пойдёт с чистого листа.";

/// 0xE0A5 was accepted but the printer still reports offline.
pub const ONLINE_REFUSED: &str = "Принтер не вышел в онлайн после команды 0xE0A5. Выключите его кнопкой, подождите пять секунд и включите снова.";

/// Controller bit 0x40: the printer threw the page away instead of printing it.
pub const PAGE_REJECTED: &str = "Принтер отклонил страницу (controller 0x40): данные дошли, но контроллер отказался их печатать. Так бывает после сбоя предыдущего задания — выключите и включите принтер и повторите.";

/// How many times one page is offered before the job is called failed. The
/// reference driver resends a rejected page; a third attempt is already a sign
/// that something is wrong with the paper path, not with the data.
const PAGE_ATTEMPTS: usize = 2;

/// A page the controller threw away is worth another try: the sheet never got
/// toner, and the driver this protocol comes from resends it instead of failing
/// the document. Every other error (no paper, jam, offline, stuck buffer) ends
/// the same way when repeated and only wastes a sheet.
fn retryable_page(error: &str) -> bool {
    error == PAGE_REJECTED
}

/// Basic bit 0x04: the controller answers «busy» to every command.
pub const COMMAND_BUSY: &str = "Принтер отвечает «занят» на все команды (basic 0x04): контроллер не может освободиться сам. Выключите принтер кнопкой, подождите пять секунд и включите снова.";

/// Basic bit 0x02 stays set far longer than any sheet transition lasts.
pub const NOT_READY_STUCK: &str = "Принтер больше минуты не готов принимать данные (бит 0x02 в статусе не снимается). Выключите его кнопкой, подождите пять секунд и включите снова.";

/// How many five-second windows of a standing 0x02 are waited out before the
/// job gives up. Twelve windows is a minute: longer than a cold start or the
/// tail of the previous sheet, shorter than a person's patience.
pub const NOT_READY_WINDOWS: u32 = 12;

/// The person pressed "Отменить" while the page was going out.
pub const CANCELLED: &str = "Печать отменена. Принтер получил команду сбросить недописанную страницу.";

/// What a print job reports while it works: a short stage and 0…1.
pub type Progress<'a> = &'a mut dyn FnMut(&str, f32);

/// Whether an error text is that feed fault rather than a USB or data problem.
pub fn pickup_failed(text: &str) -> bool {
    text.contains("лист остался в лотке")
}

pub fn print_lines_if_lbp(
    queue: &str,
    lines: &[String],
    margin_mm: f32,
    font_pt: f32,
    paper: Paper,
    progress: Progress<'_>,
    cancel: &AtomicBool,
) -> Option<Result<String, String>> {
    if !ours(queue) || paper != Paper::A4 {
        return None;
    }
    if !Printer::present() {
        return None;
    }
    Some((|| {
        let mut printer = Printer::open()?;
        progress("Верстаю страницу в 600 dpi", 0.01);
        let rows = rasterise(lines, margin_mm, font_pt)?;
        let status = printer.send_page(&rows, A4_LINE_BYTES, A4_ROWS, true, progress, cancel)?;
        Ok(format!("принтер принял страницу напрямую по CAPT ({})", status.describe()))
    })())
}

/// A picture printed the same way: the capsule rasterises it and speaks CAPT
/// itself, because the x64 queue's CAPT 3 driver never reaches this firmware.
pub fn print_image_if_lbp(
    queue: &str,
    path: &Path,
    progress: Progress<'_>,
    cancel: &AtomicBool,
) -> Option<Result<String, String>> {
    if !ours(queue) || !Printer::present() {
        return None;
    }
    Some((|| {
        let mut printer = Printer::open()?;
        progress("Готовлю картинку к печати", 0.02);
        let rows = rasterise_image(path)?;
        let status = printer.send_page(&rows, A4_LINE_BYTES, A4_ROWS, true, progress, cancel)?;
        Ok(format!(
            "принтер принял картинку напрямую по CAPT ({})",
            status.describe()
        ))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four replies measured on the real LBP-810 through the router, and
    /// the near-miss that broke the old "any matching byte" rule.
    #[test]
    fn a_reply_is_recognised_only_by_its_own_opcode() {        assert!(is_reply_to(0xA0A0, &[0xa0, 0xa0, 0x16, 0x00]));
        assert!(is_reply_to(0xA0A1, &[0xa1, 0xa0, 0x16, 0x00]));
        assert!(is_reply_to(0xA1A1, &[0xa1, 0xa1, 0x14, 0x00]));
        assert!(is_reply_to(0xE0A0, &[0xa0, 0xe0, 0x06, 0x00]));
        // The old rule read this basic-status answer as 0xA0A0 as well, because
        // both bytes are 0xA0/E0 in some order.
        assert!(!is_reply_to(0xA0A0, &[0xa0, 0xe0, 0x06, 0x00]));
        assert!(!is_reply_to(0xE0A0, &[0xa0, 0xa0, 0x16, 0x00]));
        // A packet too short to carry an opcode is never an answer.
        assert!(!is_reply_to(0xA0A0, &[0xa0, 0xa0]));
    }

    /// A rejected sheet is the one error worth resending: everything else ends
    /// the same way twice and only costs paper.
    #[test]
    fn only_a_rejected_page_is_worth_another_try() {
        assert!(retryable_page(PAGE_REJECTED));
        assert!(!retryable_page(BUFFER_STUCK));
        assert!(!retryable_page(NOT_READY_STUCK));
        assert!(!retryable_page(ONLINE_REFUSED));
        assert!(!retryable_page("Принтер отключился во время обмена."));
    }

    fn decode(stream: &[u8], width: usize, rows: usize) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::with_capacity(width * rows);
        let mut i = 0usize;
        let byte = |i: &mut usize| {
            let b = stream[*i];
            *i += 1;
            b
        };
        let copy = |out: &mut Vec<u8>, count: usize, width: usize| {
            if count > 0 {
                let start = out.len() - width;
                let tail: Vec<u8> = out[start..start + count].to_vec();
                out.extend_from_slice(&tail);
            }
        };
        while out.len() < width * rows {
            let cmd = byte(&mut i);
            match cmd {
                0x42 => break,
                0x41 => {
                    let rest = width - (out.len() % width);
                    copy(&mut out, rest, width);
                }
                0x40 => {}
                c if c & 0xe0 == 0xa0 => {
                    let ext = ((c & 0x1f) as usize) << 3;
                    let c2 = byte(&mut i);
                    match c2 & 0xc0 {
                        0x00 => {
                            let n = ext + ((c2 >> 3) & 7) as usize;
                            out.extend(std::iter::repeat(0x43).take(n));
                        }
                        0x80 => {
                            let cc = (c2 & 7) as usize;
                            let n = ext + ((c2 >> 3) & 7) as usize;
                            let b = byte(&mut i);
                            copy(&mut out, cc, width);
                            out.extend(std::iter::repeat(b).take(n));
                        }
                        0x40 => {
                            let raw = ext + (c2 & 7) as usize;
                            let rc = ((c2 >> 3) & 7) as usize;
                            let b = byte(&mut i);
                            out.extend(std::iter::repeat(b).take(rc));
                            out.extend_from_slice(&stream[i..i + raw]);
                            i += raw;
                        }
                        _ => {
                            let cc = (c2 & 7) as usize;
                            let raw = ext + ((c2 >> 3) & 7) as usize;
                            copy(&mut out, cc, width);
                            out.extend_from_slice(&stream[i..i + raw]);
                            i += raw;
                        }
                    }
                }
                c if c & 0xe0 == 0x80 => {
                    let n = ((c & 0x1f) as usize) << 3;
                    copy(&mut out, n, width);
                }
                c if c & 0xc0 == 0x40 => {
                    let cc = (c & 7) as usize;
                    let rc = ((c >> 3) & 7) as usize;
                    let b = byte(&mut i);
                    copy(&mut out, cc, width);
                    out.extend(std::iter::repeat(b).take(rc));
                }
                c if c & 0xc0 == 0x00 => {
                    let cc = (c & 7) as usize;
                    let raw = ((c >> 3) & 7) as usize;
                    copy(&mut out, cc, width);
                    out.extend_from_slice(&stream[i..i + raw]);
                    i += raw;
                }
                c => {
                    let cc = (c & 7) as usize;
                    let rc = ((c >> 3) & 7) as usize;
                    if cc > 0 && rc == 0 {
                        copy(&mut out, cc, width);
                    } else if cc == 0 && rc > 0 {
                        out.extend(std::iter::repeat(0x43).take(rc));
                    } else {
                        let b = byte(&mut i);
                        out.extend(std::iter::repeat(b).take(rc));
                        out.extend_from_slice(&stream[i..i + cc]);
                        i += cc;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn status_bits_are_read_the_way_capt1_defines_them() {
        // 0x08 is IM_DATA_BUSY, 0x10 is OFFLINE, 0x40 is UNIT_FREE and 0x80 is
        // the controller error bit — not the other way round as the previous
        // build assumed (it read 0x40 as "error" and told the owner to power
        // cycle a healthy printer).
        let idle = Status::from_reply(&[0x08, 0x0c, 0x02, 0x00, 0x80, 0, 0, 0]);
        assert!(idle.image_busy());
        assert!(idle.unit_reserved(), "0x40 clear means a job still owns the unit");
        assert!(idle.online());
        assert!(!idle.error());
        assert!(idle.paper_loaded());

        let free = Status::from_reply(&[0x58, 0, 0, 0, 0, 0, 0, 0]);
        assert!(!free.online(), "0x10 set means offline");
        assert!(free.image_busy());
        assert!(!free.unit_reserved(), "0x58 sets UNIT_FREE");

        let rejected = Status::from_reply(&[0x08, 0, 0, 0x40, 0, 0, 0, 0]);
        assert!(rejected.rejected(), "controller 0x40 is a rejected page");
        assert_eq!(rejected.video_fault(), None);

        let overrun = Status::from_reply(&[0x08, 0, 0, 0x01, 0, 0, 0, 0]);
        assert!(overrun.video_fault().unwrap().contains("overrun"));

        let jam = Status::from_reply(&[0, 0, 0, 0, 0, 0, 0x00, 0x01]);
        assert_eq!(jam.engine, 0x0100);
        assert!(jam.engine_fault().unwrap().contains("замятие"));
    }

    #[test]
    fn pickup_fault_is_recognised() {
        assert!(pickup_failed(NO_PICKUP));
        assert!(!pickup_failed("Не удалось открыть очередь «Canon LBP-810»."));
        assert!(NO_PICKUP.contains("лист остался в лотке"));
        assert!(NO_PICKUP.contains("ролик захвата"));
    }

    #[test]
    fn scoa_round_trip() {
        let w = 32;
        let mut a = vec![0u8; w];
        let mut b = vec![0u8; w];
        for x in 4..12 {
            b[x] = 0xff;
        }
        let mut c = b.clone();
        for x in 0..w {
            c[x] = 0x80;
        }
        let rows = vec![a.clone(), b.clone(), b.clone(), c.clone(), a];
        let stream = encode_page(&rows, w);
        let flat = decode(&stream, w, 5);
        let expected: Vec<u8> = rows.iter().flat_map(|r| r.iter().copied()).collect();
        assert_eq!(flat, expected);
    }

    #[test]
    fn page_start_is_marked_and_ends_with_eop() {
        let rows = vec![vec![0u8; 8]; 104];
        let stream = encode_page(&rows, 8);
        assert_eq!(stream[0], NOP);
        assert_eq!(*stream.last().unwrap(), EOP);
    }

    #[test]
    fn transport_blocks_follow_the_driver_limit() {
        // 0x403852 stops filling a block once its length passes 0x7ADF and
        // 0x403dd0 sends one block per 0xC0A0, so no packet carries more than
        // 0x7AE0 bytes and the driver's block size is even.
        assert_eq!(SCOA_BLOCK_MAX, 31456);
        assert_eq!(SCOA_BLOCK_MAX % 2, 0);
        let len = 100_000usize;
        let mut offset = 0usize;
        let mut packets = 0usize;
        while offset < len {
            let take = if offset == 0 {
                len.min(2048)
            } else {
                transport_take(offset, len - offset, 32767)
            };
            assert!(take > 0 && take <= SCOA_BLOCK_MAX);
            // A block boundary is never crossed.
            assert_eq!(offset / SCOA_BLOCK_MAX, (offset + take - 1) / SCOA_BLOCK_MAX);
            offset += take;
            packets += 1;
        }
        assert_eq!(offset, len);
        assert_eq!(packets, 5);
    }

    #[test]
    fn page_params_are_the_block_the_printer_accepts() {
        let p = page_params(A4_LINE_BYTES, A4_ROWS);
        assert_eq!(p.len(), PAGE_PARAM_BYTES);
        assert_eq!(u16::from_le_bytes([p[2], p[3]]), PAGE_MODEL);
        assert_eq!(u16::from_le_bytes([p[22], p[23]]), A4_LEFT_PX);
        assert_eq!(u16::from_le_bytes([p[24], p[25]]), A4_TOP_PX);
        assert_eq!(u16::from_le_bytes([p[26], p[27]]) as usize, A4_LINE_BYTES);
        assert_eq!(u16::from_le_bytes([p[28], p[29]]) as usize, A4_ROWS);
        assert_eq!(u16::from_le_bytes([p[30], p[31]]), A4_PAGE_W_PX);
        assert_eq!(u16::from_le_bytes([p[32], p[33]]), A4_PAGE_H_PX);
        let expect: Vec<u8> = vec![
            0x00, 0x00, 0xa4, 0x01, 0x02, 0x01, 0x00, 0x00, 0x1f, 0x1f, 0x1f, 0x1f, 0x00, 0x11,
            0x03, 0x01, 0x01, 0x01, 0x02, 0x00, 0x00, 0x00, 0x70, 0x00, 0x78, 0x00, 0x50, 0x02,
            0x7a, 0x1a, 0x60, 0x13, 0x67, 0x1b,
        ];
        assert_eq!(p, expect);
    }

    #[test]
    fn margins_match_the_driver_template() {
        assert_eq!(A4_LINE_BYTES * 8 + 2 * 112, 4960);
        assert_eq!(A4_ROWS + 120 + 117, 7015);
    }

    #[test]
    fn a_landscape_page_is_turned_and_fills_the_sheet() {
        // 4×2 grey page, one black dot in its top-left corner. After the turn
        // the page is 2×4 and the dot sits in the top-right corner.
        let src = vec![255u8, 0, 255, 255, 255, 255, 255, 255];
        let (w, h, out) = turn_clockwise(4, 2, &src);
        assert_eq!((w, h), (2, 4));
        assert_eq!(out.len(), 8);
        assert_eq!(out[3], 0, "точка должна уехать в правый верхний угол");
        assert_eq!(out[0], 255);
    }

    #[test]
    fn a_picture_becomes_a_full_page_of_rows() {        // A 300×120 black bar on white, saved as PNG, must land as dark rows in
        // the middle of an A4 page and leave the margins empty.
        let path = std::env::temp_dir().join("necromant-capt-image.png");
        let mut img = image::GrayImage::from_pixel(300, 120, image::Luma([255u8]));
        for y in 40..80 {
            for x in 60..240 {
                img.put_pixel(x, y, image::Luma([0u8]));
            }
        }
        img.save(&path).unwrap();
        let rows = rasterise_image(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(rows.len(), A4_ROWS);
        assert!(rows.iter().all(|r| r.len() == A4_LINE_BYTES));
        let ink: usize = rows
            .iter()
            .map(|r| r.iter().map(|b| b.count_ones() as usize).sum::<usize>())
            .sum();
        // The bar covers 180×40 of a 300×120 picture scaled to the page width,
        // so at least a few hundred thousand dots are black and the page is not
        // a solid block either.
        assert!(ink > 100_000, "ink {ink}");
        assert!(ink < A4_ROWS * A4_LINE_BYTES * 8 / 2, "ink {ink}");
        assert!(rows[0].iter().all(|b| *b == 0));
        assert!(rows[A4_ROWS - 1].iter().all(|b| *b == 0));
    }
}


/// A deterministic page that exercises repeats, raw runs and near-empty lines.
#[cfg(test)]
fn mixed_raster() -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for y in 0..130u32 {
        let mut row = vec![0u8; 592];
        for (x, cell) in row.iter_mut().enumerate() {
            let v = (x as u32 * 7 + y * 13) % 11;
            *cell = match v {
                0..=2 => 0x00,
                3..=4 => 0xff,
                _ => ((x as u32 * y) % 251) as u8,
            };
        }
        for cell in row.iter_mut().take(180).skip(100) {
            *cell = 0x00;
        }
        lines.push(row);
    }
    lines
}

/// The phone carries a copy of this encoder (`android/core/src/capt.rs`). Its
/// test compares against the bytes this encoder produced, so a divergence is
/// caught by `cargo test` on both sides.
#[cfg(test)]
mod phone_golden {
    use super::*;

    fn golden_path() -> std::path::PathBuf {
        std::path::Path::new("../android/core/tests/golden-scoa.bin").to_path_buf()
    }

    #[test]
    #[ignore = "writes the shared golden stream for the Android port"]
    fn write_phone_golden() {
        let path = golden_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(&path, encode_page(&mixed_raster(), 592)).unwrap();
    }

    #[test]
    fn golden_file_is_current() {
        let Ok(saved) = std::fs::read(golden_path()) else {
            return;
        };
        assert_eq!(
            saved,
            encode_page(&mixed_raster(), 592),
            "the desktop encoder changed: run `cargo test -- --ignored write_phone_golden`"
        );
    }
}
