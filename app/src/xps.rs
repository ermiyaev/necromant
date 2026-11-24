//! Turning a spooled XPS page into pictures the capsule can print.
//!
//! Windows already carries an XPS reader and a renderer (WPF). Rather than
//! shipping a PDF/XPS rasteriser, the capsule writes the small script from
//! `assets/xps_render.ps1` next to its own files and asks Windows to render the
//! pages at 600 dpi. The result is one PNG per page, exactly the sheet the
//! original driver would have printed.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SCRIPT: &str = include_str!("../assets/xps_render.ps1");
/// A four-page letter with pictures renders in a few seconds; three minutes is
/// only there so a broken job cannot hang the worker for ever.
const RENDER_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone, Debug)]
pub struct PageFile {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

fn quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// Write the renderer next to the program so a failure can be looked at.
pub fn script_path() -> PathBuf {
    crate::sys::app_dir().join("tools").join("xps_render.ps1")
}

fn ensure_script() -> Result<PathBuf, String> {
    let path = script_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    }
    // PowerShell 5.1 reads a .ps1 without a byte-order mark as ANSI and would
    // garble the Russian lines, so exactly one mark is written. The asset may
    // already carry one.
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    let body = SCRIPT.strip_prefix('\u{feff}').unwrap_or(SCRIPT);
    bytes.extend_from_slice(body.as_bytes());
    let same = std::fs::read(&path)
        .map(|old| old == bytes)
        .unwrap_or(false);
    if !same {
        std::fs::write(&path, bytes).map_err(|e| format!("Не удалось записать отрисовщик: {e}"))?;
    }
    Ok(path)
}

/// Render every page of `xps` into `dir` as `page-001.png`, and so on.
pub fn render(xps: &Path, dir: &Path, dpi: u32) -> Result<Vec<PageFile>, String> {
    let script = ensure_script()?;
    let xps = crate::sys::absolute(xps);
    let dir = crate::sys::absolute(dir);
    let dir = dir.as_path();
    std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку страниц: {e}"))?;
    let command = format!(
        "& '{}' -Package '{}' -OutDir '{}' -Dpi {}",
        quote(&script.display().to_string()),
        quote(&xps.display().to_string()),
        quote(&dir.display().to_string()),
        dpi
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &command,
    ])
    .creation_flags(CREATE_NO_WINDOW)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("PowerShell не запустился: {e}"))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let started = Instant::now();
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() > RENDER_TIMEOUT {
                    let _ = child.kill();
                    timed_out = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(_) => break,
        }
    }
    let stdout = String::from_utf8_lossy(&reader.join().unwrap_or_default()).to_string();
    let stderr = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).to_string();
    parse_render(&stdout, &stderr, dir, timed_out)
}

fn parse_render(
    stdout: &str,
    stderr: &str,
    dir: &Path,
    timed_out: bool,
) -> Result<Vec<PageFile>, String> {
    let mut pages = Vec::new();
    let mut error: Option<String> = None;
    let mut ok = false;
    for line in stdout.lines() {
        let line = line.trim();
        let Some(body) = line.strip_prefix("RENDER|") else {
            continue;
        };
        let parts: Vec<&str> = body.split('|').collect();
        match parts.first().copied().unwrap_or("") {
            "page" => {
                let index = parts.get(1).and_then(|v| v.parse::<u32>().ok());
                let width = parts.get(2).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                let height = parts.get(3).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                if let Some(index) = index {
                    let path = dir.join(format!("page-{index:03}.png"));
                    pages.push(PageFile {
                        path,
                        width,
                        height,
                    });
                }
            }
            "err" => error = Some(parts.get(1).unwrap_or(&"неизвестная ошибка").to_string()),
            "ok" => ok = true,
            _ => {}
        }
    }
    if timed_out {
        return Err(
            "Отрисовка задания не уложилась в три минуты. Задание осталось в очереди — \
             его можно попробовать ещё раз или снять."
                .into(),
        );
    }
    if let Some(e) = error {
        return Err(format!("Windows не смогла прочитать страницу задания: {e}"));
    }
    if pages.is_empty() || !ok {
        let tail: String = stderr.lines().rev().take(2).collect::<Vec<_>>().join(" ");
        return Err(format!(
            "Windows не отдала ни одной страницы из задания.{}{}",
            if tail.is_empty() { "" } else { " " },
            tail.trim()
        ));
    }
    for page in &pages {
        if !page.path.is_file() {
            return Err(format!("Страница {} не сохранилась.", page.path.display()));
        }
    }
    pages.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_reads_cyrillic_and_renders_pages() {
        assert!(SCRIPT.contains("XpsDocument"));
        assert!(SCRIPT.contains("RenderTargetBitmap"));
        assert!(SCRIPT.contains("pages|"));
        assert!(SCRIPT.contains("Страница"));
    }

    #[test]
    fn a_render_without_pages_is_an_error() {
        let err = parse_render("RENDER|pages|1\nRENDER|err|нет файла", "", Path::new("."), false)
            .unwrap_err();
        assert!(err.contains("нет файла"), "{err}");
    }

    #[test]
    fn pages_are_read_from_the_marker_lines() {
        let dir = std::env::temp_dir().join("necromant-xps-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("page-001.png"), b"png").unwrap();
        let pages = parse_render(
            "RENDER|pages|1\nRENDER|page|1|4961|7016\nRENDER|ok",
            "",
            &dir,
            false,
        )
        .unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].width, 4961);
        assert_eq!(pages[0].height, 7016);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
