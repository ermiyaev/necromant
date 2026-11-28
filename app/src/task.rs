//! Printing runs on its own thread: the window never waits for the printer.
//!
//! The 2007 driver and the USB device can take half a minute per sheet, and a
//! printer that holds an old fault used to keep the window frozen for a minute
//! and a half. The worker sends a short stage line back for every step, the
//! window draws it, and a job that stops moving can be cancelled without
//! closing the program.

use crate::{capt, print, sys};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// What the worker tells the window while it works.
pub enum Event {
    Stage(String, f32),
    Done(Result<String, String>, Option<usize>),
}

#[derive(Clone)]
pub enum Body {
    /// Text the capsule laid out itself.
    Text(Vec<String>),
    /// A Word document the capsule lays out with the document's own formatting.
    Word { path: PathBuf },
    /// A picture the capsule turns into dots.
    Image(PathBuf),
    /// A document that belongs to another program.
    Other(PathBuf),
    /// A document that belongs to another program, asked to print itself to the
    /// receiver «Некромант»: its page then comes back through the receiving
    /// folder, laid out by that program.
    ReceiverPrint(PathBuf),
    /// A finished page another program sent to «Некромант»: a PDF (or an XPS
    /// or EMF file dropped in by hand) that the capsule renders and prints.
    Arrival { path: PathBuf, name: String },
    /// A page another program sent to the Windows queue. The setup holds that
    /// queue on pause, so the page waits on disk as XPS; the capsule renders it
    /// and prints it over CAPT 1, then takes the job out of the queue.
    Queued { id: u32, name: String },
    /// The Windows test sheet of a queue that is not the LBP-810.
    WindowsTestPage(String),
}

#[derive(Clone)]
pub struct Request {
    pub what: String,
    pub queue: String,
    pub paper: print::Paper,
    pub margin_mm: f32,
    pub font_pt: f32,
    pub body: Body,
    /// Entry of the capsule's file list this page belongs to, if any.
    pub job: Option<usize>,
}

/// Start a job in the background. The receiver yields stage lines and one
/// final answer; the caller keeps the `cancel` switch.
pub fn spawn(req: Request, cancel: Arc<AtomicBool>) -> Receiver<Event> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let tx_stage = tx.clone();
        let mut progress = |text: &str, part: f32| {
            let _ = tx_stage.send(Event::Stage(text.to_string(), part.clamp(0.0, 1.0)));
        };
        let result = run(&req, &cancel, &mut progress);
        let _ = tx.send(Event::Done(result, req.job));
    });
    rx
}

fn run(
    req: &Request,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<String, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Печать отменена.".into());
    }
    match &req.body {
        Body::Text(lines) => {
            // The LBP-810 gets the page over CAPT directly: its Windows queue
            // is bound to a CAPT 3 driver the firmware never reads.
            if capt::ours(&req.queue) && req.paper == print::Paper::A4 {
                if !capt::Printer::present() {
                    return Err(
                        "Принтер сейчас не виден на USB. Вставьте кабель в любой свободный порт и повторите: очередь тут не поможет, капсула печатает мимо неё."
                            .into(),
                    );
                }
                if let Some(result) = capt::print_lines_if_lbp(
                    &req.queue,
                    lines,
                    req.margin_mm,
                    req.font_pt,
                    req.paper,
                    progress,
                    cancel,
                ) {
                    return result;
                }
            }
            print::print_text_with(
                &req.queue,
                lines,
                req.margin_mm,
                req.font_pt,
                req.paper,
                None,
                cancel,
                progress,
            )
            .map(|_| format!("ушло в очередь «{}»", req.queue))
        }
        Body::Word { path } => print_word(req, path, cancel, progress),
        Body::Image(path) => {
            if capt::ours(&req.queue) && req.paper != print::Paper::A4 {
                return Err(
                    "Капсула говорит с LBP-810 напрямую и печатает на A4. Выберите A4 — или сохраните файл без печати."
                        .into(),
                );
            }
            if let Some(result) = capt::print_image_if_lbp(&req.queue, path, progress, cancel) {
                return result;
            }
            progress("Отдаю файл программе просмотра", 0.3);
            sys::shell_print_to(path, &req.queue)
                .map(|_| "файл отдан программе, которая его печатает".to_string())
        }
        Body::Other(path) => {
            progress("Открываю файл в его программе", 0.3);
            sys::shell_print_to(path, &req.queue).map(|_| {
                if capt::ours(&req.queue) {
                    "открыт в программе; задание уйдёт в очередь, и капсула заберёт его оттуда".to_string()
                } else {
                    "файл отдан программе, которая его печатает".to_string()
                }
            })
        }
        Body::ReceiverPrint(path) => {
            progress("Прошу программу напечатать файл на «Некромант»", 0.3);
            sys::shell_print_to(path, crate::bundle::RECEIVER_NAME).map(|_| {
                "файл отдан своей программе; готовая страница придёт на «Некромант»".to_string()
            })
        }
        Body::Queued { id, name } => crate::capture::print_job(&req.queue, *id, name, progress, cancel),
        Body::Arrival { path, name } => {
            if let Some(peer) = crate::net::relay_for(path) {
                progress("Принтера здесь нет — отправляю на «Некромант» в сети", 0.05);
                let bytes = std::fs::read(path).map_err(|e| format!("Файл не читается: {e}"))?;
                crate::net::send_pdf(&peer, &bytes, name)?;
                return Ok(format!("отправлено на «Некромант» {} — принтер там", peer.name));
            }
            progress("Забираю готовую страницу задания", 0.02);
            crate::capture::print_file(path, name, progress, cancel)
        }
        Body::WindowsTestPage(queue) => {
            progress("Прошу Windows отправить пробную страницу", 0.2);
            sys::windows_test_page(queue)
                .map(|_| "Windows отправил пробную страницу в очередь".to_string())
        }
    }
}

/// A Word document keeps the look it was written with.
///
/// The page is laid out by Word itself, not by the capsule: Word writes the
/// document to a PDF (hidden, read-only, no dialogs) and the capsule prints
/// those pages. That is the only way to keep headings, tables, pictures,
/// spacing and the document's own margins — a small re-flow engine always
/// drifted and pushed text past the print area.
///
/// Without Word on the machine the capsule falls back to its own simple
/// layout and says so in the answer.
fn print_word(
    req: &Request,
    path: &std::path::Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<String, String> {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "документ Word".into());

    if crate::word::installed() {
        progress("Word верстает документ", 0.04);
        let dir = crate::capture::work_dir(&format!(
            "word-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        let pdf = dir.join("document.pdf");
        match crate::word::export_pdf(path, &pdf) {
            Ok(done) => {
                if let Some(peer) = crate::net::relay_for(path) {
                    progress("Принтера здесь нет — отправляю на «Некромант» в сети", 0.1);
                    let bytes = std::fs::read(&pdf).map_err(|e| format!("PDF не читается: {e}"))?;
                    crate::net::send_pdf(&peer, &bytes, &name)?;
                    let _ = std::fs::remove_dir_all(&dir);
                    return Ok(format!("отправлено на «Некромант» {} — принтер там", peer.name));
                }
                progress(
                    &format!("Word свёрстал {} стр. — рисую их", done.pages),
                    0.10,
                );
                let answer = crate::capture::print_file(&pdf, &name, progress, cancel);
                let _ = std::fs::remove_dir_all(&dir);
                return answer;
            }
            Err(e) => {
                // A document Word refuses (damaged, protected, a format it will
                // not open) still gets the simple layout below, and the person
                // is told which of the two happened.
                progress("Word не смог открыть файл — верстаю сам", 0.2);
                let simple = print_word_itself(req, path, cancel, progress)?;
                return Ok(format!("{simple} (Word не смог открыть файл: {e})"));
            }
        }
    }

    print_word_itself(req, path, cancel, progress)
}

/// The old fallback: the capsule reads the document and lays it out itself.
fn print_word_itself(
    req: &Request,
    path: &std::path::Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<String, String> {
    if capt::ours(&req.queue) && req.paper == print::Paper::A4 {
        if !capt::Printer::present() {
            return Err(
                "Принтер сейчас не виден на USB. Вставьте кабель в любой свободный порт и повторите: \
                 очередь тут не поможет, капсула печатает мимо неё."
                    .into(),
            );
        }
        let mut printer = capt::Printer::open()?;
        let mut pages = 0usize;
        let mut last = String::new();
        crate::doc::layout_docx(path, 600, req.paper, req.margin_mm, &mut |page| {
            if cancel.load(Ordering::Relaxed) {
                return Err(capt::CANCELLED.to_string());
            }
            pages += 1;
            progress(&format!("Готовлю страницу {pages} к отправке"), 0.05);
            let rows = capt::rows_from_page(page);
            let status = printer.send_page(
                &rows,
                capt::A4_LINE_BYTES,
                capt::A4_ROWS,
                true,
                &mut *progress,
                cancel,
            )?;
            last = status.describe();
            Ok(())
        })?;
        return Ok(format!(
            "документ Word: {pages} стр. напечатано самим принтером ({last})"
        ));
    }
    let mut pages: Vec<print::Page> = Vec::new();
    let info = crate::doc::layout_docx(path, print::PREVIEW_DPI, req.paper, req.margin_mm, &mut |page| {
        if pages.len() < 99 {
            pages.push(page.clone());
        }
        Ok(())
    })?;
    let _ = info;
    print::print_pages(&req.queue, &pages, req.paper, cancel, progress).map(|_| {
        format!(
            "документ Word: {} стр. ушло в очередь «{}»",
            pages.len(),
            req.queue
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn request(queue: &str) -> Request {
        Request {
            what: "тест".into(),
            queue: queue.into(),
            paper: print::Paper::A4,
            margin_mm: 12.0,
            font_pt: 10.5,
            body: Body::Text(vec!["строка".into()]),
            job: None,
        }
    }

    fn wait_done(rx: Receiver<Event>) -> Result<String, String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Event::Done(result, _)) => return result,
                Ok(Event::Stage(_, _)) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
        }
        panic!("задание не ответило за 10 с — окно ждало бы его вечно");
    }

    #[test]
    fn a_cancelled_job_answers_at_once() {
        let cancel = Arc::new(AtomicBool::new(true));
        let rx = spawn(request("Нет такой очереди"), cancel);
        let err = wait_done(rx).unwrap_err();
        assert!(err.contains("отменена"), "{err}");
    }

    #[test]
    fn a_missing_queue_is_an_answer_not_a_wait() {
        let cancel = Arc::new(AtomicBool::new(false));
        let rx = spawn(request("Нет такой очереди"), cancel);
        let err = wait_done(rx).unwrap_err();
        assert!(err.contains("Не удалось открыть очередь"), "{err}");
    }
}
