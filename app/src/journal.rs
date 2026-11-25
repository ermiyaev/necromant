//! The journal of printed jobs.
//!
//! Every page that went through the capsule leaves a small record: the name it
//! was printed under, when, how many pages, and the PDF itself. The record lets
//! a person repeat a job or save it as a file after the fact — the receiving
//! folder is emptied as soon as a page is taken, so nothing else keeps it.
//!
//! The index is one line per job in a plain text file: no database, no
//! dependency, and it survives a hand edit. Old pages are removed once the list
//! grows past `KEEP` entries.

use std::path::{Path, PathBuf};

/// How many jobs stay: enough to find last week's document, small enough not to
/// fill the disk with a year of test pages.
pub const KEEP: usize = 60;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// Milliseconds since the Unix epoch.
    pub at: u64,
    pub pages: usize,
    pub ok: bool,
    /// File name inside the journal folder.
    pub pdf: String,
    pub note: String,
}

pub fn dir() -> PathBuf {
    crate::sys::app_dir().join("journal")
}

fn index_path() -> PathBuf {
    dir().join("journal.tsv")
}

fn clean(text: &str) -> String {
    text.replace('\t', " ").replace('\n', " ").replace('\r', " ")
}

pub fn file_of(entry: &Entry) -> PathBuf {
    dir().join(&entry.pdf)
}

/// Every recorded job, newest first.
pub fn all() -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(index_path()) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 5 {
            continue;
        }
        let at = parts[1].parse().unwrap_or(0);
        let pages = parts[2].parse().unwrap_or(0);
        out.push(Entry {
            name: parts[0].to_string(),
            at,
            pages,
            ok: parts[3] == "1",
            pdf: parts[4].to_string(),
            note: parts.get(5).unwrap_or(&"").to_string(),
        });
    }
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

fn save(list: &[Entry]) {
    let mut text = String::new();
    for e in list {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            clean(&e.name),
            e.at,
            e.pages,
            if e.ok { 1 } else { 0 },
            e.pdf,
            clean(&e.note)
        ));
    }
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(index_path(), text);
}

/// Keep the PDF next to the record. A missing source is not an error: the page
/// is already printed, the journal is a convenience.
pub fn add(name: &str, source: &Path, pages: usize, ok: bool, note: &str) {
    let dir = dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    let file = format!("{stamp}-{}.pdf", safe.trim());
    if std::fs::copy(source, dir.join(&file)).is_err() {
        return;
    }
    let mut list = all();
    list.insert(
        0,
        Entry {
            name: name.to_string(),
            at: stamp,
            pages,
            ok,
            pdf: file,
            note: note.to_string(),
        },
    );
    while list.len() > KEEP {
        if let Some(dead) = list.pop() {
            let _ = std::fs::remove_file(dir.join(&dead.pdf));
        }
    }
    save(&list);
}

/// Forget every recorded job and delete its pages.
pub fn clear() {
    for entry in all() {
        let _ = std::fs::remove_file(file_of(&entry));
    }
    let _ = std::fs::write(index_path(), "");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_holds_one_job() {
        let entry = Entry {
            name: "документ \t с табуляцией".into(),
            at: 1,
            pages: 2,
            ok: true,
            pdf: "1-x.pdf".into(),
            note: String::new(),
        };
        let line = format!(
            "{}\t{}\t{}\t{}\t{}",
            clean(&entry.name),
            entry.at,
            entry.pages,
            1,
            entry.pdf
        );
        let parts: Vec<&str> = line.split('\t').collect();
        assert_eq!(parts.len(), 5);
        assert!(!parts[0].contains('\t'));
    }
}
