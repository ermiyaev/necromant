//! CAPT v1 for the Canon LBP-810, network side only.
//!
//! This is the same protocol the desktop capsule uses (`app/src/capt.rs`):
//! reserve the unit, clear leftovers, go online, send the 34-byte page
//! parameters and the SCoA raster in the block size the printer reports,
//! waiting on `IM_DATA_BUSY` before every block. The encoder is copied here
//! because the desktop module also carries Win32 USB code and the desktop
//! renderer, neither of which exists on Android. Keep the two in step when
//! the protocol changes.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const STATUS_TIMEOUT_MS: u64 = 3_000;
const STATUS_ATTEMPTS: usize = 3;

const NOP: u8 = 0x40;
const EOL: u8 = 0x41;
const EOP: u8 = 0x42;

pub const SCOA_BLOCK_MAX: usize = 0x7AE0;

pub const A4_LINE_BYTES: usize = 592;
pub const A4_ROWS: usize = 6778;
pub const A4_LEFT_PX: u16 = 112;
pub const A4_TOP_PX: u16 = 120;
pub const A4_PAGE_W_PX: u16 = 4960;
pub const A4_PAGE_H_PX: u16 = 7015;
pub const PAGE_PARAM_BYTES: usize = 34;
const PAGE_MODEL: u16 = 0x01A4;
const PAGE_PAPER_SLOT_A4: u8 = 0x02;

const CANCELLED: &str = "Печать отменена.";
const BUFFER_STUCK: &str =
    "Принтер держит буфер кадра: в нём остался растр прошлого задания. Выключите принтер и включите снова.";
const ONLINE_REFUSED: &str =
    "Принтер не вышел в онлайн. Выключите и включите его, затем повторите печать.";
const NO_PICKUP: &str =
    "Принтер не взял лист из лотка. Разрыхлите колоду бумаги и протрите ролик захвата.";
const PAGE_REJECTED: &str =
    "Принтер отклонил страницу: проверьте, что в лотке A4 и что нет замятия.";

/// One retry for a rejected sheet; a second refusal means the paper path, not
/// the data, and another try would only cost a sheet.
const PAGE_ATTEMPTS: usize = 2;

impl Status {
    fn from_reply(payload: &[u8]) -> Status {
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
            printed: word(14),
        }
    }

    fn error(&self) -> bool {
        self.basic & 0x80 != 0
    }
    fn image_busy(&self) -> bool {
        self.basic & 0x08 != 0
    }
    fn online(&self) -> bool {
        self.basic & 0x10 == 0
    }
    fn unit_reserved(&self) -> bool {
        self.basic & 0x40 == 0
    }
    fn rejected(&self) -> bool {
        self.controller & 0x40 != 0
    }
    fn sheet_moving(&self) -> bool {
        self.aux & 0x06 != 0
    }
    fn paper_loaded(&self) -> bool {
        self.paper_bits & 0x80 != 0
    }
    fn video_fault(&self) -> Option<&'static str> {
        if self.controller & 0x01 != 0 {
            Some("переполнение буфера кадра: данные шли быстрее, чем принтер их разбирал")
        } else if self.controller & 0x02 != 0 {
            Some("нехватка данных: контроллер не успевал получать строки")
        } else if self.controller & 0x04 != 0 {
            Some("в потоке не нашлось конца страницы")
        } else if self.controller & 0x08 != 0 {
            Some("контроллер счёл данные страницы неверными")
        } else {
            None
        }
    }
    fn engine_fault(&self) -> Option<&'static str> {
        if self.engine & 0x4000 != 0 {
            Some("открыта крышка")
        } else if self.engine & 0x2000 != 0 {
            Some("нет картриджа")
        } else if self.engine & 0x0100 != 0 {
            Some("замятие бумаги")
        } else if self.engine & 0x0200 != 0 {
            Some("нет бумаги")
        } else if self.engine & 0x0002 != 0 {
            Some("нужно сервисное обслуживание")
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    basic: u8,
    changed: u8,
    aux: u8,
    controller: u8,
    paper_bits: u8,
    engine: u16,
    start: u16,
    printing: u16,
    printed: u16,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PrinterInfo {
    pub device_id: u8,
    pub version_major: u8,
    pub version_minor: u8,
    pub block_size: u16,
    pub buffers: u16,
}

/// How many bytes of the stream go into the next `0xC0A0` packet.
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

/// Full page raster -> SCoA video stream, bands of 104 rows, EOP at the end.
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

/// The 34-byte page-parameter block of the LBP-810 driver (0xD0A0).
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
    p
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Text,
    Photo,
    Draft,
}

impl Quality {
    pub fn from_name(name: &str) -> Quality {
        match name {
            "photo" => Quality::Photo,
            "draft" => Quality::Draft,
            _ => Quality::Text,
        }
    }
}

/// 8-bit grey (0 = black) in the printable window -> 1-bit rows, 1 = black.
fn rows_from_gray(w: u32, h: u32, src: &[u8], quality: Quality) -> Vec<Vec<u8>> {
    let window_w = A4_LINE_BYTES as u32 * 8;
    let window_h = A4_ROWS as u32;
    let fit = (window_w as f32 / w as f32).min(window_h as f32 / h as f32);
    // Up as well as down: a page drawn at 300 dpi has to fill the 600 dpi
    // window, otherwise it lands in the corner at half size.
    let scale = fit;
    let mut rows = Vec::with_capacity(window_h as usize);

    if quality == Quality::Photo {
        let mut err_cur = vec![0i32; window_w as usize + 2];
        let mut err_next = vec![0i32; window_w as usize + 2];
        for y in 0..window_h {
            let mut row = vec![0u8; A4_LINE_BYTES];
            let sy = (y as f32 / scale).floor();
            let sy = (sy >= 0.0 && sy < h as f32).then_some(sy as u32);
            for x in 0..window_w {
                let sx = (x as f32 / scale).floor();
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

    let threshold: u8 = if quality == Quality::Draft { 110 } else { 160 };
    for y in 0..window_h {
        let mut row = vec![0u8; A4_LINE_BYTES];
        let sy = (y as f32 / scale).floor();
        if sy >= 0.0 && sy < h as f32 {
            let base = (sy as u32 * w) as usize;
            for x in 0..window_w {
                let sx = (x as f32 / scale).floor();
                if sx < 0.0 || sx >= w as f32 {
                    continue;
                }
                if src[base + sx as u32 as usize] < threshold {
                    row[(x / 8) as usize] |= 0x80 >> (x % 8);
                }
            }
        }
        rows.push(row);
    }
    rows
}

/// How the bytes reach the printer: over the router's print server, or over
/// the cable through the USB bridge in the app.
enum Wire {
    Net(TcpStream),
    Usb,
}

pub struct Printer {
    wire: Wire,
    pending: Vec<u8>,
    /// Asked once per document: any command while the page streams makes the
    /// print server reset the connection, and 0xA1A1 per page did exactly that.
    info: Option<PrinterInfo>,
    /// Pages sent in this job; the first one claims the unit and goes online.
    sent: u32,
    /// The unit is claimed once per document, as the real driver does: a
    /// release between sheets stops the engine.
    job_open: bool,
    /// The page number the stream carries in 0xE0A5.
    page_no: u16,
}

impl Printer {
    /// A printer on the phone's OTG cable: the protocol is the same, only the
    /// transport differs (two bulk pipes instead of a socket).
    pub fn open_usb() -> Printer {
        Printer {
            wire: Wire::Usb,
            pending: Vec::new(),
            info: None,
            sent: 0,
            job_open: false,
            page_no: 1,
        }
    }

    pub fn open_net(host: &str, port: u16) -> Result<Printer, String> {
        if host.trim().is_empty() {
            return Err("Не указан адрес роутера с принтером.".into());
        }
        let addr: SocketAddr = format!("{}:{}", host.trim(), port)
            .parse()
            .map_err(|e| format!("Адрес принтера не читается: {e}"))?;
        // A small print server (p9100 on OpenWrt, JetDirect on Keenetic) takes
        // one client at a time and needs a second or two before it is ready for
        // the next one: a connection that comes earlier is refused or dropped.
        // Retry instead of failing the document.
        let mut last = String::new();
        for attempt in 0..5 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(900));
            }
            let stream = match TcpStream::connect_timeout(&addr, Duration::from_millis(2500)) {
                Ok(stream) => stream,
                Err(e) => {
                    crate::log_line(&format!("open {addr} attempt {attempt}: {e}"));
                    last = format!("Нет связи с принт-сервером {addr}: {e}");
                    continue;
                }
            };
            stream.set_nodelay(true).ok();
            stream.set_write_timeout(Some(Duration::from_secs(20))).ok();
            stream.set_read_timeout(Some(Duration::from_millis(250))).ok();
            let mut printer = Printer {
                wire: Wire::Net(stream),
                pending: Vec::new(),
                info: None,
                sent: 0,
                job_open: false,
                page_no: 1,
            };
            crate::log_line(&format!("open {addr}"));
            printer.drain(250);
            // Only a CAPT printer answers the status request: never pour a page
            // into an ordinary printer that happens to listen on 9100.
            if printer.status().is_ok() {
                return Ok(printer);
            }
            crate::log_line(&format!("open {addr} attempt {attempt}: no status"));
            last = format!(
                "Принтер {}:{} не ответил на запрос состояния. Проверьте, что он включён, \
                 и что роутер передаёт ответы (p910nd с ключом -b или «bidirectional»).",
                host.trim(),
                port
            );
        }
        Err(last)
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        match &mut self.wire {
            Wire::Net(stream) => stream
                .write_all(data)
                .map_err(|e| format!("Принт-сервер не принял данные: {e}")),
            Wire::Usb => crate::usb_write(data),
        }
    }

    fn read_some(&mut self, ms: u64) -> Option<Vec<u8>> {
        let Wire::Net(stream) = &mut self.wire else {
            return Some(crate::usb_read(ms));
        };
        stream.set_read_timeout(Some(Duration::from_millis(ms))).ok();
        let mut buf = vec![0u8; 1024];
        match stream.read(&mut buf) {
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
        }
    }

    fn drain(&mut self, idle_ms: u64) {
        self.pending.clear();
        while let Some(chunk) = self.read_some(idle_ms) {
            if chunk.is_empty() {
                break;
            }
            self.pending.extend_from_slice(&chunk);
        }
        self.pending.clear();
    }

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

    fn cmd(&mut self, op: u16, payload: &[u8]) -> Result<Vec<u8>, String> {
        let mut packet = Vec::with_capacity(4 + payload.len());
        packet.push((op & 0xff) as u8);
        packet.push((op >> 8) as u8);
        let size = (payload.len() + 4) as u16;
        packet.push((size & 0xff) as u8);
        packet.push((size >> 8) as u8);
        packet.extend_from_slice(payload);
        self.write(&packet)?;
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
        let mut last = String::new();
        for _ in 0..STATUS_ATTEMPTS {
            match self.read_packet(Duration::from_millis(STATUS_TIMEOUT_MS)) {
                Ok(packet) => {
                    // The firmware answers with the opcode bytes swapped
                    // (0xE0A5 -> a5 e0) or with a neighbouring opcode, so the
                    // constant is the low byte of the command somewhere in the
                    // first two bytes of the reply.
                    let low = (op & 0xff) as u8;
                    if packet.len() >= 4 && (packet[0] == low || packet[1] == low) {
                        return Ok(packet[4..].to_vec());
                    }
                }
                Err(e) => last = e,
            }
        }
        Err(if last.is_empty() {
            format!("Принтер ответил не на {op:#06x}.")
        } else {
            last
        })
    }

    pub fn status(&mut self) -> Result<Status, String> {
        let payload = self.packet(0xA0A0, &[])?;
        Ok(Status::from_reply(&payload))
    }

    pub fn info(&mut self) -> Result<PrinterInfo, String> {
        let payload = self.packet(0xA1A1, &[])?;
        if payload.len() < 8 {
            return Err("Принтер не рассказал о себе.".into());
        }
        Ok(PrinterInfo {
            device_id: payload[2],
            version_major: payload[4],
            version_minor: payload[5],
            block_size: u16::from_le_bytes([payload[6], payload[7]]),
            buffers: if payload.len() >= 10 {
                u16::from_le_bytes([payload[8], payload[9]])
            } else {
                0
            },
        })
    }

    fn status_paper(&mut self) -> Result<Status, String> {
        let mut st = self.status()?;
        if let Ok(payload) = self.packet(0xA0A1, &[]) {
            if payload.get(12).copied() == Some(0xfd) {
                st.paper_bits |= 0x80;
            }
        }
        Ok(st)
    }

    fn basic_status(&mut self) -> Result<u8, String> {
        let payload = self.packet(0xE0A0, &[])?;
        Ok(payload.first().copied().unwrap_or(0))
    }

    fn wait_for_room(&mut self, secs: u64) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let basic = self.basic_status()?;
            if basic & 0x02 != 0 {
                // The bit flashes for a moment while the controller moves from
                // one sheet to the next; only a refusal that stays is real.
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("Принтер не готов принимать данные.".into());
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
            std::thread::sleep(Duration::from_millis(15));
        }
    }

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

    fn clear_previous(&mut self, st: &Status) {
        // A job that died leaves the unit reserved; nothing else can claim the
        // printer until it is released, so the release comes first.
        let _ = self.packet(0xE0A9, &[]);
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

    /// Send one page. `final_sheet` tells whether this closes the document:
    /// the unit is released only then, and between sheets nothing is polled.
    pub fn send_page(
        &mut self,
        lines: &[Vec<u8>],
        line_size: usize,
        rows: usize,
        final_sheet: bool,
        cancel: &AtomicBool,
    ) -> Result<Status, String> {
        // A page the controller threw away never got toner: send it once more
        // instead of failing the document, the way the reference driver does.
        let mut attempt = 0usize;
        let result = loop {
            let result = self.send_page_inner(lines, line_size, rows, final_sheet, cancel);
            let retry = matches!(&result, Err(e) if e == PAGE_REJECTED) && attempt + 1 < PAGE_ATTEMPTS;
            if !retry {
                break result;
            }
            attempt += 1;
            let _ = self.packet(0xE0A9, &[]);
            self.job_open = false;
            self.sent = 0;
            std::thread::sleep(Duration::from_millis(800));
        };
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
        lines: &[Vec<u8>],
        line_size: usize,
        rows: usize,
        final_sheet: bool,
        cancel: &AtomicBool,
    ) -> Result<Status, String> {
        let info = match self.info {
            Some(cached) => cached,
            None => {
                let fresh = self.info().map_err(|e| format!("Опрос принтера: {e}"))?;
                self.info = Some(fresh);
                fresh
            }
        };
        let block = (info.block_size as usize).clamp(1024, 32767).min(8192);
        // Paper and engine faults are read once per document: every extra
        // exchange is a round trip the router has to survive.
        let before = if self.sent == 0 {
            self.status_paper()
                .map_err(|e| format!("Статус принтера: {e}"))?
        } else {
            Status::default()
        };
        if self.sent == 0 {
            if before.error() {
                return Err(format!(
                    "Принтер сообщает об ошибке контроллера (basic {:#04x}). Выключите и включите его.",
                    before.basic
                ));
            }
            if let Some(fault) = before.engine_fault() {
                return Err(format!("Печать невозможна: {fault}."));
            }
            // Said in plain words before a single byte goes out: a page sent to
            // an empty tray ends as a broken connection, which reads as a
            // network fault and says nothing about the paper.
            if !before.paper_loaded() {
                return Err(
                    "В принтере нет бумаги. Вставьте листы в лоток и отправьте задание ещё раз."
                        .into(),
                );
            }
        }

        crate::log_line(&format!(
            "page {} start (sent {}, job_open {}, block {})",
            self.page_no, self.sent, self.job_open, block
        ));
        // One unit claim per document, like the real driver: the printer's own
        // page counter lives inside a single job, and a release between sheets
        // stops the engine.
        if !self.job_open {
            // A job that died mid-page leaves the unit reserved or a stale
            // raster in the controller; clearing it and claiming the printer
            // again is what a reboot does, minus the reboot.
            let reserved = match self.reserve() {
                Ok(st) => st,
                Err(first) => {
                    let st = self.status().unwrap_or_default();
                    self.clear_previous(&st);
                    std::thread::sleep(Duration::from_millis(300));
                    match self.reserve() {
                        Ok(st) => st,
                        Err(_) => return Err(format!("Занять устройство: {first}")),
                    }
                }
            };
            self.page_no = reserved.printed.wrapping_add(1);
            // Four round trips are worth skipping when nothing was left behind.
            // Basic bit 0x08 is set on an idle printer too, so it proves nothing.
            if reserved.controller & 0x10 != 0
                || reserved.engine & 0x00c0 != 0
                || reserved.video_fault().is_some()
                || reserved.rejected()
            {
                self.clear_previous(&reserved);
            }
            self.job_open = true;
        }
        // Matching the capsule exactly: the first sheet gets a real grace, every
        // following page one look at the buffer, which also gives the print
        // server half a second to drain what is already in flight.
        let hold = if self.sent == 0 { 3 } else { 0 };
        let _ = self.wait_for_room(hold);

        // 0xE0A5 goes out once per document: a second one re-arms the
        // controller and stops the engine, which is the gap this replaces.
        let page = self.page_no;
        self.page_no = self.page_no.wrapping_add(1);
        let mut st = Status::default();
        if self.sent == 0 {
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
            self.packet(0xE0A5, &online)
                .map_err(|e| format!("Перевод в онлайн: {e}"))?;
            let start = Instant::now();
            st = self
                .status()
                .map_err(|e| format!("Статус после онлайна: {e}"))?;
            while !st.online() && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(300));
                st = self
                    .status()
                    .map_err(|e| format!("Статус после онлайна: {e}"))?;
            }
            if !st.online() {
                return Err(ONLINE_REFUSED.into());
            }
            if let Some(fault) = st.engine_fault() {
                return Err(format!("Печать невозможна: {fault}."));
            }
        }

        let params = page_params(line_size, rows);
        self.cmd(0xD0A0, &params)
            .map_err(|e| format!("Параметры страницы: {e}"))?;
        self.cmd(0xD0A1, &[])?;

        let stream = encode_page(lines, line_size);
        let mut offset = 0;
        // The feed rate is the printer's, not the router's: a sheet of raster
        // (~490 KB) is eaten by the engine in its own page time (LBP-810: 5-6
        // ppm, ~11 s). Sending 15% ahead of that keeps the engine fed and stops
        // any print server's small buffer from building up, so the same numbers
        // hold on Keenetic, Zyxel, OpenWrt or a hardware box.
        // 30 KB/s is the rate the engine and a print server's buffer were
        // verified at: 400 KB/s killed the link at 92% of the page, 30 KB/s
        // carried a dense sheet through. It belongs to the printer, not to the
        // router, so the same number holds on any 9100 server.
        // The feed must stay ahead of the engine: a full sheet is printed in
        // about eleven seconds, so the bytes of this page divided by that time
        // is the floor. 30 KB/s is the minimum the print server takes happily,
        // 160 KB/s is where its buffer starts to give up.
        let rate = if matches!(&self.wire, Wire::Net(_)) {
            let engine = stream.len() as f32 / 10.9;
            (engine * 1.1).clamp(30.0 * 1024.0, 160.0 * 1024.0)
        } else {
            0.0
        };
        // Through the router the TCP window is the flow control: asking for a
        // status between blocks makes the print server drop the link. On the
        // cable there is no such proxy, so the printer's own buffer bit is the
        // gate — the same one the official driver waits on — and without it the
        // endpoint simply NAKs and the transfer fails at the second page.
        let cable = matches!(self.wire, Wire::Usb);
        while offset < stream.len() {
            if cancel.load(Ordering::Relaxed) {
                self.clear_previous(&st);
                return Err(CANCELLED.into());
            }
            if cable {
                let wait = if offset == 0 { 40 } else { 30 };
                if let Err(e) = self.wait_for_room(wait) {
                    if e == BUFFER_STUCK {
                        return Err("Принтер не принял страницу: контроллер так и не \
                                    освободил буфер. Выключите принтер кнопкой, подождите \
                                    пять секунд и включите снова."
                            .into());
                    }
                    return Err(e);
                }
            }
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
            let block_at = offset;
            if let Err(e) = self.write(&packet) {
                crate::log_line(&format!(
                    "write FAILED at {block_at} of {}: {e}",
                    stream.len()
                ));
                // An empty tray stops the engine, the print server hits a write
                // error and the socket dies: the fault is the paper, not the
                // network, so say that instead of the socket wording.
                let _ = self.packet(0xE0A9, &[]);
                if let Ok(st) = self.status() {
                    if !st.paper_loaded() {
                        return Err("В принтере нет бумаги. Вставьте листы в лоток и отправьте \
                                    задание ещё раз."
                            .into());
                    }
                    if let Some(fault) = st.engine_fault() {
                        return Err(format!("Печать остановилась: {fault}."));
                    }
                }
                return Err(format!(
                    "Передача страницы: {e} (отправлено {offset} из {} байт)",
                    stream.len()
                ));
            }
            if offset == 0 || (offset / 8192) % 8 == 0 {
                crate::log_line(&format!("block ok at {offset} of {}", stream.len()));
            }
            // A steady pace keeps the router's small USB buffer from being
            // flooded before the printer's own backpressure kicks in. At full
            // speed the print server hits a write error and closes the socket
            // (10054) half way through the page; the rate above is the engine's
            // own, so no server's buffer builds up.
            let wait_ms = if rate > 0.0 {
                ((take as f32 / rate) * 1000.0).clamp(5.0, 400.0) as u64
            } else if matches!(&self.wire, Wire::Net(_)) {
                164
            } else {
                20
            };
            std::thread::sleep(Duration::from_millis(wait_ms));
            offset += take;
        }

        self.cmd(0xD0A2, &[])
            .map_err(|e| {
                crate::log_line(&format!("D0A2 failed: {e}"));
                format!("Конец страницы: {e}")
            })?;
        crate::log_line(&format!("page {} end (final {final_sheet})", page));
        if !final_sheet {
            // The driver does not stop here: right after 0xD0A2 it stages the
            // next page's parameters, and only the data waits. On the phone the
            // page is smaller than the capsule's, so its data would arrive when
            // the controller is still chewing the previous one and the print
            // server dies on the write. A short settle keeps the cadence the
            // capsule has by accident of its larger stream.
            let settle: u64 = std::env::var("CAPT_SETTLE_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1200);
            if settle > 0 {
                std::thread::sleep(Duration::from_millis(settle));
            }
            return Ok(Status::default());
        }
        let (last, delivered) = self
            .wait_print_end(cancel)
            .map_err(|e| format!("Ожидание листа: {e}"))?;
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
        if !delivered {
            if let Some(fault) = last.engine_fault() {
                return Err(format!("Принтер остановился: {fault}."));
            }
            if before.paper_loaded() && last.paper_loaded() {
                return Err(NO_PICKUP.into());
            }
        }
        Ok(last)
    }

    fn wait_print_end(&mut self, cancel: &AtomicBool) -> Result<(Status, bool), String> {
        // While a job owns the printer the firmware repeats one frozen snapshot
        // (basic 0x08, aux 0x02) however often it is asked, so waiting on those
        // bits only burns the deadline — it was two minutes per sheet. Releasing
        // the unit makes the reply live: aux bit 0x04 stays set while the sheet
        // moves and drops when the engine stops, about eleven seconds after the
        // data ends.
        let _ = self.packet(0xE0A9, &[]);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(45);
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
                    // The router may take several seconds to drain its USB
                    // buffer before it can carry a reply back.
                    if Instant::now() > deadline {
                        return Err(format!("Принтер не сообщил о завершении: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(300));
                    continue;
                }
            }
            if last.aux & 0x04 != 0 {
                delivered = true;
            }
            if last.error() || last.video_fault().is_some() || last.rejected() {
                return Ok((last, delivered));
            }
            // A calm reply right after the release can also mean the engine has
            // not started yet, so the first seconds only count once delivery
            // was seen.
            let calm = !last.unit_reserved()
                && last.aux & 0x06 == 0
                && (delivered || start.elapsed() > Duration::from_secs(5));
            if calm || Instant::now() > deadline {
                return Ok((last, delivered));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

/// Ask the printer behind the router whether it speaks CAPT. Only a real
/// CAPT printer answers `A0 A0`; a plain 9100 listener stays silent.
pub fn present(host: &str, port: u16) -> bool {
    let Ok(addr) = format!("{}:{}", host.trim(), port).parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(1200)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    if stream.write_all(&[0xA0, 0xA0, 0x04, 0x00]).is_err() {
        return false;
    }
    let mut head = [0u8; 2];
    matches!(stream.read_exact(&mut head), Ok(())) && head == [0xA0, 0xA0]
}

/// What the printer says about itself, for the check screen: model, firmware
/// and the raster block size it reports on `0xA1A1`.
pub fn printer_info(host: &str, port: u16) -> Result<String, String> {
    let mut printer = Printer::open_net(host, port)?;
    let info = printer.info()?;
    let model = if info.device_id == 0xA4 || info.device_id == 1 {
        "LBP-810"
    } else {
        "CAPT"
    };
    let state = match printer.status_paper() {
        Ok(st) => {
            if let Some(fault) = st.engine_fault() {
                fault.to_string()
            } else if !st.online() {
                "ждёт задания".to_string()
            } else if !st.paper_loaded() {
                "нет бумаги".to_string()
            } else {
                "онлайн".to_string()
            }
        }
        Err(_) => "состояние неизвестно".to_string(),
    };
    Ok(format!(
        "{model} · прошивка {}.{} · блок {} байт · {state}",
        info.version_major, info.version_minor, info.block_size
    ))
}

/// Send one printable window (grey, 0 = black) as one sheet.
pub fn print_page(
    host: &str,
    port: u16,
    gray: &[u8],
    width: u32,
    height: u32,
    quality: Quality,
) -> Result<(), String> {
    if width == 0 || height == 0 || gray.len() < width as usize * height as usize {
        return Err("Страница не отрисована.".into());
    }
    let rows = rows_from_gray(width, height, gray, quality);
    let mut printer = Printer::open_net(host, port)?;
    let cancel = AtomicBool::new(false);
    printer
        .send_page(&rows, A4_LINE_BYTES, A4_ROWS, true, &cancel)
        .map(|_| ())
}

/// Print one page on an already open session. `final_sheet` closes the
/// document: the unit is released and the last sheet is waited for.
pub fn print_page_with(
    printer: &mut Printer,
    gray: &[u8],
    width: u32,
    height: u32,
    quality: Quality,
    final_sheet: bool,
) -> Result<(), String> {
    if width == 0 || height == 0 || gray.len() < width as usize * height as usize {
        return Err("Страница не отрисована.".into());
    }
    let rows = rows_from_gray(width, height, gray, quality);
    let cancel = AtomicBool::new(false);
    printer
        .send_page(&rows, A4_LINE_BYTES, A4_ROWS, final_sheet, &cancel)
        .map(|_| ())
}

#[cfg(test)]
mod golden {
    use super::*;

    /// Must stay identical to `mixed_raster` in the desktop `app/src/capt.rs`.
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

    /// `tests/golden-scoa.bin` was written by the desktop encoder for the same
    /// raster. Equal bytes mean the phone speaks exactly the same SCoA.
    #[test]
    fn stream_matches_the_desktop_encoder() {
        let expected = include_bytes!("../tests/golden-scoa.bin");
        assert_eq!(encode_page(&mixed_raster(), 592), expected);
    }

    #[test]
    fn page_parameters_match_the_lbp_810_driver() {
        let p = page_params(592, 6778);
        assert_eq!(p.len(), 34);
        assert_eq!(u16::from_le_bytes([p[22], p[23]]), 112);
        assert_eq!(u16::from_le_bytes([p[24], p[25]]), 120);
        assert_eq!(u16::from_le_bytes([p[26], p[27]]), 592);
        assert_eq!(u16::from_le_bytes([p[28], p[29]]), 6778);
        assert_eq!(u16::from_le_bytes([p[30], p[31]]), 4960);
        assert_eq!(u16::from_le_bytes([p[32], p[33]]), 7015);
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore = "asks the printer on the local network"]
    fn reads_the_real_printer() {
        let text = super::printer_info("192.168.1.2", 9100).expect("printer answered");
        println!("{text}");
        assert!(text.contains("LBP-810"));
    }
}
