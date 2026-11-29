//! A finished page from another program, turned into paper on the LBP-810.
//!
//! Two things can arrive here:
//!   * a PDF that «Некромант» received from Word, Chrome or a PDF viewer (the
//!     receiver queue in `inbox.rs`), or a PDF the capsule itself asked Word to
//!     write for a dropped `.docx`;
//!   * an XPS or EMF page, e.g. a spool file a person saved by hand.
//!
//! In both cases the page is already laid out by the program that made it, so
//! the capsule never re-flows text: Windows draws the pages at 600 dpi, each
//! page is mapped onto the printer's own page window at its true size, and the
//! dots go over CAPT 1 exactly like a picture dropped into the window.

use crate::{capt, emf, pdf, print, spool, xps};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Where one document's pages are unpacked while it is printed.
pub fn work_dir(tag: &str) -> PathBuf {
    crate::sys::app_dir().join("work").join(tag)
}

pub fn any_queued(queue: &str) -> Option<spool::Job> {
    let jobs = spool::jobs(queue).ok()?;
    jobs.into_iter()
        .find(|j| !j.spooling() && !j.deleting())
}

fn image_page(path: &Path) -> Result<print::Page, String> {
    // The renderer prints its marker and the reader (or an antivirus scanning
    // the fresh file) may still hold the handle for a moment.
    let mut last = String::new();
    for attempt in 0..20 {
        match image::open(path) {
            Ok(img) => {
                let img = img.to_luma8();
                return Ok(print::Page {
                    width: img.width(),
                    height: img.height(),
                    pixels: img.into_raw(),
                });
            }
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(std::time::Duration::from_millis(100 * (attempt + 1)));
            }
        }
    }
    Err(format!("Страница задания не открылась: {last}"))
}

/// Pages of one job. A PDF is taken page by page while its later sheets are
/// still being drawn; everything else is drawn before the job starts.
pub enum Batch {
    Ready(Vec<print::Page>),
    Live(pdf::Live),
}

impl Batch {
    pub fn len(&self) -> usize {
        match self {
            Batch::Ready(pages) => pages.len(),
            Batch::Live(live) => live.count,
        }
    }

    /// The next page in order: for a live render this waits for the Windows
    /// reader to finish that page, which is usually already done because the
    /// previous sheet was printing meanwhile.
    fn next(&mut self) -> Result<print::Page, String> {
        match self {
            Batch::Ready(pages) => {
                if pages.is_empty() {
                    return Err("В задании не оказалось ни одной страницы.".into());
                }
                Ok(pages.remove(0))
            }
            Batch::Live(live) => {
                let file = live.next()?;
                image_page(&file.path)
            }
        }
    }

    /// Everything at once: needed when the same pages go round more than once.
    fn all(&mut self) -> Result<Vec<print::Page>, String> {
        let count = self.len();
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.next()?);
        }
        Ok(out)
    }
}

/// Send every page to the device. Returns how many sheets went out.
pub fn send_pages(
    pages: Vec<print::Page>,
    progress: &mut dyn FnMut(&str, f32),
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let turns = vec![true; pages.len()];
    // Over a print server the page has to fit through ~50 KB/s while the engine
    // is already pulling paper; the economical pattern sends far fewer dots and
    // keeps the controller fed.
    let quality = match capt::transport() {
        capt::Transport::Net(_, _) => capt::Quality::Draft,
        _ => capt::quality(),
    };
    send_pages_with(Batch::Ready(pages), &turns, quality, 1, progress, cancel)
}

/// The same, with a per-job quality, a rotation choice per page and copies.
/// `turns[i]` says whether page `i` may be turned to fill a portrait sheet.
pub fn send_pages_with(
    mut batch: Batch,
    turns: &[bool],
    quality: capt::Quality,
    copies: u32,
    progress: &mut dyn FnMut(&str, f32),
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let count = batch.len();
    if count == 0 {
        return Err("В задании не оказалось ни одной страницы.".into());
    }
    if !capt::Printer::present() {
        let text = match capt::transport() {
            capt::Transport::Net(host, port) => format!(
                "Принт-сервер {host}:{port} не отвечает. Задание осталось на месте: \
                 проверьте, что роутер включён, и нажмите «Напечатать» ещё раз."
            ),
            _ => "Принтер сейчас не виден на USB. Задание осталось на месте: включите \
                  принтер и нажмите «Напечатать» ещё раз."
                .to_string(),
        };
        return Err(text);
    }
    let copies = copies.max(1);
    let mut printer = capt::Printer::open()?;
    let total = count * copies as usize;
    let mut done = 0usize;
    // More than one copy needs the pages again, so they are taken all at once.
    let repeated = if copies > 1 { Some(batch.all()?) } else { None };
    for copy in 1..=copies {
        for index in 0..count {
            if cancel.load(Ordering::Relaxed) {
                // The unit is still ours between sheets; leaving it claimed
                // makes the next job fight for it, so give it back first.
                printer.release();
                return Err(capt::CANCELLED.into());
            }
            let share = done as f32 / total as f32;
            let where_ = if copies > 1 {
                format!(
                    "Готовлю страницу {} из {} (копия {copy} из {copies})",
                    index + 1,
                    count
                )
            } else {
                format!("Готовлю страницу {} из {}", index + 1, count)
            };
            progress(&where_, 0.15 + share * 0.25);
            let page = match &repeated {
                Some(pages) => pages[index].clone(),
                None => batch.next()?,
            };
            let turn = turns.get(index).copied().unwrap_or(true);
            let rows = capt::rows_from_page_with(&page, quality, turn);
            let stream = capt::encode_page(&rows, capt::A4_LINE_BYTES);
            progress(
                &format!(
                    "Отправляю страницу {} из {} в принтер ({}×{} точек)",
                    index + 1,
                    count,
                    page.width,
                    page.height
                ),
                0.40 + share * 0.55,
            );
            // One job per document was tried and is not reliable through the
            // print server: on the second page the server drops the connection
            // (10054) and the controller is left with an underrun, so even the
            // next job fails until the printer is power-cycled. The proven mode
            // is a release per sheet; CAPT_CONTINUOUS=1 brings the experiment
            // back for a test on a clean printer.
            let continuous = std::env::var_os("CAPT_CONTINUOUS").is_some();
            let final_sheet = !continuous || (copy == copies && index + 1 == count);
            printer.send_stream(
                &stream,
                capt::A4_LINE_BYTES,
                capt::A4_ROWS,
                final_sheet,
                progress,
                cancel,
            )?;
            done += 1;
        }
    }
    progress("Последняя страница ушла", 0.96);
    Ok(total)
}

/// Draw a page file with the reader Windows has for its format.
fn pages_of(source: &Path, dir: &Path, progress: &mut dyn FnMut(&str, f32))
    -> Result<Batch, String>
{
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let magic = std::fs::read(source)
        .map(|b| b[..b.len().min(64)].to_vec())
        .unwrap_or_default();
    let is_pdf = magic.starts_with(b"%PDF");
    let is_zip = magic.starts_with(b"PK");
    let is_emf = magic.windows(4).any(|w| w == b" EMF");

    if is_pdf || ext == "pdf" {
        // 300 dpi is enough: the sheet is fitted to the printer's window, and
        // a 600 dpi page is ~35 Mpx, which the Windows renderer failed on —
        // the job then stayed in the queue with nothing to print.
        progress("Рисую страницы задания в 300 dpi", 0.08);
        // Not render() but start(): the first page is printed while Windows is
        // still drawing the rest, which takes the wait out of the job.
        let live = pdf::start(source, dir, 300)?;
        return Ok(Batch::Live(live));
    }
    if is_zip || ext == "xps" || ext == "oxps" {
        progress("Рисую страницы задания в 300 dpi", 0.08);
        let rendered = xps::render(source, dir, 300)?;
        let mut pages = Vec::with_capacity(rendered.len());
        for file in rendered {
            pages.push(image_page(&file.path)?);
        }
        return Ok(Batch::Ready(pages));
    }
    if is_emf || ext == "emf" {
        progress("Рисую страницы задания в 600 dpi", 0.08);
        return Ok(Batch::Ready(emf::render(
            &std::fs::read(source).map_err(|e| format!("Файл не читается: {e}"))?,
            600,
        )?));
    }
    Err(format!(
        "Не понятно, что лежит в файле {}: это не PDF, не XPS и не EMF.",
        source.display()
    ))
}

/// Print one finished page file with the program's own settings.
pub fn print_file(
    source: &Path,
    name: &str,
    progress: &mut dyn FnMut(&str, f32),
    cancel: &AtomicBool,
) -> Result<String, String> {
    print_file_with(source, name, &crate::jobopts::Options::default(), progress, cancel)
}

/// Print one finished page file (PDF, XPS or EMF) with the options a phone
/// chose: a page range, copies, a landscape sheet and a quality.
pub fn print_file_with(
    source: &Path,
    name: &str,
    options: &crate::jobopts::Options,
    progress: &mut dyn FnMut(&str, f32),
    cancel: &AtomicBool,
) -> Result<String, String> {
    progress("Разбираю задание", 0.02);
    let tag = format!(
        "page-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let dir = work_dir(&tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать рабочую папку задания: {e}"))?;
    let batch = match pages_of(source, &dir, progress) {
        Ok(batch) => batch,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    // A page range, a landscape sheet or copies need the pages in hand; a plain
    // portrait job takes them one at a time, straight from the renderer.
    let needs_all = options.pages.is_some()
        || options.orientation == crate::jobopts::Orientation::Landscape
        || options.copies > 1;
    let mut source_batch = match pages_of(source, &dir, progress) {
        Ok(batch) => batch,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    // A page range, a landscape sheet or copies need the pages in hand; a plain
    // portrait job takes them one at a time, straight from the renderer.
    let needs_all = options.pages.is_some()
        || options.orientation == crate::jobopts::Orientation::Landscape
        || options.copies > 1;
    let mut batch = if needs_all {
        let before = source_batch.len();
        let mut pages = match source_batch.all() {
            Ok(pages) => pages,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        if options.pages.is_some() {
            pages = pages
                .into_iter()
                .enumerate()
                .filter(|(index, _)| options.allows(*index as u32 + 1))
                .map(|(_, page)| page)
                .collect();
            if pages.is_empty() {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(format!(
                    "В выбранном диапазоне нет страниц: в файле {before}."
                ));
            }
        }
        Batch::Ready(pages)
    } else {
        batch
    };
    let count = batch.len();
    // A landscape sheet is simulated by turning a portrait page a quarter:
    // the printer's window is portrait, so the turned page is laid on it
    // sideways at its own scale.
    let mut turns = vec![true; count];
    if options.orientation == crate::jobopts::Orientation::Landscape {
        if let Batch::Ready(pages) = &mut batch {
            for (index, page) in pages.iter_mut().enumerate() {
                if page.width < page.height {
                    *page = capt::turned(page);
                    turns[index] = false;
                }
            }
        }
    }
    let quality = options.quality.unwrap_or_else(capt::quality);
    let total = match send_pages_with(
        batch,
        &turns,
        quality,
        options.copies.max(1),
        progress,
        cancel,
    ) {
        Ok(total) => total,
        Err(e) => {
            // The page did not reach the printer: keep it in the journal as a
            // failed job, so the same document can be tried again with one
            // button instead of being sent from the phone a second time.
            crate::journal::add(name, source, 0, false, &e);
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    // Keep a copy for the journal before the work folder is thrown away: the
    // person may want the same page again, or the file itself.
    crate::journal::add(name, source, total, true, "");
    crate::counters::add_job(total);
    let _ = std::fs::remove_dir_all(&dir);
    let pages_word = match total {
        1 => "1 страница".to_string(),
        n => format!("{n} страницы"),
    };
    Ok(format!("«{name}»: {pages_word} напечатано"))
}

/// Print one job that is still in the old Windows queue as a spool file. Kept
/// for a saved XPS/EMF file and for the `--queue-print` check; the normal way a
/// page arrives is `print_file`.
pub fn print_job(
    queue: &str,
    id: u32,
    name: &str,
    progress: &mut dyn FnMut(&str, f32),
    cancel: &AtomicBool,
) -> Result<String, String> {
    progress("Забираю страницу из очереди Windows", 0.02);
    let spooled = spool::load_job(queue, id)?;
    if spooled.format == spool::Format::Other {
        return Err(format!(
            "Задание сохранено в формате, который капсула не читает ({} байт, первые байты: {}).",
            spooled.bytes,
            spool::hex_head(&spooled.head)
        ));
    }
    let dir = work_dir(&format!("job-{id}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать рабочую папку задания: {e}"))?;
    let source = dir.join(match spooled.format {
        spool::Format::Xps => "job.xps",
        _ => "job.emf",
    });
    let body: &[u8] = if spooled.format == spool::Format::Xps && !spooled.data.starts_with(b"PK") {
        let scan = &spooled.data[..spooled.data.len().min(4096)];
        let at = scan
            .windows(4)
            .position(|w| w == b"PK\x03\x04")
            .unwrap_or(0);
        &spooled.data[at..]
    } else {
        &spooled.data
    };
    std::fs::write(&source, body).map_err(|e| format!("Не удалось сохранить страницу: {e}"))?;
    drop(spooled);

    let pages = match pages_of(&source, &dir, progress) {
        Ok(mut batch) => batch.all()?,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let total = match send_pages(pages, progress, cancel) {
        Ok(total) => total,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    progress("Убираю задание из очереди Windows", 0.98);
    spool::delete_job(queue, id)?;
    let _ = std::fs::remove_dir_all(&dir);
    let pages_word = match total {
        1 => "1 страница".to_string(),
        n => format!("{n} страницы"),
    };
    Ok(format!("«{name}»: {pages_word} напечатано, задание убрано из очереди"))
}

/// The diagnostic line for one job: what the queue holds and whether the
/// capsule would be able to read it. Used by `--queue-probe`.
pub fn probe(queue: &str, id: u32) -> String {
    match spool::load_job(queue, id) {
        Ok(spooled) => format!(
            "задание {id}: файл {}, {} байт, формат {}",
            spooled
                .path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "?".into()),
            spooled.bytes,
            spooled.format.label()
        ),
        Err(e) => format!("задание {id}: {e}"),
    }
}

/// The same for a page already on disk.
pub fn probe_file(path: &Path) -> String {
    match std::fs::read(path) {
        Ok(bytes) => format!(
            "{}: {} байт, формат {}, первые байты {}",
            path.display(),
            bytes.len(),
            spool::detect_format(&bytes).label(),
            spool::hex_head(&bytes[..bytes.len().min(16)])
        ),
        Err(e) => format!("{}: {e}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_folder_is_inside_the_program_folder() {
        let dir = work_dir("page-12");
        assert!(dir.ends_with("page-12"));
        assert!(dir.starts_with(crate::sys::app_dir()));
    }

    #[test]
    fn a_missing_unknown_file_is_explained_not_ignored() {
        let dir = std::env::temp_dir().join("necromant-capture-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("strange.bin");
        std::fs::write(&file, b"not a page").unwrap();
        let mut say = |_: &str, _: f32| {};
        let err = pages_of(&file, &dir, &mut say).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains("не PDF"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_sent_when_there_are_no_pages() {
        let cancel = AtomicBool::new(false);
        let mut say = |_: &str, _: f32| {};
        let err = send_pages(Vec::new(), &mut say, &cancel).unwrap_err();
        assert!(err.contains("ни одной страницы"), "{err}");
    }
}
