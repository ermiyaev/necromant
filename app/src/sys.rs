// Small Windows helpers: running PowerShell without a console window,
// encoded commands, app data folder.

use std::ffi::c_void;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use winreg::enums::*;
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn base64(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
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

fn encode_ps(script: &str) -> String {
    let mut bytes = Vec::new();
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    base64(&bytes)
}

/// Run a PowerShell script and return its standard output.
pub fn run_ps(script: &str, timeout: Duration) -> Result<String, String> {
    let full = format!(
        "$ProgressPreference='SilentlyContinue';$ErrorActionPreference='SilentlyContinue';\
         [Console]::OutputEncoding=[Text.Encoding]::UTF8;\n{script}"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encode_ps(&full),
    ])
    .creation_flags(CREATE_NO_WINDOW)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("PowerShell не запустился: {e}"))?;
    let mut out_pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    break;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(_) => break,
        }
    }
    let bytes = reader.join().unwrap_or_default();
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

/// Launch PowerShell elevated, write output to a log file. Used for install
/// steps that change the system.
pub fn run_elevated(script: &str, log_path: &std::path::Path) -> Result<(), String> {
    if let Some(parent) = log_path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let script_path = log_path.with_extension("ps1");
    let body = format!(
        "$ErrorActionPreference='Continue';\n\
         Start-Transcript -Path '{}' -Force | Out-Null;\n{script}\nStop-Transcript | Out-Null;\n",
        log_path.display()
    );
    std::fs::write(&script_path, body).map_err(|e| e.to_string())?;
    let args = format!(
        "-NoProfile -ExecutionPolicy Bypass -File \"{}\"",
        script_path.display()
    );
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            &format!("Start-Process powershell -Verb RunAs -ArgumentList '{args}'"),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    Ok(())
}

/// Run an existing .ps1 file with one administrator prompt. Unlike
/// `run_elevated`, the script owns its output (the setup script writes marker
/// lines that the window follows).
pub fn run_elevated_file(script: &std::path::Path) -> Result<(), String> {
    let path = script.display().to_string().replace('\'', "''");
    let inner = format!(
        "Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden \
         -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{path}')"
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &inner])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    Ok(())
}

/// Ask Windows to print its own test page for a queue. This is the same
/// command the printer properties dialog uses.
pub fn windows_test_page(printer: &str) -> Result<(), String> {
    let name = printer.replace('"', "").replace('\'', "''");
    let script = format!(
        "Start-Process -FilePath 'rundll32.exe' -ArgumentList 'printui.dll,PrintUIEntry /k /n \"{name}\"'"
    );
    match run_ps(&script, Duration::from_secs(15)) {
        Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

#[repr(C)]
struct OpenFileNameW {
    struct_size: u32,
    owner: *mut c_void,
    instance: *mut c_void,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom_filter: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_file_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    file_extension: u16,
    default_ext: *const u16,
    custom_data: isize,
    hook: *mut c_void,
    template_name: *const u16,
    reserved: *mut c_void,
    reserved_int: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

const OFN_READONLY: u32 = 0x1;
const OFN_NOCHANGEDIR: u32 = 0x8;
const OFN_ALLOWMULTISELECT: u32 = 0x200;
const OFN_PATHMUSTEXIST: u32 = 0x800;
const OFN_FILEMUSTEXIST: u32 = 0x1000;
const OFN_EXPLORER: u32 = 0x80000;

/// Windows' own file dialog. `text_only` filters to .txt; otherwise any file
/// may be chosen and several at once are allowed.
fn pick(text_only: bool) -> Vec<PathBuf> {
    let mut file = vec![0u16; 65536];
    let filter: Vec<u16> = if text_only {
        "Текстовые файлы (*.txt)\0*.txt\0Все файлы (*.*)\0*.*\0\0"
    } else {
        "Все файлы (*.*)\0*.*\0Текстовые файлы (*.txt)\0*.txt\0\0"
    }
    .encode_utf16()
    .collect();
    let caption = wide_opt(if text_only {
        "Открыть текст для печати"
    } else {
        "Добавить файлы в очередь печати"
    });
    let def_ext = wide_opt(if text_only { "txt" } else { "" });
    let mut flags = OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_EXPLORER;
    if text_only {
        flags |= OFN_READONLY;
    } else {
        flags |= OFN_ALLOWMULTISELECT;
    }
    let mut ofn = OpenFileNameW {
        struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        owner: std::ptr::null_mut(),
        instance: std::ptr::null_mut(),
        filter: filter.as_ptr(),
        custom_filter: std::ptr::null_mut(),
        max_custom_filter: 0,
        filter_index: 1,
        file: file.as_mut_ptr(),
        max_file: file.len() as u32,
        file_title: std::ptr::null_mut(),
        max_file_title: 0,
        initial_dir: std::ptr::null(),
        title: caption.as_ptr(),
        flags,
        file_offset: 0,
        file_extension: 0,
        default_ext: def_ext.as_ptr(),
        custom_data: 0,
        hook: std::ptr::null_mut(),
        template_name: std::ptr::null(),
        reserved: std::ptr::null_mut(),
        reserved_int: 0,
        flags_ex: 0,
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return Vec::new();
    }
    let end = file.iter().position(|&c| c == 0).unwrap_or(0);
    if end == 0 {
        return Vec::new();
    }
    let first = String::from_utf16_lossy(&file[..end]);
    let mut i = end + 1;
    if i >= file.len() || file[i] == 0 {
        return vec![PathBuf::from(first)];
    }
    // Multi-select in the Explorer style dialog: the folder, then bare names.
    let dir = PathBuf::from(first);
    let mut out = Vec::new();
    while i < file.len() && file[i] != 0 {
        let start = i;
        while i < file.len() && file[i] != 0 {
            i += 1;
        }
        out.push(dir.join(String::from_utf16_lossy(&file[start..i])));
        i += 1;
    }
    out
}

/// Windows' own "open file" dialog, filtered to text documents. Returns None
/// when the person closes it without choosing anything.
pub fn pick_text_file() -> Option<PathBuf> {
    pick(true).into_iter().next()
}

/// Any file, several at once: what the "Добавить файлы" button uses.
pub fn pick_files() -> Vec<PathBuf> {
    pick(false)
}

fn wide_opt(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn app_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("Necromant-LBP810")
}

/// A path that does not depend on the working directory of the program that
/// receives it: Word, PowerShell and the spooler each start somewhere else, so
/// a relative path handed to them can point at a folder that does not exist.
pub fn absolute(path: &std::path::Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(dir) => dir.join(path),
        Err(_) => path.to_path_buf(),
    }
}

pub fn open_folder(path: &std::path::Path) {
    let _ = Command::new("explorer.exe")
        .arg(path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

// ---------- other programs' documents ----------

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut c_void,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> *mut c_void;
}

fn shell_error(code: isize) -> String {
    match code {
        0 | 2 => "Файл не найден.".to_string(),
        3 => "Не найдена папка файла.".to_string(),
        5 => "Windows не дала доступ к файлу.".to_string(),
        31 => "Для этого типа файлов не зарегистрирована программа.".to_string(),
        32 => "Не нашлась программа, которая печатает такие файлы.".to_string(),
        n => format!("Windows отказала в запуске (код {n})."),
    }
}

/// Hand a document to the program Windows has registered for it, asking that
/// program to print it to the named queue (the shell's "printto" verb — Word,
/// Chrome and most viewers support it). The capsule's own text pipeline is
/// used for plain text; everything else goes this way.
pub fn shell_print_to(path: &Path, printer: &str) -> Result<(), String> {
    let op = wide_opt("printto");
    let file = wide_opt(&path.display().to_string());
    let params = wide_opt(&format!("\"{printer}\""));
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            1,
        )
    } as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "Не удалось отдать файл программе, которая его печатает: {}",
            shell_error(code)
        ))
    }
}

/// Open a document in its own program (no printing).
pub fn shell_open(path: &Path) -> Result<(), String> {    let op = wide_opt("open");
    let file = wide_opt(&path.display().to_string());
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    } as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(shell_error(code))
    }
}

/// Open a web or mail link in whatever program Windows has for it.
pub fn open_url(url: &str) {
    let op = wide_opt("open");
    let target = wide_opt(url);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
}

// ---------- the printer as a Windows device ----------

const DEVICE_KEY: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\Windows";

/// Which queue Windows sends jobs to when a program does not ask for one.
pub fn default_printer() -> String {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(DEVICE_KEY)
        .ok()
        .and_then(|k| k.get_value::<String, _>("Device").ok())
        .map(|d| d.split(',').next().unwrap_or("").trim().to_string())
        .unwrap_or_default()
}

pub fn is_default_printer(name: &str) -> bool {
    default_printer().eq_ignore_ascii_case(name)
}

/// Make the capsule's queue the one Word and Notepad use by default. This is
/// a per-user setting, so no administrator prompt appears.
pub fn set_default_printer(name: &str) -> Result<(), String> {
    let quoted = name.replace('\'', "''");
    let script = format!(
        "$p = Get-CimInstance -ClassName Win32_Printer -Filter \"Name='{quoted}'\" -ErrorAction SilentlyContinue; \
         if (-not $p) {{ 'Нет такой очереди'; exit 1 }}; \
         $r = $p.SetDefaultPrinter(); if ($r) {{ 'ok' }} else {{ 'Windows отказала' }}"
    );
    let out = run_ps(&script, Duration::from_secs(25))?;
    if out.contains("ok") {
        Ok(())
    } else {
        Err(format!(
            "Не удалось назначить принтер по умолчанию: {}",
            out.trim()
        ))
    }
}

/// Windows' own "Устройства и принтеры" window, where the queue lives next to
/// every other device.
pub fn open_devices_printers() {
    let _ = Command::new("control.exe")
        .arg("printers")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// The queue's own properties dialog (same one the printer icon opens).
pub fn printer_properties(name: &str) {
    // The name goes into a single-quoted PowerShell string: double any quote,
    // drop double quotes. Otherwise a queue name could run PowerShell.
    let clean = name.replace('\'', "''").replace('"', "");
    let script = format!(
        "Start-Process -FilePath 'rundll32.exe' -ArgumentList 'printui.dll,PrintUIEntry /o /n \"{clean}\"'"
    );
    let _ = run_ps(&script, Duration::from_secs(10));
}

// ---------- starting with Windows ----------

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "Necromant-LBP810";

fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("necromant-lbp810.exe"))
}

/// What the Run key holds: this program, started straight into the tray.
pub fn autostart_command() -> String {
    format!("\"{}\" --minimized", exe_path().display())
}

pub fn autostart_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .ok()
        .and_then(|k| k.get_value::<String, _>(RUN_NAME).ok())
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE) {
        Ok(k) => k,
        Err(_) => RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(RUN_KEY)
            .map(|(k, _)| k)
            .map_err(|e| format!("Не удалось открыть список автозапуска: {e}"))?,
    };
    if on {
        key.set_value(RUN_NAME, &autostart_command())
            .map_err(|e| format!("Не удалось прописать автозапуск: {e}"))?;
    } else {
        let _ = key.delete_value(RUN_NAME);
    }
    Ok(())
}

// ---------- a couple of remembered choices ----------

fn settings_file() -> PathBuf {
    app_dir().join("settings.ini")
}

/// The settings file is read a dozen times per frame — transport, language,
/// counters. On a machine with an antivirus scanning every open, that alone is
/// enough to make a page stutter, so the text is kept for a moment.
static SETTINGS_CACHE: std::sync::Mutex<Option<(std::time::Instant, String)>> =
    std::sync::Mutex::new(None);

fn settings_text() -> Option<String> {
    let mut slot = SETTINGS_CACHE.lock().ok()?;
    if let Some((when, text)) = slot.as_ref() {
        if when.elapsed() < std::time::Duration::from_millis(400) {
            return Some(text.clone());
        }
    }
    let text = std::fs::read_to_string(settings_file()).ok()?;
    *slot = Some((std::time::Instant::now(), text.clone()));
    Some(text)
}

fn forget_settings() {
    if let Ok(mut slot) = SETTINGS_CACHE.lock() {
        *slot = None;
    }
}

pub fn read_setting(key: &str) -> Option<String> {
    let text = settings_text()?;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

pub fn write_setting(key: &str, value: &str) {
    let path = settings_file();
    forget_settings();
    let mut kept: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with(&format!("{key}=")))
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.to_string())
        .collect();
    kept.push(format!("{key}={value}"));
    let _ = std::fs::create_dir_all(app_dir());
    let _ = std::fs::write(path, kept.join("\n") + "\n");
}
