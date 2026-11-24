// The capsule's own page pipeline: lay out text, rasterise it at the printer's
// resolution, preview it, export it, and print it through the installed queue.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::ffi::c_void;

pub const A4_MM: (f32, f32) = (210.0, 297.0);
pub const LETTER_MM: (f32, f32) = (215.9, 279.4);
/// The two resolutions the 2007 driver itself offers: UTF-16 strings
/// "600 dpi." and "300 dpi." in the resources of CAP1UIK.DLL
/// (file offsets 0x1e9ae and 0x1e9da).
pub const DRIVER_DPI: [u32; 2] = [600, 300];
/// The preview is laid out at the driver's lower real setting, so what is on
/// screen has the same line breaks as a page the queue will print.
pub const PREVIEW_DPI: u32 = 300;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Paper {
    A4,
    Letter,
    Legal,
}

impl Paper {
    pub fn label(&self) -> &'static str {
        match self {
            Paper::A4 => "A4 (210 × 297 мм)",
            Paper::Letter => "Letter (216 × 279 мм)",
            Paper::Legal => "Legal (216 × 356 мм)",
        }
    }
    pub fn mm(&self) -> (f32, f32) {
        match self {
            Paper::A4 => A4_MM,
            Paper::Letter => LETTER_MM,
            Paper::Legal => (215.9, 355.6),
        }
    }
    /// Windows DEVMODE paper id (DMPAPER_A4 = 9, DMPAPER_LETTER = 1,
    /// DMPAPER_LEGAL = 5). Passing it with the job makes the queue use the
    /// paper picked in the window instead of whatever the driver defaults to.
    pub fn dm_paper(&self) -> i16 {
        match self {
            Paper::A4 => 9,
            Paper::Letter => 1,
            Paper::Legal => 5,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    /// 8-bit grey, 255 = paper white.
    pub pixels: Vec<u8>,
}

pub struct Renderer {
    font: FontVec,
    pub font_name: String,
}

fn mm_to_px(mm: f32, dpi: u32) -> f32 {
    mm / 25.4 * dpi as f32
}

impl Renderer {
    pub fn new() -> Result<Renderer, String> {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        for name in ["arial.ttf", "segoeui.ttf", "tahoma.ttf", "verdana.ttf", "calibri.ttf"] {
            let path = format!("{dir}\\Fonts\\{name}");
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(font) = FontVec::try_from_vec(bytes) {
                    return Ok(Renderer {
                        font,
                        font_name: name.to_string(),
                    });
                }
            }
        }
        Err("Не найден системный шрифт для набора страницы".into())
    }

    fn width_of(&self, text: &str, px: f32) -> f32 {
        let scaled = self.font.as_scaled(PxScale::from(px));
        text.chars()
            .map(|c| scaled.h_advance(self.font.glyph_id(c)))
            .sum()
    }

    pub fn wrap(&self, text: &str, px: f32, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for para in text.split('\n') {
            if para.trim().is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut current = String::new();
            for word in para.split(' ') {
                let candidate = if current.is_empty() {
                    word.to_string()
                } else {
                    format!("{current} {word}")
                };
                if self.width_of(&candidate, px) > max_w && !current.is_empty() {
                    lines.push(current.clone());
                    current = word.to_string();
                } else {
                    current = candidate;
                }
            }
            // A single word longer than the line is cut by characters.
            while self.width_of(&current, px) > max_w && current.chars().count() > 1 {
                let mut cut = current.clone();
                while !cut.is_empty() && self.width_of(&cut, px) > max_w {
                    cut.pop();
                }
                if cut.is_empty() {
                    break;
                }
                let rest = current[cut.len()..].to_string();
                lines.push(cut);
                current = rest;
            }
            lines.push(current);
        }
        lines
    }

    /// Number of lines that fit on one page at this size.
    pub fn lines_per_page(&self, paper: Paper, dpi: u32, px: f32, margin_mm: f32) -> usize {
        let (_, h) = paper.mm();
        let usable = mm_to_px(h, dpi) - 2.0 * mm_to_px(margin_mm, dpi);
        (usable / (px * 1.45)).floor().max(1.0) as usize
    }

    pub fn render_page(
        &self,
        lines: &[String],
        dpi: u32,
        paper: Paper,
        margin_mm: f32,
        text_px: f32,
        toner_save: bool,
    ) -> Page {
        let (w_mm, h_mm) = paper.mm();
        let width = mm_to_px(w_mm, dpi).round() as u32;
        let height = mm_to_px(h_mm, dpi).round() as u32;
        let margin = mm_to_px(margin_mm, dpi);
        let scale = PxScale::from(text_px);
        let scaled = self.font.as_scaled(scale);
        let line_h = text_px * 1.45;
        let strength = if toner_save { 0.55 } else { 1.0 };

        let mut pixels = vec![255u8; (width * height) as usize];
        let mut baseline = margin + scaled.ascent();
        for line in lines {
            if baseline + text_px * 0.3 > height as f32 - margin {
                break;
            }
            let mut x = margin;
            for ch in line.chars() {
                let gid = self.font.glyph_id(ch);
                if gid.0 != 0 {
                    let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x, baseline));
                    if let Some(outlined) = self.font.outline_glyph(glyph) {
                        let bounds = outlined.px_bounds();
                        outlined.draw(|gx, gy, coverage| {
                            let px_x = bounds.min.x as i32 + gx as i32;
                            let px_y = bounds.min.y as i32 + gy as i32;
                            if px_x >= 0 && px_y >= 0 && px_x < width as i32 && px_y < height as i32 {
                                let idx = (px_y as u32 * width + px_x as u32) as usize;
                                let dark = (coverage * 255.0 * strength) as i32;
                                let v = pixels[idx] as i32 - dark;
                                pixels[idx] = v.max(0) as u8;
                            }
                        });
                    }
                }
                x += scaled.h_advance(gid);
            }
            baseline += line_h;
        }
        Page {
            width,
            height,
            pixels,
        }
    }
}

pub fn downscale(page: &Page, max_w: u32, max_h: u32) -> Page {
    if page.width <= max_w && page.height <= max_h {
        return page.clone();
    }
    let ratio = (max_w as f32 / page.width as f32)
        .min(max_h as f32 / page.height as f32)
        .min(1.0);
    let w = (page.width as f32 * ratio).max(1.0) as u32;
    let h = (page.height as f32 * ratio).max(1.0) as u32;
    let mut out = vec![255u8; (w * h) as usize];
    let sx = page.width as f32 / w as f32;
    let sy = page.height as f32 / h as f32;
    for y in 0..h {
        for x in 0..w {
            let x0 = (x as f32 * sx) as u32;
            let y0 = (y as f32 * sy) as u32;
            let x1 = (((x + 1) as f32 * sx) as u32).min(page.width);
            let y1 = (((y + 1) as f32 * sy) as u32).min(page.height);
            let mut sum = 0u32;
            let mut n = 0u32;
            for yy in y0..y1.max(y0 + 1) {
                for xx in x0..x1.max(x0 + 1) {
                    if xx < page.width && yy < page.height {
                        sum += page.pixels[(yy * page.width + xx) as usize] as u32;
                        n += 1;
                    }
                }
            }
            out[(y * w + x) as usize] = if n > 0 { (sum / n) as u8 } else { 255 };
        }
    }
    Page {
        width: w,
        height: h,
        pixels: out,
    }
}

/// Binary PBM (P4): 1 bit per pixel, 1 = black. Opens in viewers and can be
/// fed to a raster stage later.
pub fn save_pbm(page: &Page, path: &std::path::Path) -> Result<(), String> {
    let mut out = Vec::with_capacity((page.width * page.height / 8 + 64) as usize);
    out.extend_from_slice(format!("P4\n{} {}\n", page.width, page.height).as_bytes());
    for y in 0..page.height {
        let mut byte = 0u8;
        let mut bits = 0;
        for x in 0..page.width {
            let v = page.pixels[(y * page.width + x) as usize];
            byte = (byte << 1) | if v < 140 { 1 } else { 0 };
            bits += 1;
            if bits == 8 {
                out.push(byte);
                byte = 0;
                bits = 0;
            }
        }
        if bits > 0 {
            out.push(byte << (8 - bits));
        }
    }
    std::fs::write(path, out).map_err(|e| format!("Не удалось сохранить файл: {e}"))
}

/// A PNG of the page at the resolution it was rendered at. This is what the
/// capsule writes when the printer itself cannot take paper: the sheet can be
/// looked at now and printed from any viewer once the machine is repaired.
pub fn save_png(page: &Page, path: &std::path::Path) -> Result<(), String> {
    let image = image::GrayImage::from_raw(page.width, page.height, page.pixels.clone())
        .ok_or_else(|| "Не удалось собрать картинку страницы".to_string())?;
    image
        .save(path)
        .map_err(|e| format!("Не удалось сохранить файл: {e}"))
}

// ---------- Printing through the installed queue (GDI) ----------

type Hdc = *mut c_void;
type Hfont = *mut c_void;

#[repr(C)]
struct DocInfoW {
    cb_size: i32,
    doc_name: *const u16,
    output: *const u16,
    datatype: *const u16,
    fw_type: u32,
}

/// The public part of Windows DEVMODEW (220 bytes). The driver may append its
/// own private bytes; the buffer is sized by DocumentPropertiesW.
#[repr(C)]
#[derive(Clone, Copy)]
struct DevModeW {
    device_name: [u16; 32],
    spec_version: u16,
    driver_version: u16,
    size: u16,
    driver_extra: u16,
    fields: u32,
    orientation: i16,
    paper_size: i16,
    paper_length: i16,
    paper_width: i16,
    scale: i16,
    copies: i16,
    default_source: i16,
    print_quality: i16,
    color: i16,
    duplex: i16,
    y_resolution: i16,
    tt_option: i16,
    collate: i16,
    form_name: [u16; 32],
    log_pixels: u16,
    bits_per_pel: u32,
    pels_width: u32,
    pels_height: u32,
    nup: u32,
    display_frequency: u32,
    icm_method: u32,
    icm_intent: u32,
    media_type: u32,
    dither_type: u32,
    reserved1: u32,
    reserved2: u32,
    panning_width: u32,
    panning_height: u32,
}

const DM_PAPERSIZE: u32 = 0x0000_0002;
const DM_ORIENTATION: u32 = 0x0000_0001;
const DMORIENT_PORTRAIT: i16 = 1;

#[link(name = "gdi32")]
extern "system" {
    fn CreateDCW(driver: *const u16, device: *const u16, port: *const u16, dm: *const c_void) -> Hdc;
    fn DeleteDC(hdc: Hdc) -> i32;
    fn StartDocW(hdc: Hdc, di: *const DocInfoW) -> i32;
    fn EndDoc(hdc: Hdc) -> i32;
    fn StartPage(hdc: Hdc) -> i32;
    fn EndPage(hdc: Hdc) -> i32;
    fn TextOutW(hdc: Hdc, x: i32, y: i32, text: *const u16, count: i32) -> i32;
    fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
    fn SetTextColor(hdc: Hdc, color: u32) -> u32;
    fn GetDeviceCaps(hdc: Hdc, index: i32) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_family: u32,
        face: *const u16,
    ) -> Hfont;
    fn SelectObject(hdc: Hdc, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
    fn AbortDoc(hdc: Hdc) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ask the driver for its default DEVMODE, then set the paper picked in the
/// window. An empty vector means "let the driver use its own default".
fn devmode_for(paper: Paper) -> Vec<u8> {
    let base = std::mem::size_of::<DevModeW>();
    let mut buf = vec![0u8; base];
    let dm = buf.as_mut_ptr() as *mut DevModeW;
    unsafe {
        (*dm).size = base as u16;
        (*dm).fields = DM_PAPERSIZE | DM_ORIENTATION;
        (*dm).paper_size = paper.dm_paper();
        (*dm).orientation = DMORIENT_PORTRAIT;
    }
    buf
}

/// Print plain text through the Windows print queue, so the installed driver
/// does the rasterising and talking to the printer. The paper chosen in the
/// window goes into the job, and long text continues onto further pages.
pub fn print_text(
    printer: &str,
    lines: &[String],
    margin_mm: f32,
    font_pt: f32,
    paper: Paper,
) -> Result<(), String> {
    print_text_to(printer, lines, margin_mm, font_pt, paper, None)
}

/// Same job, but optionally written to a file instead of a physical printer.
/// Used by the built-in self-test with the "Microsoft Print to PDF" queue.
pub fn print_text_to(
    printer: &str,
    lines: &[String],
    margin_mm: f32,
    font_pt: f32,
    paper: Paper,
    output: Option<&std::path::Path>,
) -> Result<(), String> {
    static NEVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    print_text_with(
        printer,
        lines,
        margin_mm,
        font_pt,
        paper,
        output,
        &NEVER,
        &mut |_, _| {},
    )
}

/// The queue job with a cancel switch and a progress report, so the window can
/// stay alive while the spooler works. `cancel` is read between pages; a job
/// that is stopped is aborted in the spooler, not left half-written.
pub fn print_text_with(
    printer: &str,
    lines: &[String],
    margin_mm: f32,
    font_pt: f32,
    paper: Paper,
    output: Option<&std::path::Path>,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    progress("Открываю очередь печати", 0.02);
    let driver = wide("WINSPOOL");
    let device = wide(printer);
    let mut devmode = devmode_for(paper);
    let dm_ptr = if devmode.is_empty() {
        std::ptr::null()
    } else {
        devmode.as_ptr() as *const c_void
    };
    let hdc = unsafe { CreateDCW(driver.as_ptr(), device.as_ptr(), std::ptr::null(), dm_ptr) };
    if hdc.is_null() {
        return Err(format!(
            "Не удалось открыть очередь «{printer}». Проверьте, что она установлена и не занята."
        ));
    }
    let doc_name = wide("Капсула LBP-810");
    let output_wide = output.map(|p| wide(&p.display().to_string()));
    let info = DocInfoW {
        cb_size: std::mem::size_of::<DocInfoW>() as i32,
        doc_name: doc_name.as_ptr(),
        output: output_wide
            .as_ref()
            .map(|w| w.as_ptr())
            .unwrap_or(std::ptr::null()),
        datatype: std::ptr::null(),
        fw_type: 0,
    };
    unsafe {
        if StartDocW(hdc, &info) <= 0 {
            DeleteDC(hdc);
            return Err("Система отклонила задание печати.".into());
        }
        let dpi = GetDeviceCaps(hdc, 90).max(300) as f32;
        let px = font_pt * dpi / 72.0;
        let face = wide("Arial");
        let font = CreateFontW(
            -(px as i32),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            204,
            0,
            0,
            0,
            0,
            face.as_ptr(),
        );
        let old = if font.is_null() {
            std::ptr::null_mut()
        } else {
            SelectObject(hdc, font)
        };
        SetBkMode(hdc, 1);
        SetTextColor(hdc, 0x0000_0000);
        let margin = (margin_mm / 25.4 * dpi) as i32;
        let line_h = (px * 1.45) as i32;
        let (_, paper_h) = paper.mm();
        let usable = paper_h / 25.4 * dpi - 2.0 * margin as f32;
        let per_page = (usable / line_h as f32).floor().max(1.0) as usize;
        let pages = (lines.len() + per_page - 1) / per_page.max(1);

        let mut start = 0usize;
        let mut page = 0usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                AbortDoc(hdc);
                DeleteDC(hdc);
                return Err("Печать отменена.".into());
            }
            page += 1;
            progress(
                &format!("Отдаю очередь страницу {page} из {pages}"),
                0.05 + 0.9 * (page as f32 / pages.max(1) as f32),
            );
            StartPage(hdc);
            let mut y = margin;
            let end = (start + per_page).min(lines.len());
            for line in &lines[start..end] {
                if !line.is_empty() {
                    let text: Vec<u16> = line.encode_utf16().collect();
                    TextOutW(hdc, margin, y, text.as_ptr(), text.len() as i32);
                }
                y += line_h;
            }
            EndPage(hdc);
            start = end;
            if start >= lines.len() {
                break;
            }
        }

        if !old.is_null() {
            SelectObject(hdc, old);
        }
        if !font.is_null() {
            DeleteObject(font);
        }
        progress("Закрываю задание", 0.97);
        let ok = EndDoc(hdc);
        DeleteDC(hdc);
        if ok <= 0 {
            return Err("Задание не принято очередью печати.".into());
        }
    }
    Ok(())
}

// ---------- Printing a laid-out page (pictures) through the queue ----------

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels: i32,
    y_pels: i32,
    used: u32,
    important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colours: [u32; 1],
}

const HORZRES: i32 = 8;
const VERTRES: i32 = 10;

#[link(name = "gdi32")]
extern "system" {
    fn StretchDIBits(
        hdc: Hdc,
        x_dest: i32,
        y_dest: i32,
        w_dest: i32,
        h_dest: i32,
        x_src: i32,
        y_src: i32,
        w_src: i32,
        h_src: i32,
        bits: *const c_void,
        info: *const BitmapInfo,
        usage: u32,
        rop: u32,
    ) -> i32;
}

const SRCCOPY: u32 = 0x00CC_0020;

/// Print pages that were already laid out, one device page each.
///
/// This is the path for a Word document sent to a queue that is not the
/// LBP-810: the page is a picture at this point, so the driver receives exactly
/// what the window shows instead of a re-flow of plain text.
pub fn print_pages(
    queue: &str,
    pages: &[Page],
    paper: Paper,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    if pages.is_empty() {
        return Err("Нет ни одной страницы для печати.".into());
    }
    progress("Открываю очередь печати", 0.02);
    let driver = wide("WINSPOOL");
    let device = wide(queue);
    let devmode = devmode_for(paper);
    let hdc = unsafe {
        CreateDCW(
            driver.as_ptr(),
            device.as_ptr(),
            std::ptr::null(),
            devmode.as_ptr() as *const c_void,
        )
    };
    if hdc.is_null() {
        return Err(format!(
            "Не удалось открыть очередь «{queue}». Проверьте, что она установлена и не занята."
        ));
    }
    let doc_name = wide("Капсула LBP-810");
    let info = DocInfoW {
        cb_size: std::mem::size_of::<DocInfoW>() as i32,
        doc_name: doc_name.as_ptr(),
        output: std::ptr::null(),
        datatype: std::ptr::null(),
        fw_type: 0,
    };
    unsafe {
        if StartDocW(hdc, &info) <= 0 {
            DeleteDC(hdc);
            return Err("Система отклонила задание печати.".into());
        }
        let dest_w = GetDeviceCaps(hdc, HORZRES).max(1);
        let dest_h = GetDeviceCaps(hdc, VERTRES).max(1);
        let total = pages.len();
        for (index, page) in pages.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                AbortDoc(hdc);
                DeleteDC(hdc);
                return Err("Печать отменена.".into());
            }
            progress(
                &format!("Отдаю очередь страницу {} из {total}", index + 1),
                0.05 + 0.9 * (index as f32 / total as f32),
            );
            // 24-bit BGR, bottom-up: what StretchDIBits expects for BI_RGB.
            let mut bits = vec![0u8; (page.width * page.height * 3) as usize];
            for y in 0..page.height {
                let src_row = (page.height - 1 - y) as usize * page.width as usize;
                let dst_row = y as usize * page.width as usize * 3;
                for x in 0..page.width as usize {
                    let v = page.pixels[src_row + x];
                    bits[dst_row + x * 3] = v;
                    bits[dst_row + x * 3 + 1] = v;
                    bits[dst_row + x * 3 + 2] = v;
                }
            }
            let bmi = BitmapInfo {
                header: BitmapInfoHeader {
                    size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    width: page.width as i32,
                    height: page.height as i32,
                    planes: 1,
                    bit_count: 24,
                    compression: 0,
                    size_image: page.width * page.height * 3,
                    x_pels: 0,
                    y_pels: 0,
                    used: 0,
                    important: 0,
                },
                colours: [0],
            };
            StartPage(hdc);
            StretchDIBits(
                hdc,
                0,
                0,
                dest_w,
                dest_h,
                0,
                0,
                page.width as i32,
                page.height as i32,
                bits.as_ptr() as *const c_void,
                &bmi,
                0,
                SRCCOPY,
            );
            EndPage(hdc);
        }
        progress("Закрываю задание", 0.97);
        let ok = EndDoc(hdc);
        DeleteDC(hdc);
        if ok <= 0 {
            return Err("Задание не принято очередью печати.".into());
        }
    }
    Ok(())
}

// ---------- Opening a text document ----------

#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        flags: u32,
        bytes: *const u8,
        len: i32,
        out: *mut u16,
        out_len: i32,
    ) -> i32;
}

/// Read a text file the way Windows programs usually save one: UTF-8, UTF-16
/// with a byte-order mark, or the Russian ANSI code page 1251.
pub fn read_text_file(path: &std::path::Path) -> Result<String, String> {
    const MAX: u64 = 4 * 1024 * 1024;
    let meta = std::fs::metadata(path).map_err(|e| format!("Не удалось открыть файл: {e}"))?;
    if meta.len() > MAX {
        return Err("Файл больше 4 МБ — откройте его в текстовом редакторе и напечатайте оттуда.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Не удалось прочитать файл: {e}"))?;
    if bytes.is_empty() {
        return Err("Файл пустой.".into());
    }
    if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Ok(String::from_utf16_lossy(&units).replace("\r\n", "\n"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xef && bytes[1] == 0xbb && bytes[2] == 0xbf {
        return Ok(String::from_utf8_lossy(&bytes[3..]).replace("\r\n", "\n"));
    }
    if bytes.starts_with(b"%PDF") {
        return Err(
            "Это PDF, а не текст. Откройте его в программе, которая умеет печатать PDF, — очередь «Canon LBP-810» уже есть в списке принтеров Windows."
                .into(),
        );
    }
    // A few control bytes mean a binary file (a picture, an archive, a document
    // format); printing its bytes as text would only waste paper.
    let odd = bytes
        .iter()
        .filter(|b| **b < 0x09 || (**b > 0x0d && **b < 0x20))
        .count();
    if odd * 100 > bytes.len().max(1) * 2 {
        return Err(
            "Похоже, это не текстовый файл. Поддерживаются .txt в UTF-8, UTF-16 или Windows-1251."
                .into(),
        );
    }
    if let Ok(text) = std::str::from_utf8(&bytes) {
        return Ok(text.replace("\r\n", "\n"));
    }
    // Not UTF-8: most Russian text files from that era are code page 1251.
    let need = unsafe {
        MultiByteToWideChar(1251, 0, bytes.as_ptr(), bytes.len() as i32, std::ptr::null_mut(), 0)
    };
    if need <= 0 {
        return Err("Не удалось определить кодировку файла.".into());
    }
    let mut out = vec![0u16; need as usize];
    unsafe {
        MultiByteToWideChar(
            1251,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            out.as_mut_ptr(),
            need,
        );
    }
    Ok(String::from_utf16_lossy(&out).replace("\r\n", "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(name)
    }

    #[test]
    fn reads_utf8_text_and_normalises_line_endings() {
        let path = temp("necromant-utf8.txt");
        std::fs::write(&path, "Первая строка\r\nВторая\r\n").unwrap();
        let text = read_text_file(&path).unwrap();
        assert_eq!(text, "Первая строка\nВторая\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reads_utf8_with_bom() {
        let path = temp("necromant-bom.txt");
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend_from_slice("Привет".as_bytes());
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read_text_file(&path).unwrap(), "Привет");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reads_utf16le_with_bom() {
        let path = temp("necromant-utf16.txt");
        let mut bytes = vec![0xff, 0xfe];
        for u in "Привет".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read_text_file(&path).unwrap(), "Привет");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn falls_back_to_code_page_1251() {
        let path = temp("necromant-1251.txt");
        // "Привет" in Windows-1251.
        std::fs::write(&path, [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]).unwrap();
        assert_eq!(read_text_file(&path).unwrap(), "Привет");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn refuses_pdf_and_binary_files() {
        let path = temp("necromant-pdf.txt");
        std::fs::write(&path, b"%PDF-1.7\n...").unwrap();
        let err = read_text_file(&path).unwrap_err();
        assert!(err.contains("PDF"));
        std::fs::write(&path, [0x89, b'P', b'N', b'G', 0x00, 0x1a, 0x00, 0x00]).unwrap();
        let err = read_text_file(&path).unwrap_err();
        assert!(err.contains("не текстовый"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn writes_a_png_sheet() {
        let page = Page {
            width: 6,
            height: 4,
            pixels: vec![255; 24],
        };
        let path = temp("necromant-page.png");
        save_png(&page, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
        assert_eq!((img.width(), img.height()), (6, 4));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn devmode_has_the_windows_size() {
        assert_eq!(std::mem::size_of::<DevModeW>(), 220);
        assert_eq!(Paper::A4.dm_paper(), 9);
        assert_eq!(Paper::Letter.dm_paper(), 1);
        assert_eq!(Paper::Legal.dm_paper(), 5);
    }
}

pub fn sample_text() -> String {
    "Проверка печати Canon LBP-810\n\n\
Некромант подготовил эту страницу.\n\
Драйвер, установленный в системе, превращает её в команды принтера.\n\n\
Если вы читаете это на бумаге, значит связка работает:\n\
программа, очередь Windows, драйвер, принтер.\n\n\
Параметры страницы: A4, поля 12 мм.\n\
Разрешение задаёт драйвер: 600 или 300 dpi — оба есть в его ресурсах.\n\
Шрифт: Arial, 10,5 пункта.\n\n\
Проверочная строка: 0123456789\n\
Проверочная строка: ABCDEFGHIJKLMNOPQRSTUVWXYZ\n\
Проверочная строка: абвгдеёжзийклмнопрстуфхцчшщъыьэюя\n"
        .to_string()
}

/// The same sheet in English: it is printed on its own without any driver, so
/// the wording has to match the language of the window that offers the button.
pub fn sample_text_en() -> String {
    "Canon LBP-810 test page\n\n\
Necromant prepared this page.\n\
The driver installed in Windows turns it into the printer's own commands.\n\n\
If you are reading this on paper, the whole chain works:\n\
the program, the Windows queue, the driver and the printer.\n\n\
Page: A4, 12 mm margins.\n\
Resolution comes from the driver: 600 or 300 dpi — both are in its resources.\n\
Font: Arial, 10.5 pt.\n\n\
Test line: 0123456789\n\
Test line: ABCDEFGHIJKLMNOPQRSTUVWXYZ\n\
Test line: abcdefghijklmnopqrstuvwxyz\n"
        .to_string()
}
