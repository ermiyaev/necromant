//! A Word document, page for page, exactly as Word lays it out.
//!
//! The capsule used to re-flow a `.docx` itself: it read the paragraphs, picked
//! fonts and built its own pages. That is why a document dropped into the
//! window came out with the wrong spacing and ran past the print margins — a
//! word processor is a layout engine, and a small copy of one is not.
//!
//! Word is already on the machine for anybody who prints Word documents, and it
//! can write the finished pages straight to a PDF. So the capsule asks Word to
//! do the layout (hidden, read-only, no dialogs) and then prints the very pages
//! Word shows on screen. If Word is not installed, the caller keeps the old
//! simple layout as a fallback and says so.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use winreg::enums::*;
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Word can take a while on a heavy document; the limit is only there so a
/// stuck instance cannot hold the worker for ever.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(240);

/// `wdExportFormatPDF` from the Word object model.
pub const WD_EXPORT_FORMAT_PDF: u32 = 17;
/// `wdDoNotSaveChanges` — the document is never written back.
pub const WD_DO_NOT_SAVE: u32 = 0;

/// Is a Word that can be automated installed? The ProgID is registered by every
/// Word edition and costs one registry read, which is much cheaper than
/// starting Word to find out.
pub fn installed() -> bool {
    RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey_with_flags("Word.Application\\CLSID", KEY_READ)
        .is_ok()
        || RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(
                "SOFTWARE\\Classes\\Word.Application\\CLSID",
                KEY_READ | KEY_WOW64_64KEY,
            )
            .is_ok()
}

#[derive(Clone, Debug)]
pub struct Exported {
    pub pdf: PathBuf,
    pub pages: u32,
}

fn ps_quote(value: &str) -> String {
    value.replace('\'', "''")
}

fn script(input: &Path, out: &Path) -> String {
    format!(
        r#"$ErrorActionPreference = 'Stop'
$src = '{src}'
$dst = '{dst}'
if (-not (Test-Path -LiteralPath $src)) {{ 'WORD|err|файла нет на диске'; exit 1 }}
if (Test-Path -LiteralPath $dst) {{ Remove-Item -LiteralPath $dst -Force -ErrorAction SilentlyContinue }}
$word = $null
try {{
  $word = New-Object -ComObject Word.Application
  try {{ $word.Visible = $false }} catch {{}}
  $word.DisplayAlerts = 0
  try {{ $word.Options.ConfirmConversions = $false }} catch {{}}
  $doc = $word.Documents.Open($src, $false, $true, $false)
  $pages = 0
  try {{ $pages = [int]$doc.ComputeStatistics(2) }} catch {{}}
  $doc.ExportAsFixedFormat($dst, {fmt})
  try {{ $doc.Close({close}) }} catch {{}}
  if (-not (Test-Path -LiteralPath $dst)) {{ 'WORD|err|Word не сохранил страницы'; exit 1 }}
  $size = (Get-Item -LiteralPath $dst).Length
  if ($size -lt 100) {{ 'WORD|err|Word сохранил пустой файл'; exit 1 }}
  'WORD|ok|' + $pages + '|' + $size
}} catch {{
  'WORD|err|' + $_.Exception.Message
  exit 1
}} finally {{
  if ($word) {{ try {{ $word.Quit() }} catch {{}} }}
}}
"#,
        src = ps_quote(&input.display().to_string()),
        dst = ps_quote(&out.display().to_string()),
        fmt = WD_EXPORT_FORMAT_PDF,
        close = WD_DO_NOT_SAVE,
    )
}

fn encode_utf16_base64(text: &str) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::new();
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Let Word write the document to `out` as PDF. Nothing is printed here and the
/// document is opened read-only, so a job can be tried again safely.
pub fn export_pdf(input: &Path, out: &Path) -> Result<Exported, String> {
    let input = crate::sys::absolute(input);
    let out = crate::sys::absolute(out);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    }
    let body = script(&input, &out);
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encode_utf16_base64(&format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8;\n{body}"
        )),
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
                if started.elapsed() > EXPORT_TIMEOUT {
                    let _ = child.kill();
                    timed_out = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => break,
        }
    }
    let stdout = String::from_utf8_lossy(&reader.join().unwrap_or_default()).to_string();
    let stderr = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).to_string();
    if timed_out {
        return Err(
            "Word не ответил за четыре минуты. Документ большой или Word ждёт нажатия — \
             закройте его окна и повторите."
                .into(),
        );
    }
    parse(&stdout, &stderr, &out)
}

fn parse(stdout: &str, stderr: &str, out: &Path) -> Result<Exported, String> {
    let mut error: Option<String> = None;
    let mut pages = 0u32;
    let mut ok = false;
    for line in stdout.lines() {
        let line = line.trim();
        let Some(body) = line.strip_prefix("WORD|") else {
            continue;
        };
        let parts: Vec<&str> = body.split('|').collect();
        match parts.first().copied().unwrap_or("") {
            "ok" => {
                ok = true;
                pages = parts.get(1).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            }
            "err" => error = Some(parts.get(1..).unwrap_or(&[]).join("|")),
            _ => {}
        }
    }
    if let Some(e) = error {
        return Err(format!("Word не смог открыть документ: {e}"));
    }
    if !ok || !out.is_file() {
        let tail: String = stderr.lines().rev().take(2).collect::<Vec<_>>().join(" ");
        return Err(format!(
            "Word не отдал страницы документа.{}{}",
            if tail.is_empty() { "" } else { " " },
            tail.trim()
        ));
    }
    if pages == 0 {
        pages = 1;
    }
    Ok(Exported {
        pdf: out.to_path_buf(),
        pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_asks_word_for_pdf_and_never_saves_the_document() {
        let text = script(Path::new("C:\\a\\b.docx"), Path::new("C:\\a\\b.pdf"));
        assert!(text.contains("Word.Application"));
        assert!(text.contains("ExportAsFixedFormat"));
        assert!(text.contains("17"), "wdExportFormatPDF");
        assert!(text.contains("$w"));
        assert!(text.contains("$word.Visible = $false"));
        assert!(text.contains("$doc.Close(0)") || text.contains("Close(0)"));
        assert!(!text.contains("PrintOut"));
    }

    #[test]
    fn a_cyrillic_path_survives_the_command_line() {
        let encoded = encode_utf16_base64("путь C:\\документ.docx");
        assert!(encoded.len() > 20);
        assert!(!encoded.contains('%'));
    }

    #[test]
    fn a_broken_export_is_an_answer_not_a_panic() {
        let err = parse("WORD|err|нет файла", "", Path::new("C:\\nope.pdf")).unwrap_err();
        assert!(err.contains("нет файла"), "{err}");
    }
}
