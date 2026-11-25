//! Options that belong to one job rather than to the whole program: which
//! pages, how many copies, which way the sheet lies and how the page is
//! dithered.
//!
//! A phone sends them as IPP attributes next to the PDF. The receiver writes
//! them into a small sidecar file (`job.pdf.opts`) so a job keeps its settings
//! even when the capsule is busy, restarted, or the file waits in the inbox.

use crate::capt::Quality;
use std::path::Path;

/// How the page is placed on the portrait A4 sheet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Orientation {
    /// Leave the page as the document has it.
    #[default]
    File,
    /// A portrait sheet: landscape pages are turned to fill it.
    Portrait,
    /// A landscape sheet: a portrait page is turned a quarter clockwise.
    Landscape,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// 1-based inclusive ranges; `None` means every page.
    pub pages: Option<Vec<(u32, u32)>>,
    pub copies: u32,
    pub orientation: Orientation,
    pub quality: Option<Quality>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            pages: None,
            copies: 1,
            orientation: Orientation::File,
            quality: None,
        }
    }
}

impl Options {
    pub fn is_default(&self) -> bool {
        self.pages.is_none()
            && self.copies == 1
            && self.orientation == Orientation::File
            && self.quality.is_none()
    }

    /// Whether the 1-based `page` is in the chosen range.
    pub fn allows(&self, page: u32) -> bool {
        match &self.pages {
            None => true,
            Some(ranges) => ranges.iter().any(|(from, to)| page >= *from && page <= *to),
        }
    }

    /// `1-3,5` → ranges. An empty string means every page.
    pub fn parse_pages(text: &str) -> Result<Option<Vec<(u32, u32)>>, String> {
        let text = text.trim();
        if text.is_empty() || text == "все" || text.eq_ignore_ascii_case("all") {
            return Ok(None);
        }
        let mut ranges = Vec::new();
        for part in text.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (from, to) = match part.split_once('-') {
                Some((a, b)) => (a.trim(), b.trim()),
                None => (part, part),
            };
            let from: u32 = from
                .parse()
                .map_err(|_| format!("Не понял номер страницы «{part}»"))?;
            let to: u32 = to
                .parse()
                .map_err(|_| format!("Не понял номер страницы «{part}»"))?;
            if from == 0 || to == 0 {
                return Err("Страницы считаются с единицы".into());
            }
            if to < from {
                return Err(format!("Диапазон «{part}» перевёрнут"));
            }
            ranges.push((from, to));
        }
        if ranges.is_empty() {
            return Ok(None);
        }
        Ok(Some(ranges))
    }

    /// The sidecar body: one `key=value` per line, unknown keys ignored.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("copies={}\n", self.copies.max(1)));
        if let Some(ranges) = &self.pages {
            let text = ranges
                .iter()
                .map(|(from, to)| {
                    if from == to {
                        from.to_string()
                    } else {
                        format!("{from}-{to}")
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!("pages={text}\n"));
        }
        let orientation = match self.orientation {
            Orientation::File => "file",
            Orientation::Portrait => "portrait",
            Orientation::Landscape => "landscape",
        };
        out.push_str(&format!("orientation={orientation}\n"));
        if let Some(quality) = self.quality {
            let text = match quality {
                Quality::Draft => "draft",
                Quality::Text => "text",
                Quality::Photo => "photo",
            };
            out.push_str(&format!("quality={text}\n"));
        }
        out
    }

    pub fn parse(text: &str) -> Options {
        let mut options = Options::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "copies" => {
                    options.copies = value.parse::<u32>().unwrap_or(1).clamp(1, 99);
                }
                "pages" => {
                    if let Ok(pages) = Options::parse_pages(value) {
                        options.pages = pages;
                    }
                }
                "orientation" => {
                    options.orientation = match value {
                        "portrait" => Orientation::Portrait,
                        "landscape" => Orientation::Landscape,
                        _ => Orientation::File,
                    };
                }
                "quality" => {
                    options.quality = match value {
                        "draft" => Some(Quality::Draft),
                        "text" => Some(Quality::Text),
                        "photo" => Some(Quality::Photo),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
        options
    }

    pub fn read(path: &Path) -> Options {
        std::fs::read_to_string(path)
            .map(|text| Options::parse(&text))
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.to_text())
            .map_err(|e| format!("Не удалось сохранить настройки задания: {e}"))
    }
}

/// The sidecar sits next to the page: `net-…pdf` → `net-…pdf.opts`.
pub fn sidecar(page: &Path) -> std::path::PathBuf {
    let mut name = page
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    name.push_str(".opts");
    page.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_lists_are_ranges() {
        assert_eq!(Options::parse_pages("1-3,5").unwrap(), Some(vec![(1, 3), (5, 5)]));
        assert_eq!(Options::parse_pages("7").unwrap(), Some(vec![(7, 7)]));
        assert_eq!(Options::parse_pages(" ").unwrap(), None);
        assert!(Options::parse_pages("3-1").is_err());
        assert!(Options::parse_pages("0").is_err());
    }

    #[test]
    fn a_page_is_inside_only_its_range() {
        let options = Options {
            pages: Some(vec![(2, 4), (7, 7)]),
            ..Default::default()
        };
        assert!(!options.allows(1));
        assert!(options.allows(2));
        assert!(options.allows(4));
        assert!(!options.allows(5));
        assert!(options.allows(7));
        assert!(Options::default().allows(99));
    }

    #[test]
    fn text_round_trip() {
        let options = Options {
            pages: Some(vec![(1, 2), (5, 5)]),
            copies: 3,
            orientation: Orientation::Landscape,
            quality: Some(Quality::Text),
        };
        assert_eq!(Options::parse(&options.to_text()), options);
    }

    #[test]
    fn unknown_lines_are_ignored() {
        let options = Options::parse("copies=2\nnonsense\nquality=photo\n");
        assert_eq!(options.copies, 2);
        assert_eq!(options.quality, Some(Quality::Photo));
    }

    #[test]
    fn the_sidecar_keeps_the_full_name() {
        let path = Path::new("C:\\inbox\\net-123-Пробная страница.pdf");
        assert_eq!(
            sidecar(path).file_name().unwrap().to_string_lossy(),
            "net-123-Пробная страница.pdf.opts"
        );
    }
}
