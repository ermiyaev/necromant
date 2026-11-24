// The system tray icon, made of plain Win32 calls so no extra library has to
// be downloaded: a hidden window on its own thread owns the icon and its menu,
// and passes what the person asked for back to the app through one atomic
// value. Showing the window does not depend on the app repainting, so it also
// works while the window is hidden.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc;
use std::time::Duration;

pub const NONE: u8 = 0;
pub const SHOW: u8 = 1;
pub const QUIT: u8 = 2;
pub const PRINT: u8 = 3;

/// The window eframe creates; the tray finds it by this title.
pub const WINDOW_TITLE: &str = "Некромант — LBP810";

static ACTION: AtomicU8 = AtomicU8::new(NONE);
static READY: AtomicU8 = AtomicU8::new(0);

pub fn take_action() -> u8 {
    ACTION.swap(NONE, Ordering::SeqCst)
}

pub fn ready() -> bool {
    READY.load(Ordering::SeqCst) == 1
}

type Hwnd = *mut c_void;

const WM_NULL: u32 = 0x0000;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_APP: u32 = 0x8000;
const TRAY_MSG: u32 = WM_APP + 1;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;

const NIM_ADD: u32 = 0;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;

const MF_STRING: u32 = 0x0;
const MF_SEPARATOR: u32 = 0x800;
const TPM_RIGHTBUTTON: u32 = 0x2;
const TPM_RETURNCMD: u32 = 0x100;

const SW_RESTORE: i32 = 9;
const RDW_INVALIDATE: u32 = 0x1;
const RDW_UPDATENOW: u32 = 0x100;
const RDW_ALLCHILDREN: u32 = 0x80;

const IMAGE_ICON: u32 = 1;
const LR_LOADFROMFILE: u32 = 0x10;

#[repr(C)]
struct WndClassW {
    style: u32,
    wnd_proc: Option<extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct NotifyIconW {
    cb_size: u32,
    hwnd: Hwnd,
    id: u32,
    flags: u32,
    callback: u32,
    icon: *mut c_void,
    tip: [u16; 64],
}

#[repr(C)]
struct PointI {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MsgW {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: PointI,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClassW) -> u16;
    #[allow(clippy::too_many_arguments)]
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(msg: *mut MsgW, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MsgW) -> i32;
    fn DispatchMessageW(msg: *const MsgW) -> isize;
    fn PostQuitMessage(code: i32);
    fn LoadIconW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    fn LoadImageW(
        instance: *mut c_void,
        name: *const u16,
        kind: u32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> *mut c_void;
    fn CreatePopupMenu() -> *mut c_void;
    fn AppendMenuW(menu: *mut c_void, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: *mut c_void,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: Hwnd,
        rect: *const c_void,
    ) -> i32;
    fn DestroyMenu(menu: *mut c_void) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn GetCursorPos(p: *mut PointI) -> i32;
    fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn IsWindow(hwnd: Hwnd) -> i32;
    fn RedrawWindow(hwnd: Hwnd, rect: *const c_void, region: *mut c_void, flags: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *const NotifyIconW) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The printer photograph as a Windows icon, at the size the tray wants.
/// Windows can only load an icon from a file, so the .ico that build.rs made
/// (and that is already linked into the program) is written to the temp
/// folder once and loaded from there.
fn printer_icon(size: i32) -> *mut c_void {
    let path = std::env::temp_dir().join("necromant-lbp810.ico");
    let bytes = crate::bundle::ICON_ICO;
    let have = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if have != bytes.len() as u64 && std::fs::write(&path, bytes).is_err() {
        return std::ptr::null_mut();
    }
    let path = wide(&path.to_string_lossy());
    unsafe {
        LoadImageW(
            std::ptr::null_mut(),
            path.as_ptr(),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        )
    }
}

fn main_window() -> Hwnd {
    let title = wide(WINDOW_TITLE);
    unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) }
}

/// Bring the app window back, even if it was hidden from inside the app.
fn show_main() {
    let hwnd = main_window();
    if hwnd.is_null() {
        return;
    }
    unsafe {
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
        RedrawWindow(
            hwnd,
            std::ptr::null(),
            std::ptr::null_mut(),
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
    }
}

fn quit_main() {
    let hwnd = main_window();
    if hwnd.is_null() {
        std::process::exit(0);
    }
    unsafe {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    // If the window is hidden and never answers, do not leave a ghost process.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(2500));
        if !main_window().is_null() {
            std::process::exit(0);
        }
    });
}

fn menu(hwnd: Hwnd) {
    let open = wide("Открыть окно");
    let print = wide("Добавить файл…");
    let quit = wide("Выход");
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        AppendMenuW(m, MF_STRING, 1, open.as_ptr());
        AppendMenuW(m, MF_STRING, 2, print.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING, 3, quit.as_ptr());
        let mut pt = PointI { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Without this the menu stays on screen after a click elsewhere.
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(m);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match cmd {
            1 => {
                ACTION.store(SHOW, Ordering::SeqCst);
                show_main();
            }
            2 => {
                ACTION.store(PRINT, Ordering::SeqCst);
                show_main();
            }
            3 => {
                ACTION.store(QUIT, Ordering::SeqCst);
                quit_main();
            }
            _ => {}
        }
    }
}

extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        TRAY_MSG => {
            let event = (lparam as usize) & 0xffff;
            match event as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    ACTION.store(SHOW, Ordering::SeqCst);
                    show_main();
                }
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run(tx: mpsc::Sender<bool>) {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide("NecromantLBP810Tray");
        let class_icon = printer_icon(32);
        let wc = WndClassW {
            style: 0,
            wnd_proc: Some(wnd_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: class_icon,
            cursor: std::ptr::null_mut(),
            background: std::ptr::null_mut(),
            menu_name: std::ptr::null(),
            class_name: class_name.as_ptr(),
        };
        RegisterClassW(&wc);
        let hidden_title = wide("Necromant-LBP810 tray");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            hidden_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            let _ = tx.send(false);
            return;
        }
        let icon = printer_icon(16);
        let icon = if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), 32512 as *const u16)
        } else {
            icon
        };
        let mut nid = NotifyIconW {
            cb_size: std::mem::size_of::<NotifyIconW>() as u32,
            hwnd,
            id: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: TRAY_MSG,
            icon,
            tip: [0; 64],
        };
        for (i, unit) in wide(WINDOW_TITLE).iter().take(63).enumerate() {
            nid.tip[i] = *unit;
        }
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            let _ = tx.send(false);
            return;
        }
        let _ = tx.send(true);
        let mut msg: MsgW = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Put the icon into the tray. Returns false when Windows refused, in which
/// case the app must never hide itself.
pub fn start() -> bool {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || run(tx));
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(true) => {
            READY.store(1, Ordering::SeqCst);
            true
        }
        _ => false,
    }
}
