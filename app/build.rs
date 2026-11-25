// The app's mark is the same artwork as the Android icon: concept 3, the
// printer with a printed sheet. Windows only knows how to show an icon that
// lives *inside* the executable, so this script turns assets/icon.png into a
// multi-size .ico, compiles a two-line resource script with the Windows SDK's
// rc.exe and links the result into the program. The same .ico bytes are
// embedded with include_bytes! so the tray can load them without any extra
// file. assets/printer.png stays as the hero picture on the main screen.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.png");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let ico = match make_icon() {
        Some(bytes) => bytes,
        None => return,
    };
    let ico_path = out.join("app.ico");
    if std::fs::write(&ico_path, &ico).is_err() {
        return;
    }
    // 1 ICON: resource id 1, no name, no language — what Explorer looks for.
    let rc_path = out.join("app.rc");
    let res_path = out.join("app.res");
    let quoted = ico_path.display().to_string().replace('\\', "\\\\");
    if std::fs::write(&rc_path, format!("1 ICON \"{quoted}\"\n")).is_err() {
        return;
    }
    let Some(rc) = find_rc() else {
        // Without the SDK the program still builds, it just keeps the plain
        // Windows icon in Explorer.
        println!("cargo:warning=rc.exe not found, the .exe icon is left empty");
        return;
    };
    let ok = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    } else {
        println!("cargo:warning=rc.exe failed, the .exe icon is left empty");
    }
}

/// The mark with its empty transparent margin cut off.
fn cropped() -> Option<image::RgbaImage> {
    let full = image::open("assets/icon.png").ok()?.to_rgba8();
    let (w, h) = full.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for (x, y, px) in full.enumerate_pixels() {
        if px[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image())
}

fn make_icon() -> Option<Vec<u8>> {
    let photo = cropped()?;
    // Icons are square; the machine is wider than it is tall, so centre it on
    // a transparent square with a little air around it.
    let side = ((photo.width().max(photo.height()) as f32) * 1.06).ceil() as u32;
    let mut square = image::RgbaImage::from_pixel(side, side, image::Rgba([0, 0, 0, 0]));
    let ox = ((side - photo.width()) / 2) as i64;
    let oy = ((side - photo.height()) / 2) as i64;
    image::imageops::overlay(&mut square, &photo, ox, oy);

    // Every size Windows asks for: 16 in the title bar and the tray, 256 in
    // Explorer's large view.
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let mut images: Vec<(u32, Vec<u8>)> = Vec::new();
    for s in sizes {
        let small = image::imageops::resize(&square, s, s, image::imageops::FilterType::Lanczos3);
        images.push((s, dib(&small)));
    }
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // 1 = icon
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (s, data) in &images {
        out.push(if *s >= 256 { 0 } else { *s as u8 });
        out.push(if *s >= 256 { 0 } else { *s as u8 });
        out.push(0); // palette size
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend_from_slice(&data);
    }
    Some(out)
}

/// One icon image in the old bitmap form Windows expects: a header, the
/// pixels bottom-up as BGRA, then the 1-bit transparency mask.
fn dib(img: &image::RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let mask_row = w.div_ceil(32) * 4;
    let mut out: Vec<u8> = Vec::with_capacity((40 + w * h * 4 + mask_row * h) as usize);
    out.extend_from_slice(&40u32.to_le_bytes()); // header size
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes()); // pixels + mask
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(w * h * 4).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // dpi, colours used, colours important
    for y in (0..h).rev() {
        for x in 0..w {
            let p = img.get_pixel(x, y);
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    for y in (0..h).rev() {
        let mut row = vec![0u8; mask_row as usize];
        for x in 0..w {
            if img.get_pixel(x, y)[3] < 128 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// The resource compiler ships with the Windows SDK, in a folder whose name is
/// the SDK version; the newest one wins. RC_EXE overrides the search.
fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RC_EXE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let roots = [
        "C:\\Program Files (x86)\\Windows Kits\\10\\bin",
        "C:\\Program Files\\Windows Kits\\10\\bin",
    ];
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for version in versions.iter().rev() {
            for arch in ["x64", "x86"] {
                let candidate = version.join(arch).join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
