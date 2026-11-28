//! Where a page from another program lands.
//!
//! The capsule owns a queue of its own, "Некромант", and that queue is bound to
//! the PDF driver Windows already carries: a port whose name is a file in
//! `%ProgramData%\Necromant-LBP810\port`. Word, Chrome or a PDF viewer printing
//! to «Некромант» leaves a finished PDF there, and this module is the only
//! thing that reads it. Nothing in the spooler is paused and no administrator
//! right is needed to *receive* a page — only the one-time setup needed them.
//!
//! Why not the old route (pause the LBP-810 queue and read its spool folder):
//! that queue runs a 32-bit GDI driver and a 32-bit language monitor from 2007
//! (MECHANICS.md §32), which a 64-bit spooler cannot use at all, and its
//! spooled file is already the CAPT 3 stream the firmware cannot read. The
//! page has to be taken before any printer driver sees it, which is what a
//! queue with a file port does.

use std::path::{Path, PathBuf};

/// Extensions that carry a whole page: PDF (the receiver queue), XPS and EMF
/// (a job saved by hand, or an old queue's spool file).
const PAGE_EXTS: [&str; 5] = ["pdf", "xps", "oxps", "emf", "spl"];

/// The folder the receiver queue writes into. It is shared with the setup
/// script (`%ProgramData%\Necromant-LBP810\port`), which gives the user write
/// rights to it once.
pub fn port_dir() -> PathBuf {
    let base = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    PathBuf::from(base)
        .join("Necromant-LBP810")
        .join("port")
}

/// A second place to drop a page by hand: the program's own folder. It needs no
/// administrator rights at all, so a person can always put a file here.
pub fn drop_dir() -> PathBuf {
    crate::sys::app_dir().join("inbox")
}

/// The folders that are watched, in the order a page is looked for.
pub fn watched() -> Vec<PathBuf> {
    vec![port_dir(), drop_dir()]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    pub path: PathBuf,
    pub bytes: u64,
    /// Milliseconds since the file was last written; used only to keep the
    /// list in the order the pages arrived.
    pub age_ms: u128,
}

impl Arrival {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// The kind of page, by extension: "PDF", "XPS", "EMF".
    pub fn kind(&self) -> &'static str {
        match self
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
            .as_str()
        {
            "pdf" => "PDF",
            "xps" | "oxps" => "XPS",
            "emf" | "spl" => "EMF",
            _ => "файл",
        }
    }

    /// A page file is only read when the program that writes it is done. An
    /// exclusive open succeeds only when nobody holds the file for writing any
    /// more, which is the cleanest test Windows offers.
    pub fn finished(&self) -> bool {
        if self.bytes == 0 {
            return false;
        }
        exclusive_open(&self.path).is_ok()
    }
}

fn exclusive_open(path: &Path) -> Result<std::fs::File, std::io::Error> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
}

fn is_page(path: &Path) -> bool {
    path.extension()
        .map(|e| {
            let e = e.to_string_lossy().to_ascii_lowercase();
            PAGE_EXTS.contains(&e.as_str())
        })
        .unwrap_or(false)
}

/// Every page waiting to be printed, newest first. Files that are still being
/// written are listed too: the window says "готовится" instead of pretending
/// the folder is empty.
pub fn arrivals() -> Vec<Arrival> {
    let mut out = Vec::new();
    for dir in watched() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || !is_page(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let age_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            out.push(Arrival {
                path,
                bytes: meta.len(),
                age_ms,
            });
        }
    }
    out.sort_by(|a, b| a.age_ms.cmp(&b.age_ms));
    out
}

/// Take a finished page out of the watched folder, so the same sheet is not
/// printed twice and the queue's port is free for the next document. The file
/// is moved into the program's work folder under a name of its own.
pub fn claim(arrival: &Arrival) -> Result<PathBuf, String> {
    if !arrival.finished() {
        return Err("Задание ещё записывается — подождите секунду.".into());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = crate::sys::app_dir()
        .join("work")
        .join(format!("page-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    let ext = arrival
        .path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "page".into());
    let target = dir.join(format!("source.{ext}"));
    let _ = std::fs::remove_file(&target);
    // A rename keeps the whole file in one step; a copy is only used when the
    // folder is on another volume.
    if std::fs::rename(&arrival.path, &target).is_ok() {
        return Ok(target);
    }
    std::fs::copy(&arrival.path, &target).map_err(|e| {
        format!(
            "Не удалось забрать задание «{}»: {e}",
            arrival.path.display()
        )
    })?;
    let _ = std::fs::remove_file(&arrival.path);
    Ok(target)
}

/// Delete a page the person does not want printed.
pub fn discard(arrival: &Arrival) -> Result<(), String> {
    std::fs::remove_file(&arrival.path)
        .map_err(|e| format!("Не удалось убрать «{}»: {e}", arrival.path.display()))
}

/// The queue the programs print to. Its name is in `bundle` because the setup
/// script creates it and the window has to look for exactly the same string.
pub fn receiver_present() -> bool {
    crate::spool::queue_state(crate::bundle::RECEIVER_NAME).is_ok()
}

/// A short line for the window: where pages come from, and whether that place
/// exists right now. A folder that exists but cannot be listed (rights taken
/// away by a cleanup tool or another account) used to look like an empty queue,
/// and pages from Word disappeared without a word — so it says so instead.
pub fn place_line() -> String {
    // Called from the window on every frame: one listing a second is enough to
    // say whether the receiving folder exists, and a listing per frame is not.
    static LAST: std::sync::Mutex<Option<(std::time::Instant, String)>> =
        std::sync::Mutex::new(None);
    if let Ok(slot) = LAST.lock() {
        if let Some((when, text)) = slot.as_ref() {
            if when.elapsed() < std::time::Duration::from_secs(1) {
                return text.clone();
            }
        }
    }
    let dir = port_dir();
    let state = if !dir.is_dir() {
        "папки приёма ещё нет — нужна настройка"
    } else if std::fs::read_dir(&dir).is_err() {
        "папка приёма не читается — нажмите «Включить приём заданий»"
    } else {
        "папка приёма на месте"
    };
    let text = format!("{} ({state})", dir.display());
    if let Ok(mut slot) = LAST.lock() {
        *slot = Some((std::time::Instant::now(), text.clone()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_page_files_are_offered() {
        let dir = std::env::temp_dir().join("necromant-inbox-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), b"%PDF").unwrap();
        std::fs::write(dir.join("b.txt"), b"text").unwrap();
        assert!(is_page(&dir.join("a.pdf")));
        assert!(is_page(&dir.join("A.XPS")));
        assert!(!is_page(&dir.join("b.txt")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_still_open_is_not_ready() {
        use std::os::windows::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join("necromant-inbox-busy.pdf");
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let arrival = Arrival {
            path: path.clone(),
            bytes: 4,
            age_ms: 0,
        };
        assert!(!arrival.finished());
        drop(held);
        std::fs::write(&path, b"%PDF").unwrap();
        assert!(arrival.finished());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_kind_is_named_for_the_window() {
        let arrival = Arrival {
            path: PathBuf::from("C:\\x\\job.pdf"),
            bytes: 1,
            age_ms: 0,
        };
        assert_eq!(arrival.kind(), "PDF");
        assert_eq!(arrival.name(), "job.pdf");
    }
}
