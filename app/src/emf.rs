//! A page that another program left in the Windows queue.
//!
//! The queue for the LBP-810 runs on a version 3 (GDI) driver — the driver's
//! `MajorVersion` is 3 and its INF has no `XpsDrv` entry — so a job held on
//! pause is stored as an EMF metafile, not as an XPS package. Windows can play
//! such a metafile back into a bitmap without the printer driver: that is what
//! this module does, at 600 dots per inch, one page at a time.
//!
//! A multi-page job is one file with several `EMR_HEADER` records in a row, so
//! the file is split at every header before it is played.

use crate::print::Page;
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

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

#[link(name = "gdi32")]
extern "system" {
    fn SetEnhMetaFileBits(size: u32, bits: *const u8) -> *mut c_void;
    fn DeleteEnhMetaFile(hemf: *mut c_void) -> i32;
    fn GetEnhMetaFileHeader(hemf: *mut c_void, size: u32, buffer: *mut u8) -> u32;
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn CreateDIBSection(
        hdc: *mut c_void,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn PlayEnhMetaFile(hdc: *mut c_void, hemf: *mut c_void, rect: *const Rect) -> i32;
    fn GdiFlush() -> i32;
    fn CreateSolidBrush(colour: u32) -> *mut c_void;
    fn FillRect(hdc: *mut c_void, rect: *const Rect, brush: *mut c_void) -> i32;
}

const EMR_HEADER: u32 = 1;
const EMR_EOF: u32 = 14;

/// The metafile's frame in hundredths of a millimetre, read from the header:
/// `rclFrame` sits at bytes 24…40 of `ENHMETAHEADER`.
fn frame_mm(header: &[u8]) -> Option<(f32, f32)> {
    if header.len() < 40 {
        return None;
    }
    let read = |at: usize| i32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    let (left, top, right, bottom) = (read(24), read(28), read(32), read(36));
    let w = (right - left) as f32 / 100.0;
    let h = (bottom - top) as f32 / 100.0;
    if w > 1.0 && h > 1.0 {
        Some((w, h))
    } else {
        None
    }
}

/// Cut one spool file into the pages it holds. Every page starts with an
/// `EMR_HEADER`; a page ends after its `EMR_EOF` record.
pub fn split_pages(bytes: &[u8]) -> Vec<(usize, usize)> {
    // A spool file can carry a few bytes of its own before the metafile, so the
    // walk starts at the first real header: record type 1 with the " EMF"
    // signature inside it.
    let mut start = 0usize;
    if !(bytes.len() >= 44
        && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == EMR_HEADER
        && &bytes[40..44] == b" EMF")
    {
        let scan = &bytes[..bytes.len().min(4096)];
        match scan
            .windows(44)
            .position(|w| w[0] == 1 && w[1] == 0 && w[2] == 0 && w[3] == 0 && &w[40..44] == b" EMF")
        {
            Some(at) => start = at,
            None => return Vec::new(),
        }
    }
    let mut pages = Vec::new();
    let mut i = start;
    while i + 8 <= bytes.len() {
        let kind = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let size = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        if kind == EMR_HEADER {
            // Walk this page's records up to its EOF.
            let start = i;
            let mut j = i;
            let mut end = None;
            while j + 8 <= bytes.len() {
                let k = u32::from_le_bytes([bytes[j], bytes[j + 1], bytes[j + 2], bytes[j + 3]]);
                let s = u32::from_le_bytes([bytes[j + 4], bytes[j + 5], bytes[j + 6], bytes[j + 7]])
                    as usize;
                if s < 8 || j + s > bytes.len() {
                    break;
                }
                j += s;
                if k == EMR_EOF {
                    end = Some(j);
                    break;
                }
            }
            let end = end.unwrap_or(bytes.len());
            pages.push((start, end));
            if end <= start {
                break;
            }
            i = end;
            continue;
        }
        if size < 8 || i + size > bytes.len() {
            break;
        }
        i += size;
    }
    pages
}

fn render_one(bytes: &[u8], dpi: u32) -> Result<Page, String> {
    if bytes.len() < 8 {
        return Err("Страница задания слишком короткая.".into());
    }
    let hemf = unsafe { SetEnhMetaFileBits(bytes.len() as u32, bytes.as_ptr()) };
    if hemf.is_null() {
        return Err("Windows не смог прочитать страницу задания (EMF).".into());
    }
    let mut header = [0u8; 108];
    let got = unsafe { GetEnhMetaFileHeader(hemf, header.len() as u32, header.as_mut_ptr()) };
    let (w_mm, h_mm) = if got >= 40 {
        frame_mm(&header).unwrap_or((210.0, 297.0))
    } else {
        (210.0, 297.0)
    };
    let width = ((w_mm / 25.4 * dpi as f32).round() as u32).clamp(1, 20_000);
    let height = ((h_mm / 25.4 * dpi as f32).round() as u32).clamp(1, 20_000);

    let info = BitmapInfo {
        header: BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: width as i32,
            height: -(height as i32),
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: width * height * 4,
            x_pels: 0,
            y_pels: 0,
            used: 0,
            important: 0,
        },
        colours: [0],
    };
    let hdc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        unsafe { DeleteEnhMetaFile(hemf) };
        return Err("Windows не выдал память под страницу задания.".into());
    }
    let mut bits: *mut c_void = std::ptr::null_mut();
    let dib = unsafe {
        CreateDIBSection(
            hdc,
            &info,
            0,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if dib.is_null() || bits.is_null() {
        unsafe {
            DeleteDC(hdc);
            DeleteEnhMetaFile(hemf);
        }
        return Err("Windows не выдал память под страницу задания.".into());
    }
    let old = unsafe { SelectObject(hdc, dib) };
    // Paper white first: the metafile only draws ink, it does not paint a page.
    let full = Rect {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    let brush = unsafe { CreateSolidBrush(0x00ff_ffff) };
    unsafe {
        FillRect(hdc, &full, brush);
        DeleteObject(brush);
    }
    let played = unsafe { PlayEnhMetaFile(hdc, hemf, &full) };
    unsafe {
        GdiFlush();
    }
    let mut pixels = vec![255u8; (width * height) as usize];
    if played != 0 {
        let count = (width * height) as usize;
        let raw = unsafe { std::slice::from_raw_parts(bits as *const u8, count * 4) };
        for i in 0..count {
            let b = raw[i * 4] as u32;
            let g = raw[i * 4 + 1] as u32;
            let r = raw[i * 4 + 2] as u32;
            pixels[i] = ((r * 30 + g * 59 + b * 11) / 100) as u8;
        }
    }
    unsafe {
        SelectObject(hdc, old);
        DeleteObject(dib);
        DeleteDC(hdc);
        DeleteEnhMetaFile(hemf);
    }
    if played == 0 {
        return Err("Windows не смог нарисовать страницу задания (EMF).".into());
    }
    Ok(Page {
        width,
        height,
        pixels,
    })
}

/// Every page of a spooled EMF file, drawn at `dpi`.
pub fn render(bytes: &[u8], dpi: u32) -> Result<Vec<Page>, String> {
    let parts = split_pages(bytes);
    if parts.is_empty() {
        return Err("В файле задания нет ни одной страницы EMF.".into());
    }
    let mut pages = Vec::new();
    for (start, end) in parts {
        pages.push(render_one(&bytes[start..end], dpi)?);
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateEnhMetaFileW(
            hdc: *mut c_void,
            file: *const u16,
            rect: *const Rect,
            description: *const u16,
        ) -> *mut c_void;
        fn CloseEnhMetaFile(hdc: *mut c_void) -> *mut c_void;
        fn GetEnhMetaFileBits(hemf: *mut c_void, size: u32, buffer: *mut u8) -> u32;
        fn Rectangle(hdc: *mut c_void, left: i32, top: i32, right: i32, bottom: i32) -> i32;
        fn MoveToEx(hdc: *mut c_void, x: i32, y: i32, old: *mut c_void) -> i32;
        fn LineTo(hdc: *mut c_void, x: i32, y: i32) -> i32;
    }

    /// Build a one-page EMF: a filled black rectangle and a rule, on A4.
    fn sample_emf() -> Vec<u8> {
        let frame = Rect {
            left: 0,
            top: 0,
            right: 21000,
            bottom: 29700,
        };
        let hdc = unsafe {
            CreateEnhMetaFileW(std::ptr::null_mut(), std::ptr::null(), &frame, std::ptr::null())
        };
        assert!(!hdc.is_null());
        let brush = unsafe { CreateSolidBrush(0) };
        let old = unsafe { SelectObject(hdc, brush) };
        unsafe {
            Rectangle(hdc, 200, 200, 900, 600);
            MoveToEx(hdc, 200, 800, std::ptr::null_mut());
            LineTo(hdc, 1200, 800);
            SelectObject(hdc, old);
            DeleteObject(brush);
        }
        let hemf = unsafe { CloseEnhMetaFile(hdc) };
        assert!(!hemf.is_null());
        let size = unsafe { GetEnhMetaFileBits(hemf, 0, std::ptr::null_mut()) };
        assert!(size > 0);
        let mut bytes = vec![0u8; size as usize];
        let written = unsafe { GetEnhMetaFileBits(hemf, size, bytes.as_mut_ptr()) };
        assert!(written > 0);
        unsafe { DeleteEnhMetaFile(hemf) };
        bytes
    }

    #[test]
    fn a_spooled_emf_is_played_back_into_a_page() {
        let bytes = sample_emf();
        let pages = render(&bytes, 150).unwrap();
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        // A4 at 150 dpi: 1240 × 1754 dots.
        assert!((page.width as i64 - 1240).abs() <= 3, "width {}", page.width);
        assert!((page.height as i64 - 1754).abs() <= 3, "height {}", page.height);
        let dark = page.pixels.iter().filter(|v| **v < 128).count();
        assert!(dark > 500, "на странице нет краски: {dark}");
        assert!(
            page.pixels[0] > 200,
            "угол страницы должен остаться бумагой, а не залиться"
        );
    }

    #[test]
    fn several_pages_in_one_file_are_split_at_each_header() {
        let mut bytes = sample_emf();
        let one = bytes.len();
        let second = sample_emf();
        bytes.extend_from_slice(&second);
        let parts = split_pages(&bytes);
        assert_eq!(parts.len(), 2, "две страницы в одном файле задания");
        assert_eq!(parts[0].0, 0);
        assert_eq!(parts[0].1, one);
        assert_eq!(parts[1].0, one);
        let pages = render(&bytes, 100).unwrap();
        assert_eq!(pages.len(), 2);
    }

    #[test]
    fn a_capt_stream_is_not_mistaken_for_a_page() {
        let bytes = [0x00, 0x00, 0xa4, 0x01, 0x02, 0x00, 0x00, 0x00, 0x10, 0x00];
        assert!(split_pages(&bytes).is_empty());
        assert!(render(&bytes, 100).is_err());
    }
}
