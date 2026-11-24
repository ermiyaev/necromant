// The capsule's own queue: files dropped into the window (or chosen with the
// button) wait here until they are sent to the Windows queue.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Plain text the capsule lays out and rasterises itself.
    Text,
    /// A picture the capsule turns into printer dots itself.
    Image,
    /// A Word document whose paragraphs the capsule lays out as a text page.
    Word,
    /// A document that belongs to another program (Word, PDF viewer).
    Other,
}

impl Kind {
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Text => "текст",
            Kind::Image => "картинка",
            Kind::Word => "документ Word",
            Kind::Other => "документ",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Waiting,
    /// Handed to the worker or waiting behind the sheet that is going out.
    /// Kept apart from `Waiting` so a second press of "Печать всех" cannot put
    /// the same file in the queue twice.
    Queued,
    Sent,
    Failed,
}

impl State {
    pub fn label(&self) -> &'static str {
        match self {
            State::Waiting => "в очереди",
            State::Queued => "печатается",
            State::Sent => "отправлено",
            State::Failed => "ошибка",
        }
    }

    /// Still needs paper, either now or after the current sheet.
    pub fn pending(&self) -> bool {
        matches!(self, State::Waiting | State::Queued)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub state: State,
    pub note: String,
    pub size: u64,
    /// Sheets this file will take, when the capsule knows it before laying
    /// the file out: a picture is always one sheet.
    pub sheets: u32,
}

impl Job {
    pub fn new(path: &Path) -> Job {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let kind = classify(path);
        Job {
            name,
            path: path.to_path_buf(),
            kind,
            state: State::Waiting,
            note: String::new(),
            size: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            sheets: if kind == Kind::Image { 1 } else { 0 },
        }
    }
}

/// Files the batch button may hand to the printer, in the order they were
/// added. A file already handed over is not offered again, so pressing the
/// button twice cannot print the same picture on two sheets.
pub fn batch_order(jobs: &[Job]) -> Vec<usize> {
    jobs.iter()
        .enumerate()
        .filter(|(_, job)| job.state == State::Waiting)
        .map(|(index, _)| index)
        .collect()
}

/// Extensions the capsule can lay out on its own. Everything else is printed
/// by the program Windows has registered for that file type.
pub fn classify(path: &Path) -> Kind {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        // A web page is laid out by the browser, not by a text reader: dropping
        // it here used to print the markup as lines. It goes the same way as
        // Word — its own program prints it to «Некромант», and the finished
        // page comes back with the page's own look.
        "txt" | "log" | "md" | "csv" | "ini" | "cfg" | "json" | "xml" | "bat" | "cmd"
        | "ps1" | "tex" | "srt" => Kind::Text,
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" => Kind::Image,
        "docx" => Kind::Word,
        _ => Kind::Other,
    }
}

pub fn human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} МБ", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} КБ", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} Б")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_files_are_laid_out_by_the_capsule() {
        assert_eq!(classify(Path::new("C:\\a\\note.TXT")), Kind::Text);
        assert_eq!(classify(Path::new("C:\\a\\list.csv")), Kind::Text);
        assert_eq!(classify(Path::new("C:\\a\\report.docx")), Kind::Word);
        assert_eq!(classify(Path::new("C:\\a\\report.doc")), Kind::Other);
        assert_eq!(classify(Path::new("C:\\a\\photo.jpg")), Kind::Image);
        // A page the browser lays out must not be re-flowed as text.
        assert_eq!(classify(Path::new("C:\\a\\index.html")), Kind::Other);
        assert_eq!(classify(Path::new("C:\\a\\index.HTM")), Kind::Other);
    }

    #[test]
    fn job_keeps_the_name_and_the_size() {
        let path = std::env::temp_dir().join("necromant-job.txt");
        std::fs::write(&path, "привет").unwrap();
        let job = Job::new(&path);
        assert_eq!(job.name, "necromant-job.txt");
        assert_eq!(job.kind, Kind::Text);
        assert_eq!(job.state, State::Waiting);
        assert_eq!(job.size, 12);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_picture_is_one_sheet_and_a_batch_skips_what_is_already_going() {
        let mut jobs: Vec<Job> = (1..=25)
            .map(|n| {
                let mut job = Job::new(Path::new(&format!("C:\\photos\\page-{n:02}.jpg")));
                job.size = 1024;
                job
            })
            .collect();
        assert!(jobs.iter().all(|job| job.sheets == 1));
        let order = batch_order(&jobs);
        assert_eq!(order.len(), 25);
        assert_eq!(order.first(), Some(&0));
        assert_eq!(order.last(), Some(&24));

        // The first two are handed to the worker; a second press must offer
        // only the remaining twenty-three, not all twenty-five again.
        jobs[0].state = State::Queued;
        jobs[1].state = State::Queued;
        let second = batch_order(&jobs);
        assert_eq!(second.len(), 23);
        assert_eq!(second.first(), Some(&2));
        assert_eq!(
            jobs.iter()
                .filter(|job| job.state == State::Waiting)
                .count(),
            23
        );
        assert_eq!(
            jobs.iter().filter(|job| job.state.pending()).count(),
            25
        );
    }
}
