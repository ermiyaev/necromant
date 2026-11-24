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
    /// A picture the capsule turns into dots.
    Image(PathBuf),
    /// A document that belongs to another program.
    Other(PathBuf),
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
            if capt::is_lbp_queue(&req.queue) && req.paper == print::Paper::A4 {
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
        Body::Image(path) => {
            if capt::is_lbp_queue(&req.queue) && req.paper != print::Paper::A4 {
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
                if capt::is_lbp_queue(&req.queue) {
                    "открыт в программе; такой файл капсула сама не печатает".to_string()
                } else {
                    "файл отдан программе, которая его печатает".to_string()
                }
            })
        }
        Body::WindowsTestPage(queue) => {
            progress("Прошу Windows отправить пробную страницу", 0.2);
            sys::windows_test_page(queue)
                .map(|_| "Windows отправил пробную страницу в очередь".to_string())
        }
    }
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
