// The capsule's own queue: files dropped into the window (or chosen with the
// button) wait here until they are sent to the Windows queue.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Plain text the capsule lays out and rasterises itself.
    Text,
    /// A picture the capsule turns into printer dots itself.
    Image,
    /// A document that belongs to another program (Word, PDF viewer).
    Other,
}

impl Kind {
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Text => "текст",
            Kind::Image => "картинка",
            Kind::Other => "документ",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Waiting,
    Sent,
    Failed,
}

impl State {
    pub fn label(&self) -> &'static str {
        match self {
            State::Waiting => "в очереди",
            State::Sent => "отправлено",
            State::Failed => "ошибка",
        }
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
}

impl Job {
    pub fn new(path: &Path) -> Job {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        Job {
            name,
            path: path.to_path_buf(),
            kind: classify(path),
            state: State::Waiting,
            note: String::new(),
            size: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        }
    }
}

/// Extensions the capsule can lay out on its own. Everything else is printed
/// by the program Windows has registered for that file type.
pub fn classify(path: &Path) -> Kind {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" | "md" | "csv" | "ini" | "cfg" | "json" | "xml" | "html" | "htm" | "bat"
        | "cmd" | "ps1" | "tex" | "srt" => Kind::Text,
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" => Kind::Image,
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
        assert_eq!(classify(Path::new("C:\\a\\report.docx")), Kind::Other);
        assert_eq!(classify(Path::new("C:\\a\\photo.jpg")), Kind::Image);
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
}
