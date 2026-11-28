//! Turning a PDF page into pictures the capsule can print.
//!
//! Every modern program on Windows can print to PDF, and Word exports a
//! document to PDF with exactly the layout it shows on screen. Windows also
//! carries a PDF reader of its own (`Windows.Data.Pdf`, the one the built-in
//! viewer uses), so no PDF library is shipped here: the small script from
//! `assets/pdf_render.ps1` asks Windows to draw each page at 600 dpi and the
//! capsule turns those pixels into printer dots.
//!
//! The page is drawn at its real size: a sheet of A4 becomes 4960 × 7015 dots,
//! exactly the sheet the CAPT page block describes (MECHANICS.md §27.2), so
//! text keeps the size and the margins Word gave it.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SCRIPT: &str = include_str!("../assets/pdf_render.ps1");
/// A twenty-page document renders in a few seconds per page; the limit only
/// exists so a broken file cannot hang the worker for ever.
const RENDER_TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Clone, Debug)]
pub struct PageFile {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

fn quote(value: &str) -> String {
    value.replace('\'', "''")
}

pub fn script_path() -> PathBuf {
    crate::sys::app_dir().join("tools").join("pdf_render.ps1")
}

fn ensure_script() -> Result<PathBuf, String> {
    let path = script_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    }
    // PowerShell 5.1 reads a .ps1 without a byte-order mark as ANSI and would
    // garble the Russian lines, so exactly one mark is written.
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

/// A render that is still running: the script writes page after page, so the
/// first sheet can go to the printer while the rest of the document is drawn.
pub struct Live {
    child: std::process::Child,
    lines: std::io::BufReader<std::process::ChildStdout>,
    dir: PathBuf,
    pub count: usize,
    got: usize,
    started: Instant,
    stderr: std::sync::Arc<std::sync::Mutex<String>>,
    err_thread: Option<std::thread::JoinHandle<()>>,
}

impl Live {
    /// One line from the renderer, decoded leniently: PowerShell writes its
    /// Russian text in the console code page, and a strict UTF-8 read fails on
    /// the first such line even though the markers are plain ASCII.
    fn read_line(&mut self) -> std::io::Result<Option<String>> {
        use std::io::BufRead;
        let mut bytes = Vec::new();
        let read = self.lines.read_until(b'\n', &mut bytes)?;
        if read == 0 {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&bytes).trim_end().to_string()))
    }

    /// The next finished page, blocking until the renderer gets to it.
    pub fn next(&mut self) -> Result<PageFile, String> {
        loop {
            if self.started.elapsed() > RENDER_TIMEOUT {
                let _ = self.child.kill();
                return Err("Отрисовка страниц не уложилась в отведённое время.".into());
            }
            let line = match self.read_line() {
                Ok(Some(line)) => line,
                Ok(None) => {
                    let _ = self.child.wait();
                    let err = self
                        .stderr
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    return Err(if err.trim().is_empty() {
                        format!(
                            "Отрисовщик закрылся, отдав {} из {} страниц.",
                            self.got, self.count
                        )
                    } else {
                        format!("Отрисовщик остановился: {}", err.trim())
                    });
                }
                Err(e) => return Err(format!("Не удалось прочитать ответ отрисовщика: {e}")),
            };
            if let Some(rest) = line.strip_prefix("RENDER|page|") {
                let f: Vec<&str> = rest.split('|').collect();
                if f.len() >= 3 {
                    let index: usize = f[0].parse().unwrap_or(self.got + 1);
                    let width: u32 = f[1].parse().unwrap_or(0);
                    let height: u32 = f[2].parse().unwrap_or(0);
                    self.got = index;
                    return Ok(PageFile {
                        path: self.dir.join(format!("page-{index:03}.png")),
                        width,
                        height,
                    });
                }
            } else if let Some(text) = line.strip_prefix("RENDER|err|") {
                let _ = self.child.kill();
                return Err(text.to_string());
            }
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if self.got < self.count {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(handle) = self.err_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Start rendering and return as soon as the page count is known.
pub fn start(pdf: &Path, dir: &Path, dpi: u32) -> Result<Live, String> {
    let mut live = spawn(pdf, dir, dpi)?;
    // The script announces the page count before it draws anything.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if Instant::now() > deadline {
            return Err("Отрисовщик не сообщил число страниц.".into());
        }
        let line = match live.read_line() {
            Ok(Some(line)) => line,
            Ok(None) => return Err("Отрисовщик закрылся до начала работы.".into()),
            Err(e) => return Err(format!("Ответ отрисовщика не читается: {e}")),
        };
        if let Some(rest) = line.strip_prefix("RENDER|pages|") {
            live.count = rest.trim().parse().unwrap_or(0);
            if live.count == 0 {
                return Err("В задании не оказалось страниц.".into());
            }
            return Ok(live);
        }
        if let Some(err) = line.strip_prefix("RENDER|err|") {
            return Err(err.to_string());
        }
    }
}

/// Render every page of `pdf` into `dir` as `page-001.png`, and so on.
pub fn render(pdf: &Path, dir: &Path, dpi: u32) -> Result<Vec<PageFile>, String> {
    let mut live = start(pdf, dir, dpi)?;
    let count = live.count;
    let mut pages = Vec::with_capacity(count);
    for _ in 0..count {
        pages.push(live.next()?);
    }
    Ok(pages)
}

fn spawn(pdf: &Path, dir: &Path, dpi: u32) -> Result<Live, String> {
    use std::io::BufRead;
    let script = ensure_script()?;
    let pdf = crate::sys::absolute(pdf);
    let dir = crate::sys::absolute(dir);
    let dir = dir.as_path();
    std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку страниц: {e}"))?;
    let command = format!(
        "& '{}' -Pdf '{}' -OutDir '{}' -Dpi {}",
        quote(&script.display().to_string()),
        quote(&pdf.display().to_string()),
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
    let out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let sink = stderr.clone();
    let err_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(p) = err_pipe.as_mut() {
            use std::io::Read;
            let _ = p.read_to_string(&mut buf);
        }
        if let Ok(mut slot) = sink.lock() {
            *slot = buf;
        }
    });
    let Some(out_pipe) = out_pipe else {
        return Err("Отрисовщик не отдал вывод.".into());
    };
    Ok(Live {
        child,
        lines: std::io::BufReader::new(out_pipe),
        dir: dir.to_path_buf(),
        count: 0,
        got: 0,
        started: Instant::now(),
        stderr,
        err_thread: Some(err_thread),
    })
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
                    pages.push(PageFile {
                        path: dir.join(format!("page-{index:03}.png")),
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
            "Отрисовка задания не уложилась в четыре минуты. Файл задания остался — \
             его можно попробовать ещё раз или убрать."
                .into(),
        );
    }
    if let Some(e) = error {
        return Err(format!("Windows не смогла прочитать задание: {e}"));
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
    fn the_script_asks_windows_for_a_pdf_page() {
        assert!(SCRIPT.contains("Windows.Data.Pdf"));
        assert!(SCRIPT.contains("RenderToStreamAsync"));
        assert!(SCRIPT.contains("Get-PngSize"));
        assert!(SCRIPT.contains("RENDER|page|"));
    }

    #[test]
    fn pages_are_read_from_the_marker_lines() {
        let dir = std::env::temp_dir().join("necromant-pdf-test");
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

    #[test]
    fn a_render_without_pages_is_an_error() {
        let err = parse_render("RENDER|err|нет файла", "", Path::new("."), false).unwrap_err();
        assert!(err.contains("нет файла"), "{err}");
    }
}
