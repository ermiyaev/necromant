#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Некромант — LBP810: one quiet window that revives a 2007 printer on a
// modern Windows. The home page holds only the state and one button; all the
// machine facts, the driver details, the install log and the long explanation
// live in Settings, behind spoilers.

mod bundle;
mod capt;
mod capture;
mod counters;
mod diag;
mod doc;
mod emf;
mod inbox;
mod install;
mod jobs;
mod jobopts;
mod journal;
mod lang;
mod net;
mod pdf;
mod pkg;
mod print;
mod setup;
mod spool;
mod sys;
mod task;
mod tray;
mod word;
mod xps;

use eframe::egui;
use egui::{
    Align, Color32, FontId, Frame, Layout, Margin, RichText, Rounding, Sense, Stroke, Vec2,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// A dark hall: near-black green, quiet cards, one living green light.
const BG: Color32 = Color32::from_rgb(0x08, 0x0c, 0x0a);
const BAR: Color32 = Color32::from_rgb(0x0b, 0x10, 0x0e);
const CARD: Color32 = Color32::from_rgb(0x10, 0x16, 0x13);
const CARD2: Color32 = Color32::from_rgb(0x14, 0x1c, 0x18);
const BORDER: Color32 = Color32::from_rgb(0x22, 0x2e, 0x28);
const TEXT: Color32 = Color32::from_rgb(0xe4, 0xee, 0xe8);
const MUTED: Color32 = Color32::from_rgb(0x8b, 0x9f, 0x95);
const DIM: Color32 = Color32::from_rgb(0x5d, 0x6e, 0x66);
const GREEN: Color32 = Color32::from_rgb(0x4a, 0xe0, 0x8a);
const GREEN_SOFT: Color32 = Color32::from_rgb(0x2f, 0x9e, 0x66);
const AMBER: Color32 = Color32::from_rgb(0xef, 0xb2, 0x4c);
const RED: Color32 = Color32::from_rgb(0xff, 0x74, 0x74);
const BLUE: Color32 = Color32::from_rgb(0x74, 0xc0, 0xe8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Home,
    Journal,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Demo {
    None,
    Ready,
    Setup,
    Working,
    /// Ready, with a few files waiting in the capsule's queue - the tallest
    /// state of the main screen, used to check that it still fits.
    Files,
    /// The cable was moved: the queue points at USB001 and the printer answers
    /// on USB002. Used to check the rebind view without moving real hardware.
    Moved,
    /// A page is going out right now: the progress card is drawn without a
    /// printer, so the picture can be checked on a machine with no hardware.
    Printing,
    /// Twenty-five pictures dropped at once: one sheet each, the first one on
    /// its way. Used to check the batch counter and the queue that scrolls.
    Batch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ready,
    NeedsSetup,
    Attention,
    Working,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Ok,
    Warn,
    Bad,
    Info,
}

impl Level {
    fn color(&self) -> Color32 {
        match self {
            Level::Ok => GREEN,
            Level::Warn => AMBER,
            Level::Bad => RED,
            Level::Info => BLUE,
        }
    }
}

#[derive(Clone)]
struct LogLine {
    at: String,
    level: Level,
    text: String,
}

#[derive(Clone)]
struct Step {
    key: &'static str,
    label: &'static str,
    state: String,
    text: String,
}

fn steps_template() -> Vec<Step> {
    [
        ("admin", "Разрешение Windows"),
        ("store", "Драйвер в хранилище"),
        ("driver", "Регистрация драйвера"),
        ("port", "Порт принтера"),
        ("queue", "Очередь принтера"),
        ("receiver", "Приёмник «Некромант»"),
        ("portwrite", "Папка приёма"),
        ("default", "Принтер по умолчанию"),
        ("done", "Итог"),
    ]
    .into_iter()
    .map(|(key, label)| Step {
        key,
        label,
        state: String::new(),
        text: String::new(),
    })
    .collect()
}

struct App {
    page: Page,
    snap: diag::Snapshot,
    package: Option<pkg::Package>,
    package_error: Option<String>,
    package_path: String,
    port: Option<install::PortInfo>,

    live: diag::Live,
    live_rx: Option<Receiver<diag::Live>>,
    live_started: Instant,

    mon: diag::Monitor,
    mon_rx: Option<Receiver<diag::Monitor>>,
    mon_at: Instant,

    log: Vec<LogLine>,
    pulse: f32,

    net_on: bool,
    net_port: u16,
    net_manual: String,
    net_printer_host: String,
    net_printer_port: String,
    net_stop: Arc<std::sync::atomic::AtomicBool>,
    /// Whether the configured network printer answered the last CAPT probe.
    net_seen: Arc<AtomicBool>,
    /// A finished LAN scan has already been acted on (its single printer taken
    /// and the network mode switched on); cleared by every new scan.
    scan_applied: bool,

    /// When the first-run introduction started; `None` once it is over.
    intro_start: Option<Instant>,
    /// For a still: pretend the introduction is at this second.
    intro_at: Option<f32>,

    /// The journal window: open or not, which entry is chosen, and the page
    /// drawn on the right.
    printer_fault: Option<String>,
    journal_sel: Option<usize>,
    journal_image: Option<egui::TextureHandle>,
    journal_page: usize,
    journal_pages: usize,
    journal_for: String,
    journal_files: Vec<std::path::PathBuf>,

    queue_pick: String,
    job_text: String,
    /// True while the sheet is still the sample: switching the language then
    /// replaces it with the sample of that language instead of leaving a
    /// Russian test page in an English window.
    text_is_sample: bool,
    doc_file: Option<String>,
    paper: print::Paper,
    margin_mm: f32,
    renderer: Option<print::Renderer>,
    photo: Option<egui::TextureHandle>,
    gear: Option<egui::TextureHandle>,
    wifi: Option<egui::TextureHandle>,
    glow: Option<egui::TextureHandle>,
    /// The burning skull: loaded by the tenth quick poke at the picture and
    /// played frame by frame, so there is only one texture, not a hundred.
    skull: Option<Skull>,
    skull_taps: u32,
    skull_tap_at: f64,
    preview: Option<egui::TextureHandle>,
    preview_dirty: bool,
    /// The Word document the preview belongs to, if the person dropped one:
    /// then the preview is the page the document itself asks for.
    preview_docx: Option<PathBuf>,
    preview_page: print::Page,
    page_index: usize,
    page_count: usize,
    print_msg: Option<(Level, String)>,
    /// The page that is going out right now, if any. It runs on its own
    /// thread: the window keeps drawing, the bar shows the stage, and
    /// "Отменить" stops the job without closing the program.
    print_rx: Option<Receiver<task::Event>>,
    print_cancel: Option<Arc<AtomicBool>>,
    print_stage: String,
    print_progress: f32,
    print_what: String,
    print_started: Instant,
    /// Jobs waiting for the current page to finish.
    print_queue: Vec<task::Request>,
    /// Files in the batch the person started and how many of them are done,
    /// so the strip can say "лист 3 из 25" instead of one name at a time.
    batch_total: usize,
    batch_done: usize,
    /// The printer has a mechanical fault and cannot pick paper up. While this
    /// is on, nothing is handed to the queue or to USB: sheets go to a file.
    paper_fault: bool,
    /// Pages in a row that the printer refused to pick up. Two identical runs
    /// mean the feed is worn or jammed, and more data only spins the motor.
    pickup_fails: u32,
    /// Folder the last exported sheet went to.
    export_dir: Option<PathBuf>,

    /// Files dropped into the window or picked with the button.
    jobs: Vec<jobs::Job>,
    job_msg: Option<(Level, String)>,

    /// Pages another program has already finished and left for the capsule:
    /// what the receiver queue «Некромант» writes into its file port.
    inbox: Vec<inbox::Arrival>,
    /// Document names Windows gave the jobs it sent to the receiver. The port
    /// file is always called job.pdf, but the queue knows what was printed.
    inbox_names: Vec<String>,
    inbox_state: Option<spool::QueueState>,
    inbox_at: Instant,
    inbox_error: Option<String>,
    capture_auto: bool,
    /// Pages the capsule already tried and could not print: they are not
    /// retried on every poll, or the window would spin on the same page.
    capture_failed: Vec<String>,
    /// Set while the running job is a page taken from the receiver.
    print_arrival: Option<PathBuf>,

    /// Tray and startup: the icon, the "start hidden" request, the choices.
    tray_ready: bool,
    tray_hidden: bool,
    close_to_tray: bool,
    autostart: bool,
    start_minimized: bool,
    quitting: bool,
    ticks: u32,
    hover_files: bool,

    auto_running: bool,
    auto_started: Instant,
    auto_steps: Vec<Step>,
    auto_detail: Vec<String>,
    auto_msg: Option<(Level, String)>,
    auto_log_path: PathBuf,
    auto_seen: usize,
    auto_any_marker: bool,

    show_files: bool,
    show_checks: bool,
    show_install: bool,
    show_log: bool,
    show_about: bool,
    /// The author card opened from the «by ermiyaev» link in the top bar.
    show_author: bool,

    screenshot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
    shot_saved: bool,
    demo: Demo,
    scroll: Option<f32>,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        screenshot: Option<PathBuf>,
        page: Page,
        demo: Demo,
        minimized: bool,
    ) -> App {        // A bold face for preset names: egui's built-in fonts have no bold.
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "bold".to_owned(),
            egui::FontData::from_static(include_bytes!("../assets/NotoSans-Bold.ttf")),
        );
        fonts.families.insert(
            egui::FontFamily::Name("bold".into()),
            vec!["bold".to_owned()],
        );
        cc.egui_ctx.set_fonts(fonts);

        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = CARD;
        style.visuals.extreme_bg_color = CARD2;
        style.visuals.faint_bg_color = CARD2;
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        style.visuals.widgets.inactive.bg_fill = CARD2;
        style.visuals.widgets.inactive.weak_bg_fill = CARD2;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x1a, 0x25, 0x20);
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x1a, 0x25, 0x20);
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, GREEN_SOFT);
        style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(0x20, 0x2e, 0x27);
        style.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x20, 0x2e, 0x27);
        style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, GREEN);
        style.visuals.selection.bg_fill = GREEN.linear_multiply(0.25);
        style.visuals.selection.stroke = Stroke::new(1.0_f32, GREEN);
        style.visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
        style.visuals.popup_shadow = egui::epaint::Shadow {
            offset: Vec2::new(0.0, 6.0),
            blur: 18.0,
            spread: 0.0,
            color: Color32::from_black_alpha(120),
        };
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(14.0, 8.0);
        style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.5));
        style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.5));
        cc.egui_ctx.set_style(style);

        let snap = diag::snapshot();
        let port = install::lbp810_port();
        let (package, package_error, package_path) = match bundle::ensure_original() {
            Ok(path) => {
                let shown = path.display().to_string();
                match pkg::Package::load(&path) {
                    Ok(p) => (Some(p), None, shown),
                    Err(e) => (None, Some(e), shown),
                }
            }
            Err(e) => (None, Some(e), String::new()),
        };

        let renderer = print::Renderer::new().ok();

        let net_on = sys::read_setting("net").map(|v| v == "1").unwrap_or(false);
        let net_port = sys::read_setting("net_port")
            .and_then(|v| v.parse().ok())
            .unwrap_or(net::DEFAULT_PORT);
        let net_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if net_on {
            net::serve(net_port, net_stop.clone());
        }
        net::start_discovery(net_port, crate::capt::Printer::present(), net_on);
        // One watcher for the receiving folder, alive for the whole run.
        static WORKER: std::sync::Once = std::sync::Once::new();
        WORKER.call_once(start_inbox_worker);

        let queue_pick = snap
            .queues
            .iter()
            .find(|q| q.name.eq_ignore_ascii_case(bundle::QUEUE_NAME))
            .or_else(|| {
                snap.queues
                    .iter()
                    .find(|q| q.driver.to_ascii_uppercase().contains("LBP3010"))
            })
            .map(|q| q.name.clone())
            .unwrap_or_default();

        let mut app = App {
            page,
            snap,
            package,
            package_error,
            package_path,
            port,
            live: diag::Live::default(),
            live_rx: None,
            live_started: Instant::now(),
            mon: diag::Monitor::default(),
            mon_rx: None,
            mon_at: Instant::now(),
            log: Vec::new(),
            pulse: 0.0,
            queue_pick,
            job_text: sample_sheet(),
            text_is_sample: true,
            doc_file: None,
            paper: print::Paper::A4,
            margin_mm: 12.0,
            renderer,
            net_on,
            net_port,
            net_manual: sys::read_setting("net_host").unwrap_or_default(),
            net_printer_host: sys::read_setting("net_printer_host").unwrap_or_default(),
            net_printer_port: sys::read_setting("net_printer_port")
                .unwrap_or_else(|| "9100".into()),
            net_stop,
            scan_applied: false,
            net_seen: {
                let flag = Arc::new(AtomicBool::new(true));
                let probe = flag.clone();
                std::thread::spawn(move || loop {
                    // The USB presence comes from the Windows device list; a
                    // CAPT probe every few seconds would only wake the printer.
                    if matches!(crate::capt::transport(), crate::capt::Transport::Net(..)) {
                        let ok = crate::capt::Printer::present();
                        probe.store(ok, Ordering::Relaxed);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(15));
                });
                flag
            },
            intro_start: if sys::read_setting("intro_seen").as_deref() == Some("1") {
                None
            } else {
                Some(Instant::now())
            },
            intro_at: None,
                printer_fault: None,
            journal_sel: None,
            journal_image: None,
            journal_page: 0,
            journal_pages: 0,
            journal_for: String::new(),
            journal_files: Vec::new(),
            photo: load_photo(&cc.egui_ctx),
            gear: load_gear(&cc.egui_ctx),
            wifi: load_icon(&cc.egui_ctx, "wifi", crate::bundle::WIFI_PNG),
            glow: Some(load_glow(&cc.egui_ctx)),
            skull: None,
            skull_taps: 0,
            skull_tap_at: 0.0,
            preview: None,
            preview_dirty: true,
            preview_docx: None,
            preview_page: print::Page::default(),
            page_index: 0,
            page_count: 1,
            print_msg: None,
            print_rx: None,
            print_cancel: None,
            print_stage: String::new(),
            print_progress: 0.0,
            print_what: String::new(),
            print_started: Instant::now(),
            print_queue: Vec::new(),
            batch_total: 0,
            batch_done: 0,
            // Only an explicit setting turns printing off: a fresh install has
            // never proven a feed fault, and the printer is the whole point of
            // the program.
            paper_fault: sys::read_setting("paper_fault")
                .map(|v| v != "0")
                .unwrap_or(false),
            pickup_fails: 0,
            export_dir: None,
            jobs: Vec::new(),
            job_msg: None,
            inbox: Vec::new(),
            inbox_names: Vec::new(),
            inbox_state: None,
            inbox_at: Instant::now() - Duration::from_secs(10),
            inbox_error: None,
            capture_auto: sys::read_setting("capture_auto")
                .map(|v| v != "0")
                .unwrap_or(true),
            capture_failed: Vec::new(),
            print_arrival: None,
            tray_ready: tray::start(),
            tray_hidden: false,
            close_to_tray: sys::read_setting("close_to_tray")
                .map(|v| v == "1")
                .unwrap_or(true),
            autostart: sys::autostart_enabled(),
            start_minimized: minimized,
            quitting: false,
            ticks: 0,
            hover_files: false,
            auto_running: false,
            auto_started: Instant::now(),
            auto_steps: steps_template(),
            auto_detail: Vec::new(),
            auto_msg: None,
            auto_log_path: sys::app_dir().join("logs").join("setup.log"),
            auto_seen: 0,
            auto_any_marker: false,
            show_files: false,
            show_checks: false,
            show_install: false,
            show_log: false,
            show_about: false,
            // CAPT_AUTHOR=1 opens the card on start: layout checks of the dialog.
            show_author: std::env::var_os("CAPT_AUTHOR").is_some(),
            screenshot,
            frames: 0,
            shot_requested: false,
            shot_saved: false,
            demo,
            scroll: None,
        };
        app.start_live();
        app.note(
            Level::Info,
            format!(
                "Встроенный архив: {} · файлов {}",
                if app.package.is_some() { "прочитан" } else { "не прочитан" },
                app.package.as_ref().map(|p| p.file_count()).unwrap_or(0)
            ),
        );
        // The read-only pass uses the original's own rules and counter
        // (0x403fb4, 0x4015a5); its result goes into the log at startup.
        let check = app.package.as_ref().and_then(|p| match &p.verification {
            Some(Ok(v)) => Some((
                Level::Info,
                format!(
                    "Чтение по правилам оригинала: {} файлов, {} байт; счётчик 0x4015a5 — {} Б ({} %, обновлений {})",
                    v.files,
                    v.bytes,
                    v.counted,
                    v.percent,
                    v.updates
                ),
            )),
            Some(Err(e)) => Some((Level::Bad, format!("Правила распаковки: {e}"))),
            None => None,
        });
        if let Some((level, text)) = check {
            app.note(level, text);
        }
        // The driver set is unpacked quietly at start: later the install
        // button has nothing left to fail on.
        match bundle::ensure_capt() {
            Ok(_) => app.note(Level::Info, format!("Встроенный драйвер готов: {} файлов", install::capt_file_count())),
            Err(e) => app.note(Level::Bad, e),
        }
        // Layout self-check: the tallest main screen, with files waiting.
        if app.demo == Demo::Printing {
            app.print_what = "Пробная страница".into();
            app.print_stage = "Передаю страницу: 42%".into();
            app.print_progress = 0.42;
            app.print_started = Instant::now() - Duration::from_secs(18);
        }
        if app.demo == Demo::Files {
            let dir = std::env::temp_dir();
            let samples = [
                ("Инструкция по установке.txt", 4_820, jobs::State::Waiting, ""),
                ("Договор №14.docx", 118_400, jobs::State::Waiting, ""),
                (
                    "Фотография паспорта.jpg",
                    1_840_000,
                    jobs::State::Waiting,
                    "",
                ),
                (
                    "Схема подключения.pdf",
                    2_310_000,
                    jobs::State::Sent,
                    "открыт в программе просмотра",
                ),
            ];
            app.jobs = samples
                .iter()
                .map(|(name, size, state, note)| {
                    let path = dir.join(name);
                    let kind = jobs::classify(&path);
                    jobs::Job {
                        kind,
                        name: (*name).to_string(),
                        path,
                        state: *state,
                        note: (*note).to_string(),
                        size: *size,
                        sheets: if kind == jobs::Kind::Image { 1 } else { 0 },
                    }
                })
                .collect();
        }
        if app.demo == Demo::Batch {
            let dir = std::env::temp_dir();
            app.jobs = (1..=25)
                .map(|n| {
                    let name = format!("Скан {n:02}.jpg");
                    jobs::Job {
                        kind: jobs::Kind::Image,
                        name,
                        path: dir.join(format!("scan-{n:02}.jpg")),
                        state: if n <= 3 {
                            if n == 3 {
                                jobs::State::Queued
                            } else {
                                jobs::State::Sent
                            }
                        } else {
                            jobs::State::Waiting
                        },
                        note: if n == 3 {
                            "готовится".to_string()
                        } else {
                            String::new()
                        },
                        size: 1_200_000 + n * 37_000,
                        sheets: 1,
                    }
                })
                .collect();
            app.batch_total = 25;
            app.batch_done = 2;
            app.print_what = "Скан 03.jpg".into();
            app.print_stage = "Передаю страницу: 42%".into();
            app.print_progress = 0.42;
            app.print_started = Instant::now() - Duration::from_secs(26);
        }
        app.start_monitor();
        if app.tray_ready {
            app.note(Level::Info, "Значок в трее готов: программа может работать свёрнутой");
        } else {
            app.note(Level::Warn, "Системный трей недоступен — окно будет закрываться обычным образом");
        }
        app
    }

    fn note(&mut self, level: Level, text: impl Into<String>) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let stamp = format!("{:02}:{:02}:{:02}", (now / 3600) % 24, (now / 60) % 60, now % 60);
        self.log.push(LogLine {
            at: stamp,
            level,
            text: text.into(),
        });
        if self.log.len() > 400 {
            self.log.remove(0);
        }
    }

    /// Ask Windows which printer devices are attached right now. Runs in the
    /// background: PowerShell takes a second or two, the window must not wait.
    fn start_live(&mut self) {
        if self.live_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(diag::live_check());
        });
        self.live_rx = Some(rx);
        self.live_started = Instant::now();
    }

    /// The one switch for the network printer: the title-bar button and the
    /// settings page both call it.
    fn toggle_net(&mut self, on: bool) {
        self.net_on = on;
        sys::write_setting("net", if on { "1" } else { "0" });
        if on {
            self.net_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            net::serve(self.net_port, self.net_stop.clone());
            net::rescan(self.net_port, capt::Printer::present(), true);
        } else {
            self.net_stop
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn refresh(&mut self) {
        self.snap = diag::snapshot();
        self.port = install::lbp810_port_with(&self.live.device_ids, self.live.usb_printer);
        if !self.snap.queues.iter().any(|q| q.name == self.queue_pick) {
            self.queue_pick = self
                .snap
                .queues
                .iter()
                .find(|q| q.name.eq_ignore_ascii_case(bundle::QUEUE_NAME))
                .map(|q| q.name.clone())
                .or_else(|| {
                    self.snap
                        .queues
                        .iter()
                        .find(|q| q.driver.to_ascii_uppercase().contains("LBP3010"))
                        .map(|q| q.name.clone())
                })
                .unwrap_or_default();
        }
        self.note(Level::Info, "Состояние системы перечитано");
        // A rebind or a replugged cable changes the port, so the attached-device
        // check runs again with every manual refresh.
        self.start_live();
    }

    fn our_queue(&self) -> Option<&diag::Queue> {
        self.snap
            .queues
            .iter()
            .find(|q| q.name.eq_ignore_ascii_case(bundle::QUEUE_NAME))
            .or_else(|| self.snap.queues.iter().find(|q| q.name.to_ascii_uppercase().contains("LBP-810")))
            .or_else(|| {
                self.snap
                    .queues
                    .iter()
                    .find(|q| q.driver.to_ascii_uppercase().contains("LBP3010"))
            })
    }

    /// Take the background check's answer: it is the only place that knows
    /// which of the registry entries is a device Windows sees attached now.
    fn apply_live(&mut self, live: diag::Live) {
        if let Some(err) = &live.error {
            self.note(Level::Warn, format!("Проверка системы: {err}"));
        }
        self.live = live;
        self.live_rx = None;
        self.port = install::lbp810_port_with(&self.live.device_ids, self.live.usb_printer);
    }

    /// The queue points at one USB port and the printer sits on another: the
    /// cable was moved to a different socket. Nothing is broken — the queue
    /// just has to follow the device.
    fn port_moved(&self) -> Option<(String, String)> {
        if self.demo == Demo::Moved {
            return Some(("USB001".to_string(), "USB002".to_string()));
        }
        let q = self.our_queue()?;
        let p = self.port.as_ref()?;
        if q.port.is_empty() || p.port.is_empty() {
            return None;
        }
        if !q.port.to_ascii_uppercase().starts_with("USB") {
            return None;
        }
        if q.port.eq_ignore_ascii_case(&p.port) {
            return None;
        }
        Some((q.port.clone(), p.port.clone()))
    }

    /// True when Windows sees the printer attached right now. None until the
    /// background check has answered, so the window never flashes a warning.
    fn printer_seen(&self) -> Option<bool> {
        if let crate::capt::Transport::Net(_, _) = crate::capt::transport() {
            return Some(self.net_seen.load(Ordering::Relaxed));
        }
        if self.live_rx.is_some() || self.live.error.is_some() {
            return None;
        }
        Some(
            self.live.usb_printer
                || self
                    .live
                    .device_ids
                    .iter()
                    .any(|id| capt_devices::from_instance_id(id).is_some_and(|device| device.ready())),
        )
    }

    /// One plain line under the chips: which port the printer is on and that it
    /// is not a choice.
    fn port_line(&self) -> Option<String> {
        if let crate::capt::Transport::Net(host, port) = crate::capt::transport() {
            if host.is_empty() {
                return Some("Печать по сети: адрес принтера не выбран".into());
            }
            return Some(match self.printer_seen() {
                Some(true) => format!("Печать по сети: {host}:{port} — принтер отвечает."),
                Some(false) => format!("Печать по сети: {host}:{port} — принтер не отвечает."),
                None => format!("Печать по сети: {host}:{port} — проверяю."),
            });
        }
        if let Some((old, new)) = self.port_moved() {
            return Some(format!(
                "Принтер подключён к {new}, а очередь смотрит на {old} — перевяжем одной кнопкой."
            ));
        }
        if let Some(p) = &self.port {
            if !p.port.is_empty() {
                return Some(match self.printer_seen() {
                    Some(true) => format!(
                        "Порт {} — принтер подключён; менять не нужно, подойдёт любой USB-порт.",
                        p.port
                    ),
                    Some(false) => format!(
                        "Windows помнит принтер на порту {} — кабель сейчас не виден. Подойдёт любой USB-порт.",
                        p.port
                    ),
                    None => format!(
                        "Порт {} — просто номер гнезда. Подойдёт любой USB-порт; проверяю, подключён ли кабель.",
                        p.port
                    ),
                });
            }
        }
        let q = self.our_queue()?;
        if !q.port.is_empty() && q.port.to_ascii_uppercase().starts_with("USB") {
            return Some(format!(
                "Очередь ждёт принтер на {}, но кабель сейчас не виден. Воткните его в любой свободный USB-порт.",
                q.port
            ));
        }
        None
    }

    fn driver_ready(&self) -> bool {
        let in_store = self
            .snap
            .drivers64
            .iter()
            .any(|d| d.to_ascii_uppercase().contains("LBP3010"));
        let live = self.live.drivers.iter().any(|d| d.to_ascii_uppercase().contains("LBP3010"));
        in_store || live
    }

    fn spooler_ok(&self) -> bool {
        let by_live = self
            .live
            .spooler
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("running"))
            .unwrap_or(false);
        let by_mon = self
            .mon
            .spooler
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("running") || s == "Running")
            .unwrap_or(false);
        by_live || by_mon || self.live.spooler.is_none()
    }

    fn phase(&self) -> Phase {
        match self.demo {
            Demo::Working => return Phase::Working,
            Demo::Ready | Demo::Files | Demo::Printing | Demo::Batch => return Phase::Ready,
            Demo::Setup => return Phase::NeedsSetup,
            Demo::Moved => return Phase::Attention,
            Demo::None => {}
        }
        if self.auto_running {
            return Phase::Working;
        }
        match self.our_queue() {
            Some(q) => {
                let port_known = !q.port.is_empty() || self.port.is_some();
                let offline = self
                    .mon
                    .queue
                    .as_ref()
                    .map(|m| m.offline)
                    .unwrap_or(false);
                if !self.inbox_ready() {
                    // Without the receiving queue a page from Word still goes
                    // to the dead driver, so "all ready" would be a lie.
                    Phase::NeedsSetup
                } else if self.port_moved().is_some() || !port_known || offline {
                    Phase::Attention
                } else {
                    Phase::Ready
                }
            }
            None => {
                // A build without the Canon driver has no queue to look for.
                // The device is found on the cable and the only queue programs
                // print to is «Некромант», so that queue is the whole check.
                if self.inbox_ready() {
                    Phase::Ready
                } else {
                    Phase::NeedsSetup
                }
            }
        }
    }

    fn headline(&self) -> (String, String) {
        let unseen = self.printer_seen() == Some(false);
        if !self.inbox.is_empty() {
            return if self.inbox_ready() {
                (
                    "Задание из другой программы ждёт".into(),
                    "Страница пришла на принтер «Некромант» уже готовой: программа свёрстала \
                     её сама, поэтому поля и шрифты остаются её собственными. Кнопка ниже \
                     печатает её на LBP-810."
                        .into(),
                )
            } else {
                (
                    "Приём заданий ещё не включён".into(),
                    "Программе нужен свой принтер. Одна кнопка создаст «Некромант» и назначит \
                     его по умолчанию."
                        .into(),
                )
            };
        }
        if self.phase() == Phase::Ready && unseen && !self.paper_fault {
            let (title, sub) = match crate::capt::transport() {
                crate::capt::Transport::Net(host, _) if host.is_empty() => (
                    "Принтер не выбран".to_string(),
                    "Печать по сети включена, но адрес принт-сервера пуст. Нажмите «Найти в сети» \
                     в разделе «Принтер и печать»."
                        .to_string(),
                ),
                crate::capt::Transport::Net(host, port) => (
                    "Принтер не отвечает".to_string(),
                    format!(
                        "Драйвер и очередь на месте, но принтер {host}:{port} не отвечает. \
                         Проверьте, что он включён и принт-сервер на роутере работает."
                    ),
                ),
                _ => (
                    "Принтер не виден".to_string(),
                    "Драйвер и очередь на месте. Вставьте кабель в любой свободный USB-порт — номер порта не важен, он определится сам.".to_string(),
                ),
            };
            return (title, sub);
        }
        if self.paper_fault && self.phase() == Phase::Ready {
            let sub = if unseen {
                "Страницы сохраняются в файл, на устройство ничего не уходит. Когда принтер починят, вставьте кабель в любой USB-порт — порт найдётся сам."
            } else {
                "Соберите страницу и откройте её в любой программе — или распечатайте, когда принтер починят."
            };
            return ("Можно готовить листы".into(), sub.into());
        }
        match self.phase() {
            Phase::Ready => (
                "Всё готово".into(),
                "Драйвер и очередь на месте. Можно отправлять страницы на печать.".into(),
            ),
            Phase::NeedsSetup => (
                "Пока не настроено".into(),
                "Одна кнопка. Windows один раз спросит разрешение — это нормально.".into(),
            ),
            Phase::Attention => {
                if let Some((old, new)) = self.port_moved() {
                    (
                        format!("Принтер теперь на {new}"),
                        format!(
                            "Очередь смотрит на {old}. Переставлять кабель не нужно: одна кнопка перевяжет её на {new}, и печать пойдёт как обычно."
                        ),
                    )
                } else {
                    (
                        "Нужен принтер".into(),
                        "Очередь есть, но кабель сейчас не виден. Воткните его в любой свободный USB-порт и повторите настройку.".into(),
                    )
                }
            }
            Phase::Working => (
                "Готовлю печать".into(),
                "Ставлю драйвер и создаю очередь. Всё, что ответит Windows, останется в отчёте.".into(),
            ),
        }
    }

    fn start_monitor(&mut self) {
        if self.mon_rx.is_some() {
            return;
        }
        let hint = self
            .our_queue()
            .map(|q| q.name.clone())
            .unwrap_or_else(|| self.queue_pick.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(diag::monitor(&hint));
        });
        self.mon_rx = Some(rx);
        self.mon_at = Instant::now();
    }

    fn apply_monitor(&mut self, m: diag::Monitor) {
        // A jam or an open cover is the printer's own message: show it at once
        // and say it once, instead of letting the person find it in the tray.
        let fault = m.printer_fault.clone();
        if fault != self.printer_fault {
            if let Some(text) = &fault {
                self.note(Level::Bad, format!("Принтер: {text}."));
            }
            self.printer_fault = fault;
        }
        if let Some(q) = &m.queue {
            self.note(
                Level::Info,
                format!(
                    "Очередь «{}»: заданий {}, порт {}",
                    q.name,
                    q.jobs,
                    if q.port.is_empty() { "не указан" } else { &q.port }
                ),
            );
        }
        self.mon = m;
        self.mon_rx = None;
    }

    // ---------- setup ----------

    fn start_setup(&mut self) {
        if self.auto_running {
            return;
        }
        if let Err(e) = bundle::ensure_capt() {
            self.auto_msg = Some((Level::Bad, e.clone()));
            self.note(Level::Bad, e);
            return;
        }
        let log = self.auto_log_path.clone();
        let inputs = setup::Inputs {
            capt_dir: install::capt_path_string(),
            model: bundle::CAPT_MODEL.to_string(),
            queue: bundle::QUEUE_NAME.to_string(),
            receiver: bundle::RECEIVER_NAME.to_string(),
            receiver_driver: bundle::RECEIVER_DRIVER.to_string(),
            port_hint: self
                .port
                .as_ref()
                .map(|p| p.port.clone())
                .or_else(|| self.our_queue().map(|q| q.port.clone()))
                .unwrap_or_default(),
            log: log.display().to_string(),
        };
        let script = match setup::write_script(&inputs, &sys::app_dir().join("logs")) {
            Ok(p) => p,
            Err(e) => {
                self.auto_msg = Some((Level::Bad, e.clone()));
                self.note(Level::Bad, e);
                return;
            }
        };
        std::fs::create_dir_all(log.parent().unwrap_or(&log)).ok();
        let _ = std::fs::remove_file(&log);
        self.auto_steps = steps_template();
        self.auto_detail.clear();
        self.auto_seen = 0;
        self.auto_any_marker = false;
        self.auto_msg = None;
        self.auto_started = Instant::now();
        match setup::launch(&script) {
            Ok(()) => {
                self.auto_running = true;
                self.page = Page::Home;
                self.note(
                    Level::Info,
                    "Запущена установка: один запрос прав администратора, дальше всё автоматически",
                );
            }
            Err(e) => {
                self.auto_msg = Some((Level::Bad, e.clone()));
                self.note(Level::Bad, e);
            }
        }
    }

    fn poll_setup(&mut self) {
        if !self.auto_running {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&self.auto_log_path) {
            let lines: Vec<&str> = text.lines().collect();
            if lines.len() >= self.auto_seen {
                for line in &lines[self.auto_seen..] {
                    if let Some(rest) = line.trim().trim_start_matches('\u{feff}').strip_prefix(setup::LOG) {
                        let rest = rest.trim();
                        if !rest.is_empty() {
                            self.auto_detail.push(rest.to_string());
                            if self.auto_detail.len() > 400 {
                                self.auto_detail.remove(0);
                            }
                        }
                        continue;
                    }
                    if let Some(p) = setup::parse_line(line) {
                        self.auto_any_marker = true;
                        let key = if p.key == "spooler" { "admin" } else { p.key.as_str() };
                        if let Some(step) = self.auto_steps.iter_mut().find(|s| s.key == key) {
                            step.state = p.state.clone();
                            step.text = p.text.clone();
                        }
                        match p.state.as_str() {
                            "ok" => self.note(Level::Ok, format!("{}: {}", p.key, p.text)),
                            "fail" => self.note(Level::Bad, format!("{}: {}", p.key, p.text)),
                            "skip" => self.note(Level::Warn, format!("{}: {}", p.key, p.text)),
                            _ => self.note(Level::Info, format!("{}: {}", p.key, p.text)),
                        }
                        if p.key == "done" {
                            self.auto_running = false;
                            self.auto_msg = Some((
                                if p.state == "ok" { Level::Ok } else { Level::Bad },
                                p.text.clone(),
                            ));
                            self.refresh();
                            self.start_monitor();
                        }
                    }
                }
            }
            self.auto_seen = lines.len();
        }
        if self.auto_running && self.auto_started.elapsed() > Duration::from_secs(240) {
            self.auto_running = false;
            let text = if self.auto_any_marker {
                "Установка идёт слишком долго. Откройте подробный отчёт в настройках."
            } else {
                "Установка не началась: окно разрешения администратора закрыли?"
            };
            self.auto_msg = Some((Level::Bad, text.into()));
            self.note(Level::Bad, text);
        } else if self.auto_running
            && !self.auto_any_marker
            && self.auto_started.elapsed() > Duration::from_secs(70)
        {
            self.auto_running = false;
            let text = "Установка не началась: окно разрешения администратора закрыли? Нажмите «Повторить настройку».";
            self.auto_msg = Some((Level::Warn, text.into()));
            self.note(Level::Warn, text);
        }
    }

    fn test_page(&mut self) {
        if self.print_rx.is_some() {
            self.print_msg = Some((Level::Info, "Страница ещё идёт — дождитесь конца или нажмите «Отменить».".into()));
            return;
        }
        if self.paper_fault {
            let text = "Принтер не берёт бумагу — пробную страницу не отправляю. Сохраните лист в файл.";
            self.print_msg = Some((Level::Warn, text.into()));
            self.note(Level::Warn, text);
            return;
        }
        let queue = self
            .our_queue()
            .map(|q| q.name.clone())
            .unwrap_or_else(|| self.queue_pick.clone());
        if queue.is_empty() {
            self.print_msg = Some((Level::Bad, "Сначала создайте очередь".into()));
            return;
        }
        // On this printer a Windows test sheet is a trap: the queue is bound to
        // a CAPT 3 driver whose stream the LBP-810 firmware never reads, so the
        // engine turns for a few seconds, drops the data and stops without
        // touching the paper. The capsule's own sheet goes straight over CAPT.
        if capt::is_lbp_queue(&queue) {
            if self.paper != print::Paper::A4 {
                let text = "Капсула говорит с LBP-810 напрямую и печатает на A4. Выберите A4 — или сохраните лист в файл.";
                self.print_msg = Some((Level::Warn, text.into()));
                self.note(Level::Warn, text);
                return;
            }
            if !capt::Printer::present() {
                let text = match capt::transport() {
                    capt::Transport::Net(host, _) if host.is_empty() => {
                        "Адрес принтера не выбран. Нажмите «Найти в сети» в разделе «Принтер и печать».".to_string()
                    }
                    capt::Transport::Net(host, port) => format!(
                        "Принтер не отвечает по сети {host}:{port}. Проверьте, что он включён, \
                         и что принт-сервер на роутере включён и двусторонний."
                    ),
                    _ => "Принтер сейчас не виден на USB. Вставьте кабель в любой свободный порт и повторите: очередь тут не поможет, капсула печатает мимо неё.".into(),
                };
                self.print_msg = Some((Level::Bad, text.clone()));
                self.note(Level::Bad, text);
                return;
            }
            let lines = self.layout_lines(&print::sample_text());
            self.start_print(task::Request {
                what: "Пробная страница".into(),
                queue,
                paper: self.paper,
                margin_mm: self.margin_mm,
                font_pt: 10.5,
                body: task::Body::Text(lines),
                job: None,
            });
            return;
        }
        self.start_print(task::Request {
            what: "Пробная страница Windows".into(),
            queue: queue.clone(),
            paper: self.paper,
            margin_mm: self.margin_mm,
            font_pt: 10.5,
            body: task::Body::WindowsTestPage(queue),
            job: None,
        });
    }

    // ---------- pages other programs send to «Некромант» ----------

    /// Whether pages can arrive at all: the receiver queue exists, or at least
    /// the folder it writes into does.
    fn inbox_ready(&self) -> bool {
        self.inbox_state.is_some() || inbox::port_dir().is_dir()
    }

    /// Read the receiving folder and the queue that feeds it. Cheap: a folder
    /// listing and one queue query, no printer is opened.
    fn poll_inbox(&mut self) {
        if self.inbox_at.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.inbox_at = Instant::now();
        self.inbox = inbox::arrivals();
        self.inbox_state = spool::queue_state(bundle::RECEIVER_NAME).ok();
        if let Ok(jobs) = spool::jobs(bundle::RECEIVER_NAME) {
            for job in jobs.iter().rev() {
                let name = job.name.trim().to_string();
                if !name.is_empty() && !self.inbox_names.iter().any(|n| n == &name) {
                    self.inbox_names.push(name);
                }
            }
        }
        if self.inbox_names.len() > 8 {
            let drop = self.inbox_names.len() - 8;
            self.inbox_names.drain(0..drop);
        }
        self.inbox_error = None;
    }

    /// What to call one arrival in the window. The port file itself is always
    /// job.pdf, so the document name comes from the queue when it is known.
    fn arrival_label(&self, arrival: &inbox::Arrival) -> String {
        if let Some(name) = self.inbox_names.last() {
            if !name.trim().is_empty() {
                return name.trim().to_string();
            }
        }
        format!("Страница из другой программы")
    }

    /// Take the next finished page on its own, if the person asked for that.
    /// Never during the screenshot run: a check must not print paper.
    fn consider_inbox(&mut self) {
        if !self.capture_auto
            || self.printing()
            || self.paper_fault
            || self.screenshot.is_some()
        {
            return;
        }
        let next = self
            .inbox
            .iter()
            .find(|a| a.finished() && !self.capture_failed.contains(&arrival_key(a)))
            .cloned();
        if let Some(arrival) = next {
            self.start_arrival(arrival);
        }
    }

    fn start_arrival(&mut self, arrival: inbox::Arrival) {
        let label = self.arrival_label(&arrival);
        match inbox::claim(&arrival) {
            Ok(path) => {
                self.print_arrival = Some(path.clone());
                self.start_print(task::Request {
                    what: label.clone(),
                    queue: self.queue_pick.clone(),
                    paper: print::Paper::A4,
                    margin_mm: self.margin_mm,
                    font_pt: 10.5,
                    body: task::Body::Arrival { path, name: label },
                    job: None,
                });
                // The file left the folder: look again on the next frame.
                self.inbox_at = Instant::now() - Duration::from_secs(5);
            }
            Err(e) => {
                self.inbox_error = Some(e.clone());
                self.note(Level::Warn, e);
                self.inbox_at = Instant::now() - Duration::from_secs(5);
            }
        }
    }

    fn discard_arrival(&mut self, arrival: &inbox::Arrival) {
        match inbox::discard(arrival) {
            Ok(()) => {
                let text = format!("Задание «{}» убрано", arrival.name());
                self.note(Level::Info, text.clone());
                self.print_msg = Some((Level::Info, text));
            }
            Err(e) => {
                self.note(Level::Bad, e.clone());
                self.print_msg = Some((Level::Bad, e));
            }
        }
        self.inbox_at = Instant::now() - Duration::from_secs(5);
    }

    fn discard_all_arrivals(&mut self) {
        let all = self.inbox.clone();
        let mut done = 0usize;
        let mut last_error = String::new();
        for arrival in &all {
            match inbox::discard(arrival) {
                Ok(()) => done += 1,
                Err(e) => last_error = e,
            }
        }
        let text = if last_error.is_empty() {
            format!("Убрано заданий: {done}")
        } else {
            format!("Убрано {done} из {}. {last_error}", all.len())
        };
        self.note(Level::Info, text.clone());
        self.print_msg = Some((
            if last_error.is_empty() {
                Level::Info
            } else {
                Level::Warn
            },
            text,
        ));
        self.inbox_at = Instant::now() - Duration::from_secs(5);
    }

    /// The card that appears on the main screen when another program has sent
    /// a page: it can be printed by the capsule or thrown away.
    fn inbox_card(&mut self, ui: &mut egui::Ui) {
        if self.inbox.is_empty() && self.inbox_error.is_none() && self.inbox_ready() {
            return;
        }
        ui.set_max_width(560.0);
        let ready = self.inbox_ready();
        let mut print_now: Option<inbox::Arrival> = None;
        let mut remove_now: Option<inbox::Arrival> = None;
        let mut setup = false;
        let mut clear_all = false;
        Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(14.0))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(Margin::symmetric(16.0, 12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    dot(ui, if ready { GREEN } else { RED }, 3.5);
                    ui.label(
                        RichText::new("Приём заданий «Некромант»")
                            .size(12.0)
                            .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let right = match (&self.inbox_state, ready) {
                            (Some(state), _) => format!(
                                "порт {} · ждут: {}",
                                shorten(&state.port, 26),
                                self.inbox.len()
                            ),
                            (None, true) => format!("ждут: {}", self.inbox.len()),
                            (None, false) => "приём не настроен".to_string(),
                        };
                        ui.label(RichText::new(right).size(11.5).color(DIM));
                    });
                });
                ui.add_space(5.0);
                for arrival in self.inbox.iter().take(3) {
                    let label = self.arrival_label(arrival);
                    let finished = arrival.finished();
                    ui.horizontal(|ui| {
                        dot(ui, if finished { AMBER } else { DIM }, 3.0);
                        ui.label(RichText::new(shorten(&label, 30)).size(12.0).color(TEXT));
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                arrival.kind(),
                                jobs::human_size(arrival.bytes)
                            ))
                            .size(10.5)
                            .color(DIM),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Убрать").size(11.0).color(DIM),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                remove_now = Some(arrival.clone());
                            }
                            if ui
                                .add_enabled(
                                    finished && !self.printing() && !self.paper_fault,
                                    egui::Button::new(
                                        RichText::new("Напечатать").size(11.0),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                print_now = Some(arrival.clone());
                            }
                        });
                    });
                    ui.label(
                        RichText::new(if finished {
                            "    готова к печати — страница уже свёрстана той программой"
                        } else {
                            "    записывается, подождите"
                        })
                        .size(10.0)
                        .color(DIM),
                    );
                }
                if self.inbox.len() > 3 {
                    ui.label(
                        RichText::new(format!("    и ещё {}", self.inbox.len() - 3))
                            .size(10.0)
                            .color(DIM),
                    );
                }
                if let Some(err) = &self.inbox_error {
                    ui.add_space(4.0);
                    notice(ui, Level::Bad, &shorten(err, 160));
                }
                if !ready {
                    ui.add_space(6.0);
                    notice(
                        ui,
                        Level::Warn,
                        "Приём ещё не включён: у программы нет своего принтера, поэтому Word \
                         отправляет страницу старому драйверу, а тот не умеет говорить с \
                         LBP-810. Одна кнопка ниже создаст принтер «Некромант».",
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !ready && ui.button("Включить приём заданий").clicked() {
                        setup = true;
                    }
                    if !self.inbox.is_empty() && ui.button("Убрать все").clicked() {
                        clear_all = true;
                    }
                    ui.label(
                        RichText::new("Сюда печатают Word, Chrome и просмотр PDF.")
                            .size(10.0)
                            .color(DIM),
                    );
                });
            });
        if setup {
            self.start_setup();
        }
        if let Some(arrival) = print_now {
            self.start_arrival(arrival);
        }
        if let Some(arrival) = remove_now {
            self.discard_arrival(&arrival);
        }
        if clear_all {
            self.discard_all_arrivals();
        }
    }

    // ---------- printing, off the window's thread ----------

    fn printing(&self) -> bool {
        self.print_rx.is_some() || matches!(self.demo, Demo::Printing | Demo::Batch)
    }

    /// Hand a job to the worker. If a page is already going out, the job waits
    /// its turn instead of opening the device twice.
    fn start_print(&mut self, req: task::Request) {
        if self.printing() {
            self.print_queue.push(req);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.print_stage = "Готовлю задание".into();
        self.print_progress = 0.0;
        self.print_what = req.what.clone();
        self.print_started = Instant::now();
        self.note(Level::Info, format!("Печать: {}", req.what));
        self.print_rx = Some(task::spawn(req, cancel.clone()));
        self.print_cancel = Some(cancel);
    }

    /// Ask the worker to stop. The printer gets the clear commands, the queue
    /// job is aborted, and the window stays as it is.
    fn cancel_print(&mut self) {
        if let Some(flag) = &self.print_cancel {
            flag.store(true, Ordering::Relaxed);
            self.print_stage = "Отменяю…".into();
        }
        self.print_queue.clear();
        self.batch_total = 0;
        self.batch_done = 0;
    }

    fn poll_print(&mut self) {
        let mut done = None;
        if let Some(rx) = &self.print_rx {
            while let Ok(event) = rx.try_recv() {
                match event {
                    task::Event::Stage(text, part) => {
                        self.print_stage = text;
                        self.print_progress = part;
                    }
                    task::Event::Done(result, job) => done = Some((result, job)),
                }
            }
        }
        if let Some((result, job)) = done {
            self.print_rx = None;
            self.print_cancel = None;
            self.apply_print_result(result, job);
        }
    }

    fn apply_print_result(&mut self, result: Result<String, String>, job: Option<usize>) {
        let what = std::mem::take(&mut self.print_what);
        let arrival = self.print_arrival.take();
        if arrival.is_none() && job.is_some() {
            self.batch_done = (self.batch_done + 1).min(self.batch_total.max(1));
        }
        match result {
            Ok(note) => {
                self.pickup_fails = 0;
                if let Some(path) = &arrival {
                    // The page has been printed: its copy in the work folder is
                    // no longer needed.
                    let _ = std::fs::remove_file(path);
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::remove_dir(dir);
                    }
                    self.print_msg = Some((Level::Ok, format!("{what}: {note}")));
                    self.note(Level::Ok, format!("{what}: {note}"));
                    self.inbox_at = Instant::now() - Duration::from_secs(5);
                } else {
                    match job {
                        Some(i) if i < self.jobs.len() => {
                            self.jobs[i].state = jobs::State::Sent;
                            self.jobs[i].note = note.clone();
                            let name = self.jobs[i].name.clone();
                            self.job_msg = Some((Level::Ok, format!("«{name}»: {note}")));
                            self.note(Level::Ok, format!("«{name}»: {note}"));
                        }
                        _ => {
                            self.print_msg = Some((Level::Ok, format!("{what}: {note}")));
                            self.note(Level::Ok, format!("{what}: {note}"));
                        }
                    }
                }
            }
            Err(e) => {
                // A page the person stopped is not a fault: it goes back to the
                // waiting list so it can be sent again later.
                let cancelled = e.contains("отменена");
                if let Some(path) = arrival {
                    // One failure is an answer, not a reason to try the same
                    // page on every poll. The page itself is kept in the drop
                    // folder, so it can be printed again by hand.
                    let key = format!("{}:{}", path.display(), std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0));
                    if !cancelled && !self.capture_failed.contains(&key) {
                        self.capture_failed.push(key);
                    }
                    let kept = keep_failed_page(&path);
                    self.print_msg = Some((
                        if cancelled { Level::Info } else { Level::Bad },
                        format!("{what}: {e}"),
                    ));
                    self.note(Level::Info, format!("{what}: {e}"));
                    if let Some(kept) = kept {
                        self.note(
                            Level::Info,
                            format!("Страница сохранена: {}", kept.display()),
                        );
                    }
                    self.inbox_at = Instant::now() - Duration::from_secs(5);
                } else {
                    match job {
                        Some(i) if i < self.jobs.len() => {
                            self.jobs[i].state = if cancelled {
                                jobs::State::Waiting
                            } else {
                                jobs::State::Failed
                            };
                            self.jobs[i].note = if cancelled {
                                "отменено".to_string()
                            } else {
                                e.clone()
                            };
                            let name = self.jobs[i].name.clone();
                            self.job_msg = Some((
                                if cancelled { Level::Info } else { Level::Bad },
                                format!("«{name}»: {e}"),
                            ));
                            self.note(Level::Info, format!("«{name}»: {e}"));
                        }
                        _ => {
                            self.print_msg = Some((
                                if cancelled { Level::Info } else { Level::Bad },
                                e.clone(),
                            ));
                            self.note(Level::Info, format!("{what}: {e}"));
                        }
                    }
                }
                // A batch is not a reason to keep pushing sheets into a
                // printer that just answered with a fault: the rest go back to
                // the waiting list and the person sees where it stopped.
                if job.is_some() && self.batch_total > 1 && !cancelled {
                    let left = self.print_queue.len();
                    self.print_queue.clear();
                    for item in &mut self.jobs {
                        if item.state == jobs::State::Queued {
                            item.state = jobs::State::Waiting;
                            item.note = "ждёт".into();
                        }
                    }
                    if left > 0 {
                        let text = format!(
                            "Пачка остановлена на листе {} из {}: {left} файл(ов) остались ждать. \
                             Причина выше — исправьте её и нажмите «Печать всех» ещё раз.",
                            self.batch_done.min(self.batch_total),
                            self.batch_total
                        );
                        self.job_msg = Some((Level::Warn, text.clone()));
                        self.note(Level::Warn, text);
                    }
                    self.batch_total = 0;
                    self.batch_done = 0;
                }
                self.pickup_trouble(&e);
            }
        }
        if let Some(next) = self.print_queue.first().cloned() {
            self.print_queue.remove(0);
            self.start_print(next);
        } else if self.batch_total > 0 && self.batch_done >= self.batch_total {
            // The batch is over: the next single file starts its own count.
            self.batch_total = 0;
            self.batch_done = 0;
        }
    }

    /// "лист 3 из 25" while a batch is going out, otherwise the file's name.
    fn batch_line(&self) -> String {
        if self.batch_total > 1 {
            let current = (self.batch_done + 1).min(self.batch_total);
            format!("лист {current} из {}", self.batch_total)
        } else {
            self.print_what.clone()
        }
    }

    /// The page that is going out: the stage, a bar, and a way to stop it.
    fn print_progress_ui(&mut self, ui: &mut egui::Ui) {
        if !self.printing() {
            return;
        }
        let seconds = self.print_started.elapsed().as_secs();
        Frame::none()
            .fill(CARD2)
            .rounding(Rounding::same(12.0))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(Margin::symmetric(12.0, 9.0))
            .show(ui, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0).color(BLUE));
                    ui.label(
                        RichText::new(if self.batch_total > 1 {
                            format!("{} · {} с", self.batch_line(), seconds)
                        } else {
                            format!("{} · {} с", self.print_what, seconds)
                        })
                        .size(12.0)
                        .color(TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("Отменить").size(11.0).color(RED)).frame(false))
                            .clicked()
                        {
                            self.cancel_print();
                        }
                    });
                });
                if self.batch_total > 1 {
                    ui.label(
                        RichText::new(format!("файл: {}", shorten(&self.print_what, 46)))
                            .size(10.0)
                            .color(DIM),
                    );
                }
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(self.print_progress)
                        .desired_width(500.0)
                        .text(RichText::new(self.print_stage.clone()).size(11.0)),
                );
                if seconds >= 45 {
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(
                            "Дольше обычного листа. Если принтер молчит — «Отменить» безопаснее, чем ждать.",
                        )
                        .size(10.0)
                        .color(AMBER),
                    );
                }
            });
    }

    /// The engine spun and the sheet stayed in the tray. Sending the same page
    /// again changes nothing, so after the second identical run the capsule
    /// stops handing data to the device on its own and says why.
    fn pickup_trouble(&mut self, err: &str) {
        if !capt::pickup_failed(err) {
            return;
        }
        self.pickup_fails += 1;
        crate::counters::add_pickup_failure();
        if self.pickup_fails < 2 || self.paper_fault {
            return;
        }
        self.paper_fault = true;
        sys::write_setting("paper_fault", "1");
        let text = "Две попытки подряд кончились одинаково: мотор работает, лист остаётся в лотке. Отправку на устройство я выключил — листы теперь сохраняются в файл. Проверьте колоду и ролик захвата, потом снимите галочку в настройках.";
        self.print_msg = Some((Level::Warn, text.into()));
        self.note(Level::Warn, text);
    }

    /// Lay the text out exactly like the preview, then hand those lines to the
    /// queue. Same font size, same margins, same paper — so what is previewed
    /// is what comes out.
    fn layout_lines(&self, text: &str) -> Vec<String> {
        match &self.renderer {
            Some(r) => {
                let dpi = print::PREVIEW_DPI as f32;
                let px = 10.5 * dpi / 72.0;
                let (w_mm, _) = self.paper.mm();
                let usable = (w_mm - 2.0 * self.margin_mm) / 25.4 * dpi;
                r.wrap(text, px, usable)
            }
            None => text.lines().map(|s| s.to_string()).collect(),
        }
    }

    fn print_text_page(&mut self) {
        if self.printing() {
            self.print_msg = Some((Level::Info, "Страница ещё идёт — дождитесь конца или нажмите «Отменить».".into()));
            return;
        }
        if self.paper_fault {
            self.export_sheet();
            return;
        }
        if self.queue_pick.is_empty() {
            self.print_msg = Some((Level::Bad, "Выберите очередь печати".into()));
            return;
        }
        let lines = self.layout_lines(&self.job_text);
        let what = self
            .doc_file
            .clone()
            .unwrap_or_else(|| "страница".to_string());
        self.start_print(task::Request {
            what,
            queue: self.queue_pick.clone(),
            paper: self.paper,
            margin_mm: self.margin_mm,
            font_pt: 10.5,
            body: task::Body::Text(lines),
            job: None,
        });
    }

    // ---------- the capsule's own queue ----------

    /// Everything dropped into the window lands here, in order.
    fn add_files(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut added = 0usize;
        let mut last_word: Option<PathBuf> = None;
        for path in paths {
            if !path.is_file() {
                continue;
            }
            if self
                .jobs
                .iter()
                .any(|j| j.path == path && j.state == jobs::State::Waiting)
            {
                continue;
            }
            let job = jobs::Job::new(&path);
            if job.kind == jobs::Kind::Word {
                last_word = Some(path.clone());
            }
            self.jobs.push(job);
            added += 1;
        }
        if added == 0 {
            return;
        }
        // A dropped Word document is shown as its own page straight away: the
        // person sees the headings and the table before any paper moves.
        if let Some(path) = last_word {
            self.doc_file = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string());
            self.preview_docx = Some(path);
            self.page_index = 0;
            self.preview_dirty = true;
        }
        let text = format!(
            "{} {} добавлено в очередь капсулы",
            added,
            if added == 1 { "файл" } else { "файлов" }
        );
        self.job_msg = Some((Level::Ok, text.clone()));
        self.note(Level::Info, text);
    }

    fn add_files_dialog(&mut self) {
        let picked = sys::pick_files();
        self.add_files(picked);
    }

    fn print_job(&mut self, index: usize) {
        if index >= self.jobs.len() {
            return;
        }
        if self.jobs[index].state != jobs::State::Waiting {
            return;
        }
        if self.paper_fault {
            self.export_job(index);
            return;
        }
        if self.queue_pick.is_empty() {
            self.job_msg = Some((Level::Bad, "Сначала создайте очередь печати".into()));
            return;
        }
        // Take the file off the waiting list before its page starts, so a
        // second press cannot hand the same picture over twice.
        if self.batch_total == 0 {
            self.batch_total = 1;
            self.batch_done = 0;
        }
        self.jobs[index].state = jobs::State::Queued;
        self.jobs[index].note = "готовится".into();
        let job = self.jobs[index].clone();
        let body = match job.kind {
            jobs::Kind::Text => match print::read_text_file(&job.path) {
                Ok(text) => task::Body::Text(self.layout_lines(&text)),
                Err(e) => {
                    self.jobs[index].state = jobs::State::Failed;
                    self.jobs[index].note = e.clone();
                    self.job_msg = Some((Level::Bad, format!("«{}»: {e}", job.name)));
                    self.note(Level::Bad, format!("{}: {e}", job.name));
                    return;
                }
            },
            jobs::Kind::Word => {
                // Word lays the document out itself (hidden, read-only) and the
                // worker prints those finished pages; without Word the capsule
                // falls back to its own simple layout.
                task::Body::Word { path: job.path.clone() }
            }
            jobs::Kind::Image => task::Body::Image(job.path.clone()),
            jobs::Kind::Other => {
                // A PDF or a .doc belongs to another program. That program is
                // asked to print it to the receiver «Некромант»; the finished
                // page comes back through the receiving folder, so its own
                // formatting is kept.
                if self.inbox_ready() {
                    task::Body::ReceiverPrint(job.path.clone())
                } else {
                    let e = "Этот файл печатает его собственная программа, а приём заданий ещё \
                             не включён: страница уйдёт старому драйверу и не напечатается. \
                             Нажмите «Включить приём заданий». Документы Word (.docx) можно \
                             просто перетащить в окно и без этого.";
                    self.jobs[index].state = jobs::State::Failed;
                    self.jobs[index].note = e.to_string();
                    self.job_msg = Some((Level::Warn, e.to_string()));
                    self.note(Level::Warn, e);
                    return;
                }
            }
        };
        // A text file's page count comes from the same layout the printer gets.
        if let task::Body::Text(lines) = &body {
            if let Some(r) = &self.renderer {
                let px = 10.5 * print::PREVIEW_DPI as f32 / 72.0;
                let per = r.lines_per_page(self.paper, print::PREVIEW_DPI, px, self.margin_mm).max(1);
                let pages = (lines.len() + per - 1) / per;
                if pages > 1 {
                    self.jobs[index].note = format!("{pages} стр.");
                }
            }
        }
        if matches!(body, task::Body::Word { .. }) {
            self.jobs[index].note = "вёрстка документа".into();
        }
        self.start_print(task::Request {
            what: job.name.clone(),
            queue: self.queue_pick.clone(),
            paper: self.paper,
            margin_mm: self.margin_mm,
            font_pt: 10.5,
            body,
            job: Some(index),
        });
    }

    fn print_all(&mut self) {
        let waiting = jobs::batch_order(&self.jobs);
        if waiting.is_empty() {
            return;
        }
        if self.paper_fault {
            for i in waiting {
                self.export_job(i);
            }
            return;
        }
        // One job at a time: each waits for the previous page to finish.
        self.batch_total = waiting.len();
        self.batch_done = 0;
        for i in waiting {
            self.print_job(i);
        }
    }

    /// Lay the text out and write every page as a PNG. Nothing goes to a
    /// printer: this is what the capsule does while the machine cannot feed
    /// paper, and it is also a plain "save the sheet" for anyone else.
    fn export_text(&self, text: &str, stem: &str) -> Result<(usize, PathBuf), String> {
        let renderer = self
            .renderer
            .as_ref()
            .ok_or_else(|| "Не нашёлся системный шрифт для набора страницы".to_string())?;
        let dpi = print::PREVIEW_DPI;
        let px = 10.5 * dpi as f32 / 72.0;
        let (w_mm, _) = self.paper.mm();
        let usable = (w_mm - 2.0 * self.margin_mm) / 25.4 * dpi as f32;
        let lines = renderer.wrap(text, px, usable);
        let per_page = renderer
            .lines_per_page(self.paper, dpi, px, self.margin_mm)
            .max(1);
        let pages = ((lines.len() + per_page - 1) / per_page).max(1);
        let dir = export_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
        for i in 0..pages {
            let slice: Vec<String> = lines
                .iter()
                .skip(i * per_page)
                .take(per_page)
                .cloned()
                .collect();
            let page = renderer.render_page(&slice, dpi, self.paper, self.margin_mm, px, false);
            let name = if pages == 1 {
                format!("{stem}.png")
            } else {
                format!("{stem}-{:02}.png", i + 1)
            };
            print::save_png(&page, &dir.join(name))?;
        }
        Ok((pages, dir))
    }

    fn export_sheet(&mut self) {
        let stem = self
            .doc_file
            .as_deref()
            .map(file_stem)
            .unwrap_or_else(|| "лист".to_string());
        match self.export_text(&self.job_text, &stem) {
            Ok((pages, dir)) => {
                self.export_dir = Some(dir.clone());
                self.print_msg = Some((
                    Level::Ok,
                    format!("{pages} стр. сохранено в {}", dir.display()),
                ));
                self.note(
                    Level::Info,
                    format!("Сохранено без печати: {pages} стр. — {}", dir.display()),
                );
            }
            Err(e) => {
                self.print_msg = Some((Level::Bad, e.clone()));
                self.note(Level::Bad, e);
            }
        }
    }

    /// Every page of a Word document as a PNG, laid out exactly as it prints.
    fn export_docx(&self, path: &std::path::Path, stem: &str) -> Result<(usize, PathBuf), String> {
        let dir = export_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
        let mut saved = 0usize;
        let info = doc::layout_docx(path, 300, self.paper, self.margin_mm, &mut |page| {
            saved += 1;
            let name = format!("{stem}-{:02}.png", saved);
            print::save_png(page, &dir.join(name))
        })?;
        Ok((info.pages.max(saved), dir))
    }

    /// The same, but for one file from the capsule's queue.
    fn export_job(&mut self, index: usize) {
        if index >= self.jobs.len() {
            return;
        }
        let job = self.jobs[index].clone();
        let stem = file_stem(&job.name);
        let result: Result<(usize, PathBuf), String> = match job.kind {
            jobs::Kind::Text => {
                print::read_text_file(&job.path).and_then(|text| self.export_text(&text, &stem))
            }
            jobs::Kind::Word => self.export_docx(&job.path, &stem),
            jobs::Kind::Other => {
                let dir = export_dir();
                std::fs::create_dir_all(&dir)
                    .map_err(|e| format!("Не удалось создать папку: {e}"))
                    .and_then(|_| {
                        std::fs::copy(&job.path, dir.join(&job.name))
                            .map(|_| (1, dir.clone()))
                            .map_err(|e| format!("Не удалось скопировать файл: {e}"))
                    })
            }
            jobs::Kind::Image => {
                let dir = export_dir();
                std::fs::create_dir_all(&dir)
                    .map_err(|e| format!("Не удалось создать папку: {e}"))
                    .and_then(|_| {
                        std::fs::copy(&job.path, dir.join(&job.name))
                            .map(|_| (1, dir.clone()))
                            .map_err(|e| format!("Не удалось скопировать файл: {e}"))
                    })
            }
        };
        match result {
            Ok((pages, dir)) => {
                let what = match job.kind {
                    jobs::Kind::Text | jobs::Kind::Word => format!("{pages} стр."),
                    jobs::Kind::Image | jobs::Kind::Other => "файл".to_string(),
                };
                let note = format!("{what} сохранено без печати — {}", dir.display());
                self.jobs[index].state = jobs::State::Sent;
                self.jobs[index].note = note.clone();
                self.job_msg = Some((Level::Ok, format!("«{}»: {note}", job.name)));
                self.note(Level::Info, format!("{}: {note}", job.name));
                self.export_dir = Some(dir);
            }
            Err(e) => {
                self.jobs[index].state = jobs::State::Failed;
                self.jobs[index].note = e.clone();
                self.job_msg = Some((Level::Bad, format!("«{}»: {e}", job.name)));
                self.note(Level::Bad, format!("{}: {e}", job.name));
            }
        }
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) -> bool {
        if !self.tray_ready {
            self.job_msg = Some((
                Level::Warn,
                "Трей недоступен: программа останется на панели задач".into(),
            ));
            return false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        self.tray_hidden = true;
        self.note(Level::Info, "Свёрнуто в трей — значок у часов");
        true
    }

    /// What the person asked for in the tray menu. Showing the window is done
    /// by the tray thread itself; this keeps the app's own state in step.
    fn poll_tray(&mut self, ctx: &egui::Context) {
        match tray::take_action() {
            tray::SHOW => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.tray_hidden = false;
            }
            tray::PRINT => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.tray_hidden = false;
                self.add_files_dialog();
            }
            tray::QUIT => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }

    /// A quiet full-window hint while files are held over the window.
    fn drop_overlay(&self, ctx: &egui::Context) {
        let rect = ctx.screen_rect();
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("drop-overlay"),
        ));
        p.rect_filled(rect, Rounding::same(0.0), Color32::from_black_alpha(150));
        p.rect_stroke(
            rect.shrink(18.0),
            Rounding::same(14.0),
            Stroke::new(2.0_f32, GREEN),
        );
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Отпустите — файлы встанут в очередь",
            FontId::proportional(20.0),
            TEXT,
        );
    }

    fn load_text_file(&mut self, path: &std::path::Path) {
        match print::read_text_file(path) {
            Ok(text) => {
                let name = path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.job_text = text;
                self.text_is_sample = false;
                self.doc_file = Some(name.clone());
                self.preview_docx = None;
                self.preview_dirty = true;
                self.page_index = 0;
                self.page = Page::Settings;
                self.print_msg = Some((Level::Ok, format!("Открыт файл: {name}")));
                self.note(Level::Info, format!("Открыт текст для печати: {name}"));
            }
            Err(e) => {
                self.print_msg = Some((Level::Bad, e.clone()));
                self.note(Level::Bad, e);
            }
        }
    }

    fn rebuild_preview(&mut self, ctx: &egui::Context) {
        // A Word document is previewed as the page it will print: the same
        // layout code, at a lower resolution so the window stays quick.
        if let Some(path) = self.preview_docx.clone() {
            match doc::preview_docx(
                &path,
                doc::PREVIEW_DPI,
                self.paper,
                self.margin_mm,
                self.page_index,
            ) {
                Ok((pages, page)) => {
                    self.page_count = pages.max(1);
                    if self.page_index >= self.page_count {
                        self.page_index = self.page_count.saturating_sub(1);
                    }
                    let small = print::downscale(&page, 235, 325);
                    let mut pixels = Vec::with_capacity((small.width * small.height) as usize);
                    for v in &small.pixels {
                        pixels.push(Color32::from_rgb(*v, *v, *v));
                    }
                    let image = egui::ColorImage {
                        size: [small.width as usize, small.height as usize],
                        pixels,
                    };
                    self.preview =
                        Some(ctx.load_texture("page", image, egui::TextureOptions::LINEAR));
                    self.preview_page = page;
                    self.preview_dirty = false;
                    return;
                }
                Err(e) => {
                    self.print_msg = Some((Level::Bad, format!("Документ Word: {e}")));
                    self.note(Level::Bad, format!("Документ Word: {e}"));
                    self.preview_docx = None;
                }
            }
        }
        let Some(renderer) = &self.renderer else { return };
        let dpi = print::PREVIEW_DPI;
        let paper = self.paper;
        let (w_mm, _) = paper.mm();
        let px = 10.5 * dpi as f32 / 72.0;
        let usable = (w_mm - 2.0 * self.margin_mm) / 25.4 * dpi as f32;
        let lines = renderer.wrap(&self.job_text, px, usable);
        let per_page = renderer.lines_per_page(paper, dpi, px, self.margin_mm);
        self.page_count = ((lines.len() + per_page - 1) / per_page).max(1);
        if self.page_index >= self.page_count {
            self.page_index = self.page_count - 1;
        }
        let start = self.page_index * per_page;
        let slice: Vec<String> = lines.iter().skip(start).take(per_page).cloned().collect();
        let page = renderer.render_page(&slice, dpi, paper, self.margin_mm, px, false);
        let small = print::downscale(&page, 235, 325);
        let mut pixels = Vec::with_capacity((small.width * small.height) as usize);
        for v in &small.pixels {
            pixels.push(Color32::from_rgb(*v, *v, *v));
        }
        let image = egui::ColorImage {
            size: [small.width as usize, small.height as usize],
            pixels,
        };
        self.preview = Some(ctx.load_texture("page", image, egui::TextureOptions::LINEAR));
        self.preview_page = page;
        self.preview_dirty = false;
    }

    // ---------- checks ----------

    fn os_label(&self) -> String {
        let p = &self.snap.product;
        let name = if self.snap.build >= 22000 {
            // Since Windows 11 the registry still says "Windows 10".
            let edition = p.split_whitespace().skip(2).collect::<Vec<_>>().join(" ");
            if edition.is_empty() {
                "Windows 11".to_string()
            } else {
                format!("Windows 11 {edition}")
            }
        } else if p.is_empty() {
            "Windows".to_string()
        } else {
            p.clone()
        };
        format!(
            "{} {}{} · {} бит",
            name,
            self.snap.display_version,
            if self.snap.build > 0 {
                format!(", сборка {}", self.snap.build)
            } else {
                String::new()
            },
            self.snap.bits
        )
    }

    fn checks(&self) -> Vec<(String, String, Level, String)> {
        let mut out = Vec::new();
        let os = self.os_label();
        let os_ok = self.snap.build >= 10240 || self.snap.build == 0;
        out.push((
            "Система".into(),
            os,
            if os_ok { Level::Ok } else { Level::Warn },
            String::new(),
        ));
        out.push((
            "Служба печати".into(),
            if self.spooler_ok() { "работает".into() } else { "остановлена".into() },
            if self.spooler_ok() { Level::Ok } else { Level::Bad },
            "Без неё очередь не принимает страницы.".into(),
        ));
        let drv = self.driver_ready();
        out.push((
            "Драйвер CAPT 64 бит".into(),
            if drv { "зарегистрирован".into() } else { "не зарегистрирован".into() },
            if drv { Level::Ok } else { Level::Warn },
            format!("Модель: {}", bundle::CAPT_MODEL),
        ));
        let q = self.our_queue();
        out.push((
            "Очередь".into(),
            match q {
                Some(q) => format!("«{}» на порту {}", q.name, if q.port.is_empty() { "—" } else { &q.port }),
                None => "нет".into(),
            },
            if q.is_some() { Level::Ok } else { Level::Warn },
            String::new(),
        ));
        out.push((
            "Приём заданий".into(),
            match (&self.inbox_state, self.inbox_ready()) {
                (Some(state), _) => {
                    format!("«{}» — {} на {}", state.name, state.driver, state.port)
                }
                (None, true) => "папка приёма есть, принтер «Некромант» не найден".into(),
                (None, false) => "не настроен".into(),
            },
            if self.inbox_ready() { Level::Ok } else { Level::Warn },
            "Принтер, на который печатают Word и другие программы. Он кладёт готовую \
             страницу в папку приёма, а капсула печатает её на LBP-810."
                .into(),
        ));
        let port = self.port.as_ref().map(|p| {
            let seen = self.printer_seen();
            match (p.port.is_empty(), seen) {
                (false, Some(true)) => format!("{} — подключён", p.port),
                (false, Some(false)) => format!("{} — Windows помнит, кабель не виден", p.port),
                (false, None) => p.port.clone(),
                (true, _) => "порт ещё не выдан Windows".into(),
            }
        });
        out.push((
            "Принтер по USB".into(),
            port.unwrap_or_else(|| "не найден".into()),
            if self.printer_seen() == Some(true) {
                Level::Ok
            } else {
                Level::Warn
            },
            "Имя вроде USB001 — просто номер гнезда, который выдаёт Windows. Подойдёт любой USB-порт.".into(),
        ));
        if let Some((old, new)) = self.port_moved() {
            out.push((
                "Порт очереди".into(),
                format!("{old} — {new}"),
                Level::Warn,
                "Принтер переставлен в другое гнездо. Кнопка на главной перевяжет очередь, кабель трогать не нужно."
                    .into(),
            ));
        }
        let files = install::capt_file_count();
        out.push((
            "Встроенный драйвер".into(),
            format!(
                "{} из {} файлов · {}",
                files,
                bundle::CAPT_FILES,
                install::capt_path_string()
            ),
            if files >= bundle::CAPT_FILES { Level::Ok } else { Level::Bad },
            "Лежит внутри программы, скачивать ничего не нужно.".into(),
        ));
        let pkg = self
            .package
            .as_ref()
            .map(|p| format!("{} файлов · сверка {}", p.file_count(), if p.sfx.as_ref().map(|s| s.crc_ok()).unwrap_or(false) { "сошлась" } else { "не сошлась" }))
            .unwrap_or_else(|| "не прочитан".into());
        out.push((
            "Оригинальный архив 2007".into(),
            pkg,
            if self.package.is_some() { Level::Ok } else { Level::Warn },
            "Оригинальные 32-битные модули: только для 32-битной Windows.".into(),
        ));
        out
    }

    // ---------- drawing ----------

    /// The card behind «by ermiyaev»: who made the program and how to write.
    fn author_window(&mut self, ctx: &egui::Context) {
        if !self.show_author {
            return;
        }
        let mut open = true;
        egui::Window::new("Некромант")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                Frame::none()
                    .fill(CARD2)
                    .stroke(Stroke::new(1.0, BORDER))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::same(18.0)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(340.0);
                ui.label(
                    RichText::new("Евгений Ермияев (ermiyaev)")
                        .size(14.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Программа бесплатная, без рекламы и сбора данных.")
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add_space(10.0);
                if ui
                    .link(RichText::new("Telegram: @stmatrixx").size(12.5).color(GREEN))
                    .clicked()
                {
                    sys::open_url("https://t.me/stmatrixx");
                }
                if ui
                    .link(
                        RichText::new("GitHub: github.com/ermiyaev/necromant")
                            .size(12.5)
                            .color(GREEN),
                    )
                    .clicked()
                {
                    sys::open_url("https://github.com/ermiyaev/necromant");
                }
                if ui
                    .link(
                        RichText::new("Почта: eugene.ermiyaev@gmail.com")
                            .size(12.5)
                            .color(GREEN),
                    )
                    .clicked()
                {
                    sys::open_url("mailto:eugene.ermiyaev@gmail.com");
                }
            });
        self.show_author = open;
    }

    fn top_bar(&mut self, ctx: &egui::Context) {        egui::TopBottomPanel::top("bar")
            .exact_height(70.0)
            .frame(
                Frame::none()
                    .fill(BAR)
                    .inner_margin(Margin::symmetric(26.0, 0.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some(tex) = &self.photo {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(36.0, 38.0), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(rect, Rounding::same(9.0), CARD2);
                        p.rect_stroke(rect, Rounding::same(9.0), Stroke::new(1.0_f32, BORDER));
                        let s = tex.size_vec2();
                        let ih = 26.0_f32;
                        let iw = ih * s.x / s.y.max(1.0);
                        p.image(
                            tex.id(),
                            egui::Rect::from_center_size(rect.center(), Vec2::new(iw, ih)),
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        ui.add_space(8.0);
                    }
                    // Two lines on the left: the name, and under it the version
                    // with the author link, so the chips keep their room.
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(lang::tr("НЕКРОМАНТ"))
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT),
                            );
                            ui.add_space(6.0);
                            ui.label(RichText::new("LBP810").size(13.0).color(GREEN));
                        });
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("v{} · ", env!("CARGO_PKG_VERSION")))
                                    .size(10.0)
                                    .color(DIM),
                            );
                            let author = ui.add(
                                egui::Label::new(
                                    RichText::new("by ermiyaev")
                                        .size(10.0)
                                        .color(GREEN)
                                        .underline(),
                                )
                                .sense(Sense::click()),
                            );
                            if author.clicked() {
                                self.show_author = true;
                            }
                            author.on_hover_cursor(egui::CursorIcon::PointingHand);
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // A real button: dark green, so it cannot be mistaken for
                        // the status lamp next to it.
                        let button_fill = Color32::from_rgb(0x11, 0x2B, 0x1D);
                        let settings = if self.page == Page::Settings { "На главную" } else { "Настройки" };
                        if bar_chip(
                            ui,
                            &lang::tr(settings),
                            None,
                            None,
                            self.gear.as_ref(),
                            button_fill,
                            Sense::click(),
                        )
                        .main
                        .clicked()
                        {
                            self.page = if self.page == Page::Settings {
                                Page::Home
                            } else {
                                Page::Settings
                            };
                        }
                        ui.add_space(10.0);
                        let net_on = self.net_on;
                        if bar_chip(
                            ui,
                            &lang::tr("Сеть"),
                            None,
                            self.wifi
                                .as_ref()
                                .map(|t| (t, if net_on { GREEN } else { DIM })),
                            None,
                            button_fill,
                            Sense::click(),
                        )
                        .main
                        .on_hover_text(lang::tr(
                            "Печать по сети: нажмите, чтобы включить или выключить",
                        ))
                        .clicked()
                        {
                            let want = !net_on;
                            self.toggle_net(want);
                        }
                        ui.add_space(10.0);
                        if bar_chip(
                            ui,
                            &lang::tr(if self.page == Page::Journal { "На главную" } else { "Журнал" }),
                            None,
                            None,
                            None,
                            button_fill,
                            Sense::click(),
                        )
                        .main
                        .clicked()
                        {
                            self.page = if self.page == Page::Journal {
                                Page::Home
                            } else {
                                Page::Journal
                            };
                            self.journal_sel = None;
                            self.journal_image = None;
                            self.journal_files.clear();
                        }
                        ui.add_space(10.0);
                        let phase = self.phase();
                        let unseen = self.printer_seen() == Some(false);
                        let (label, color) = if self.port_moved().is_some() {
                            ("Порт сменился", AMBER)
                        } else if self.paper_fault && phase == Phase::Ready {
                            ("Без бумаги", AMBER)
                        } else if phase == Phase::Ready && unseen {
                            ("Принтер не виден", AMBER)
                        } else {
                            match phase {
                                Phase::Ready => ("Всё готово", GREEN),
                                Phase::NeedsSetup => ("Не настроено", AMBER),
                                Phase::Attention => ("Нужен принтер", AMBER),
                                Phase::Working => ("Идёт настройка", GREEN),
                            }
                        };
                        bar_chip(ui, &lang::tr(label), Some(color), None, None, CARD2, Sense::hover());
                    });
                });
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.max_rect().bottom() - 0.5,
                    Stroke::new(1.0_f32, BORDER),
                );
            });
    }

    fn footer(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("foot")
            .exact_height(34.0)
            .frame(Frame::none().fill(BAR).inner_margin(Margin::symmetric(26.0, 0.0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(lang::tr("Драйверы уже внутри программы · Canon LBP-810"))
                            .size(11.0)
                            .color(DIM),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).size(11.0).color(DIM));
                    });
                });
            });
    }

    /// A window remembered from an earlier session can be taller than the
    /// screen, and then the bottom of the main page hides under the taskbar.
    /// The first frame trims the window to the work area; the person can still
    /// drag it bigger if they want.
    fn fit_to_screen(&mut self, ctx: &egui::Context) {
        let Some(screen) = ctx.input(|i| i.viewport().monitor_size) else {
            return;
        };
        let cur = ctx.screen_rect().size();
        let want = Vec2::new(
            cur.x.min(screen.x - 40.0),
            cur.y.min(screen.y - 90.0),
        );
        if want.x < cur.x - 1.0 || want.y < cur.y - 1.0 {
            let want = want.max(Vec2::new(760.0, 560.0));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
        }
    }

    /// The first-run introduction: three short scenes over a dim screen, with a
    /// way out. Shown once, then kept off; the settings page can bring it back.
    fn intro(&mut self, ctx: &egui::Context) {
        let Some(start) = self.intro_start else { return };
        let t = self
            .intro_at
            .unwrap_or_else(|| start.elapsed().as_secs_f32());
        let mut close = t > 9.2;

        let screen = ctx.screen_rect();
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("intro"));
        let p = ctx.layer_painter(layer);
        // Fully opaque: the window behind must not show through, or the first
        // run looks like a broken overlay instead of a short film.
        p.rect_filled(screen, Rounding::ZERO, BG);

        let cx = screen.center().x;
        let fade_in = |t: f32, a: f32| ((t - a) / 0.4).clamp(0.0, 1.0);
        let fade_out = |t: f32, b: f32| 1.0 - ((t - (b - 0.35)) / 0.35).clamp(0.0, 1.0);
        let stage = |t: f32, a: f32, b: f32| fade_in(t, a) * fade_out(t, b);

        if let Some(tex) = &self.photo {
            let h = 200.0_f32;
            let s = tex.size_vec2();
            let w = h * s.x / s.y.max(1.0);
            let rect = egui::Rect::from_center_size(
                egui::pos2(cx, screen.top() + 230.0),
                Vec2::new(w, h),
            );
            let a = stage(t, 0.1, 9.2) * 0.95;
            p.image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::from_white_alpha((a * 255.0) as u8),
            );
        }

        let caption = |text: &str, y: f32, size: f32, color: Color32, a: f32| {
            if a <= 0.01 {
                return;
            }
            let font = egui::FontId::proportional(size);
            let g = ctx.fonts(|f| f.layout_no_wrap(text.to_string(), font, color));
            let pos = egui::pos2(cx - g.size().x / 2.0, y);
            p.galley(pos, g, color.gamma_multiply(a));
        };

        // 1. Connect the printer.
        let a = stage(t, 0.5, 3.5);
        caption(
            &lang::tr("Подключите принтер"),
            screen.top() + 430.0,
            34.0,
            Color32::from_rgb(0xe8, 0xf5, 0xee),
            a,
        );

        // 2. One button does the setup.
        let a = stage(t, 3.7, 6.7);
        if a > 0.01 {
            let btn = egui::Rect::from_center_size(
                egui::pos2(cx, screen.top() + 500.0),
                Vec2::new(380.0, 62.0),
            );
            p.rect_filled(btn, Rounding::same(14.0), GREEN.gamma_multiply(a));
            let font = egui::FontId::proportional(20.0);
            let g = ctx.fonts(|f| f.layout_no_wrap(lang::tr("Автоматическая настройка"), font, Color32::from_rgb(0x04, 0x14, 0x0b)));
            p.galley(
                egui::pos2(btn.center().x - g.size().x / 2.0, btn.center().y - g.size().y / 2.0 + 8.0),
                g,
                Color32::from_rgb(0x04, 0x14, 0x0b).gamma_multiply(a),
            );
        }

        // 3. Ready to print.
        let a = stage(t, 6.9, 9.2);
        for (i, x) in [cx - 60.0, cx - 20.0, cx + 20.0, cx + 60.0].iter().enumerate() {
            let on = fade_in(t, 6.9 + i as f32 * 0.18);
            p.circle_filled(egui::pos2(*x, screen.top() + 452.0), 5.0, GREEN.gamma_multiply(on));
        }
        caption(
            &lang::tr("Готово к печати"),
            screen.top() + 480.0,
            32.0,
            Color32::from_rgb(0x7b, 0xe3, 0xa8),
            a,
        );

        egui::Area::new(egui::Id::new("intro-skip"))
            .order(egui::Order::Tooltip)
            .fixed_pos(egui::pos2(screen.right() - 150.0, screen.bottom() - 64.0))
            .show(ctx, |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lang::tr("Пропустить")).size(12.5).color(MUTED),
                        )
                        .fill(CARD2)
                        .rounding(Rounding::same(9.0))
                        .min_size(Vec2::new(110.0, 32.0)),
                    )
                    .clicked()
                {
                    close = true;
                }
            });
        ctx.request_repaint_after(Duration::from_millis(16));

        if close {
            sys::write_setting("intro_seen", "1");
            self.intro_start = None;
            self.intro_at = None;
        }
    }

    /// The journal: printed jobs on the left, the chosen page on the right, with
    /// a way to print the same document again.
    fn journal_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut repeat: Option<journal::Entry> = None;
        let mut clear = false;
        let mut goto: Option<usize> = None;
        {
            {
                let entries = journal::all();
                if self.journal_sel.is_none() && !entries.is_empty() {
                    self.journal_sel = Some(0);
                    let first = entries[0].clone();
                    self.preview_journal(ctx, &first);
                }
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(300.0, 500.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                        ui.set_max_width(300.0);
                        egui::ScrollArea::vertical()
                            .max_width(300.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if entries.is_empty() {
                                    ui.label(
                                        RichText::new(lang::tr("пока пусто")).size(11.5).color(DIM),
                                    );
                                }
                                for (i, e) in entries.iter().enumerate() {
                                    let mark = if e.ok { "" } else { "! " };
                                    // A file name can be a whole sentence; the list is
                                    // one fixed column, so it is shortened and the full
                                    // name stays in the tooltip.
                                    let name: String = if e.name.chars().count() > 40 {
                                        format!(
                                            "{}…",
                                            e.name.chars().take(40).collect::<String>()
                                        )
                                    } else {
                                        e.name.clone()
                                    };
                                    let text = format!(
                                        "{}{}\n{} · {} {}",
                                        mark,
                                        name,
                                        age_text(e.at),
                                        e.pages,
                                        lang::tr("стр.")
                                    );
                                    if ui
                                        .selectable_label(self.journal_sel == Some(i), text)
                                        .on_hover_text(&e.name)
                                        .clicked()
                                    {
                                        self.journal_sel = Some(i);
                                        self.preview_journal(ctx, e);
                                    }
                                }
                            });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        if let Some(e) = self.journal_sel.and_then(|i| entries.get(i)) {
                            ui.horizontal(|ui| {
                                if ui.button(lang::tr("Повторить")).clicked() {
                                    repeat = Some(e.clone());
                                }
                                if ui.button(lang::tr("Папка журнала")).clicked() {
                                    crate::sys::open_folder(&journal::dir());
                                }
                            });
                            ui.add_space(4.0);
                            if let Some(tex) = &self.journal_image {
                                let s = tex.size_vec2();
                                let avail = ui.available_size();
                                let k = (avail.x / s.x)
                                    .min((avail.y - 40.0) / s.y)
                                    .clamp(0.1, 1.0);
                                ui.image((tex.id(), s * k));
                            }
                            if self.journal_pages > 1 {
                                ui.horizontal(|ui| {
                                    if ui.button(lang::tr("Назад")).clicked()
                                        && self.journal_page > 0
                                    {
                                        goto = Some(self.journal_page - 1);
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{} / {}",
                                            self.journal_page + 1,
                                            self.journal_pages
                                        ))
                                        .size(11.0)
                                        .color(MUTED),
                                    );
                                    if ui.button(lang::tr("Вперёд")).clicked()
                                        && self.journal_page + 1 < self.journal_pages
                                    {
                                        goto = Some(self.journal_page + 1);
                                    }
                                });
                            }
                        } else {
                            ui.label(
                                RichText::new(lang::tr("Выберите задание слева")).size(12.0).color(DIM),
                            );
                        }
                        ui.add_space(6.0);
                        if ui.button(lang::tr("Очистить журнал")).clicked() {
                            clear = true;
                        }
                    });
                });
            }
        }
        if let Some(page) = goto {
            self.journal_page = page;
            if let Some(path) = self.journal_files.get(page) {
                let path = path.clone();
                self.journal_image = load_image_file(ctx, &path);
            }
        }
        if clear {
            journal::clear();
            self.journal_sel = None;
            self.journal_image = None;
            self.journal_files.clear();
        }
        if let Some(e) = repeat {
            self.repeat_journal(&e);
        }
    }

    fn preview_journal(&mut self, ctx: &egui::Context, entry: &journal::Entry) {
        self.journal_image = None;
        self.journal_pages = 0;
        self.journal_page = 0;
        self.journal_files.clear();
        self.journal_for = entry.pdf.clone();
        let src = journal::file_of(entry);
        let dir = crate::capture::work_dir(&format!("journal-{}", entry.at));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(pages) = crate::pdf::render(&src, &dir, 110) {
            self.journal_files = pages.iter().map(|p| p.path.clone()).collect();
            self.journal_pages = self.journal_files.len();
            if let Some(first) = self.journal_files.first() {
                let first = first.clone();
                self.journal_image = load_image_file(ctx, &first);
            }
        }
    }

    fn repeat_journal(&mut self, entry: &journal::Entry) {
        let path = journal::file_of(entry);
        self.start_print(task::Request {
            what: entry.name.clone(),
            queue: self.queue_pick.clone(),
            paper: self.paper,
            margin_mm: self.margin_mm,
            font_pt: 10.5,
            body: task::Body::Arrival {
                path,
                name: entry.name.clone(),
            },
            job: None,
        });
    }

    /// Ten pokes at the printer inside a second and a half light the skull;
    /// a slower series is just a person looking at the picture.
    fn poke_printer(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if now - self.skull_tap_at > 0.65 {
            self.skull_taps = 0;
        }
        self.skull_tap_at = now;
        self.skull_taps += 1;
        if self.skull_taps >= 10 && self.skull.is_none() {
            self.skull_taps = 0;
            self.skull = Skull::new(ctx);
        }
    }

    fn home(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let phase = self.phase();
        let t = if self.screenshot.is_some() { 0.6 } else { self.pulse };
        if self.skull.is_some() {
            let now = ctx.input(|i| i.time);
            if let Some(skull) = self.skull.as_mut() {
                skull.advance(now);
            }
            // The animation owns the clock while it burns.
            ctx.request_repaint_after(std::time::Duration::from_millis(20));
        }
        let width = ui.available_width().min(640.0);
        // The picture takes whatever height is left over: bigger in a tall
        // window, smaller when the queue or a notice needs the room. That is
        // what keeps the main screen free of a scrollbar.
        let mut reserve = 0.0;
        if !self.jobs.is_empty() {
            reserve += 170.0;
            // The progress strip sits between the headline and the queue, and
            // a long batch must still leave the buttons above the footer.
            if self.printing() {
                reserve += 96.0;
            }
        }
        if !self.inbox.is_empty() {
            reserve += 200.0;
        }
        if self.auto_msg.is_some() {
            reserve += 54.0;
        }
        if self.paper_fault {
            reserve += 46.0;
        }
        let hero_h = ((ui.available_height() - reserve) * 0.30).clamp(84.0, 148.0);
        let hero_h = if self.inbox.is_empty() { hero_h } else { hero_h.min(104.0) };
        // A short window in the middle of a batch needs the room for the
        // progress and the list more than for the picture: the person is
        // watching sheets, not the printer portrait.
        let short = ui.available_height() < 560.0;
        let hide_hero = short && self.printing();
        ui.with_layout(Layout::top_down(Align::Center), |ui| {
            ui.add_space(2.0);
            ui.set_max_width(width);
            if !hide_hero {
                let skull = self.skull.as_ref().map(|s| s.texture.clone());
                let hero = printer_hero(
                    ui,
                    self.photo.as_ref(),
                    self.glow.as_ref(),
                    skull.as_ref(),
                    phase,
                    t,
                    hero_h,
                );
                if hero.clicked() {
                    self.poke_printer(ctx);
                }
                ui.add_space(2.0);
            }
            let (head, sub) = self.headline();
            ui.label(RichText::new(lang::tr(&head)).size(22.0).strong().color(TEXT));
            ui.add_space(1.0);
            ui.set_max_width(520.0);
            ui.label(RichText::new(lang::tr(&sub)).size(12.0).color(MUTED));
            if self.paper_fault {
                ui.add_space(5.0);
                notice(
                    ui,
                    Level::Warn,
                    "Принтер не берёт бумагу: мотор отрабатывает, а лист остаётся в лотке. Пока листы сохраняются в файл.",
                );
            }
            ui.add_space(8.0);

            if phase == Phase::Working {
                self.steps_view(ui);
                ui.add_space(2.0);
                if ui
                    .add(
                        egui::Button::new(RichText::new("Подробный отчёт").size(11.5).color(MUTED))
                            .frame(false),
                    )
                    .clicked()
                {
                    self.page = Page::Settings;
                    self.show_install = true;
                    self.show_log = true;
                }
            } else {
                let label: String = match phase {
                    Phase::Ready if self.paper_fault => "Сохранить лист в файл".into(),
                    Phase::Ready if self.printing() => "Идёт печать…".into(),
                    Phase::Ready if !self.inbox.is_empty() && self.inbox_ready() => {
                        "Напечатать задание".into()
                    }
                    Phase::Ready if !self.inbox.is_empty() => "Включить приём заданий".into(),
                    Phase::Ready if self.printer_seen() == Some(false) => "Проверить подключение".into(),
                    Phase::Ready => "Пробная страница".into(),
                    Phase::NeedsSetup => "Настроить".into(),
                    Phase::Attention => match self.port_moved() {
                        Some((_, new)) => format!("Перевязать на {new}"),
                        None => "Повторить настройку".into(),
                    },
                    Phase::Working => "Идёт настройка…".into(),
                };
                let resp = ui.add_enabled(
                    !self.printing(),
                    egui::Button::new(RichText::new(lang::tr(&label)).size(14.5).color(Color32::from_rgb(0x04, 0x14, 0x0b)))
                        .fill(GREEN)
                        .rounding(Rounding::same(12.0))
                        .min_size(Vec2::new(240.0, 40.0)),
                );
                if resp.clicked() {
                    match phase {
                        Phase::Ready if self.paper_fault => self.export_sheet(),
                        Phase::Ready if self.printer_seen() == Some(false) => {
                            if let capt::Transport::Net(_, _) = capt::transport() {
                                let ok = capt::Printer::present();
                                self.net_seen.store(ok, Ordering::Relaxed);
                                self.note(
                                    if ok { Level::Info } else { Level::Warn },
                                    lang::tr(if ok {
                                        "Принтер отвечает"
                                    } else {
                                        "Принтер не отвечает"
                                    }),
                                );
                            }
                            self.refresh();
                            self.start_monitor();
                            self.note(Level::Info, "Проверка подключения принтера");
                        }
                        Phase::Ready if !self.inbox.is_empty() && self.inbox_ready() => {
                            if let Some(arrival) = self.inbox.first().cloned() {
                                self.start_arrival(arrival);
                            }
                        }
                        Phase::Ready if !self.inbox.is_empty() => self.start_setup(),
                        Phase::Ready => self.test_page(),
                        _ => self.start_setup(),
                    }
                }
                ui.add_space(4.0);
                let mut again = false;
                if self.inbox.is_empty() && !self.printing() {
                    ui.vertical_centered(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(lang::tr("Проверить снова")).size(11.5).color(MUTED),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            again = true;
                        }
                    });
                }
                if again {
                    self.refresh();
                    self.start_monitor();
                    self.note(Level::Info, "Проверка по кнопке");
                }
                ui.add_space(6.0);
                if !self.printing() || !short {
                    self.chips(ui);
                    ui.add_space(6.0);
                    // Quality belongs here: it is the one thing a person changes
                    // right before the next sheet, not a general setting.
                    let spacing = ui.spacing().item_spacing.x;
                    let row_width = 3.0 * 128.0 + 2.0 * spacing;
                    let pad = ((ui.available_width() - row_width) / 2.0).max(0.0);
                    ui.horizontal(|ui| {
                        ui.add_space(pad);
                        for (mode, title, gain) in [
                            (capt::Quality::Draft, "Экономно", "меньше тонера"),
                            (capt::Quality::Text, "Обычное", "резкий текст"),
                            (capt::Quality::Photo, "Высокое", "мягкие фото"),
                        ] {
                            let selected = capt::quality() == mode;
                            let mut text = egui::text::LayoutJob::default();
                            text.append(
                                &lang::tr(title),
                                0.0,
                                egui::TextFormat {
                                    font_id: egui::FontId::new(
                                        11.5,
                                        egui::FontFamily::Name("bold".into()),
                                    ),
                                    color: if selected { GREEN } else { TEXT },
                                    ..Default::default()
                                },
                            );
                            text.append("\n", 0.0, egui::TextFormat::default());
                            text.append(
                                &lang::tr(gain),
                                0.0,
                                egui::TextFormat {
                                    font_id: egui::FontId::new(9.5, egui::FontFamily::Proportional),
                                    color: MUTED,
                                    ..Default::default()
                                },
                            );
                            let resp = ui.add(
                                egui::Button::new(text)
                                    .fill(CARD2)
                                    .rounding(Rounding::same(10.0))
                                    .stroke(if selected {
                                        Stroke::new(1.5_f32, GREEN)
                                    } else {
                                        Stroke::new(1.0_f32, BORDER)
                                    })
                                    .min_size(Vec2::new(128.0, 46.0)),
                            );
                            if resp.clicked() && !selected {
                                capt::set_quality(mode);
                                self.note(Level::Info, lang::tr("Режим качества изменён"));
                            }
                        }
                    });
                    if self.inbox.is_empty() {
                        if let Some(line) = self.port_line() {
                            ui.add_space(4.0);
                            ui.set_max_width(520.0);
                            ui.label(
                                RichText::new(line)
                                    .size(11.0)
                                    .color(if self.port_moved().is_some() { AMBER } else { DIM }),
                            );
                        }
                    }
                    // The printer's own complaint, always visible: a jam that
                    // only shows up as an error after a wasted sheet is useless.
                    if let Some(fault) = &self.printer_fault {
                        ui.add_space(6.0);
                        ui.set_max_width(560.0);
                        notice(ui, Level::Bad, &format!("Принтер: {fault}."));
                    }
                }
            }

            if let Some(msg) = &self.auto_msg {
                ui.add_space(8.0);
                ui.set_max_width(560.0);
                notice(ui, msg.0, &msg.1);
            }
            if let Some(msg) = &self.print_msg {
                ui.add_space(6.0);
                ui.set_max_width(560.0);
                notice(ui, msg.0, &msg.1);
            }
            if self.printing() {
                ui.add_space(6.0);
                self.print_progress_ui(ui);
            }
            ui.add_space(8.0);
            if self.inbox.is_empty() {
                self.queue_card(ui);
            } else {
                self.inbox_card(ui);
            }
            ui.add_space(8.0);
            self.jobs_card(ui);
            ui.add_space(6.0);
        });
        let _ = ctx;
    }

    fn chips(&self, ui: &mut egui::Ui) {
        let demo_ready = self.demo == Demo::Ready || self.demo == Demo::Files;
        let drv = self.driver_ready() || demo_ready;
        let q = self.our_queue();
        let has_q = q.is_some() || demo_ready || self.inbox_ready();
        let port = match self.printer_seen() {
            Some(seen) => seen || demo_ready,
            None => {
                self.port.is_some()
                    || q.map(|q| !q.port.is_empty()).unwrap_or(false)
                    || demo_ready
            }
        };
        let intake = self.inbox_ready() || demo_ready;
        ui.horizontal(|ui| {
            let text_width = 4.0 * 86.0;
            ui.add_space(((ui.available_width() - text_width) / 2.0).max(0.0));
            chip(ui, &lang::tr("Драйвер"), if drv { Level::Ok } else { Level::Warn });
            chip(ui, &lang::tr("Очередь"), if has_q { Level::Ok } else { Level::Warn });
            chip(ui, &lang::tr("Принтер"), if port { Level::Ok } else { Level::Warn });
            chip(ui, &lang::tr("Приём"), if intake { Level::Ok } else { Level::Warn });
        });
    }

    /// The six setup steps as a compact two-column card: three short rows
    /// instead of a tall list, so the process window fits without scrolling.
    fn steps_view(&self, ui: &mut egui::Ui) {
        Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(14.0))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(Margin::symmetric(14.0, 9.0))
            .show(ui, |ui| {
                ui.set_width(470.0);
                let col = (ui.available_width() - 14.0) / 2.0;
                let rows: Vec<&[Step]> = self.auto_steps.chunks(2).collect();
                for (r, pair) in rows.iter().enumerate() {
                    if r > 0 {
                        ui.add_space(3.0);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (c, step) in pair.iter().enumerate() {
                            if c > 0 {
                                ui.add_space(14.0);
                            }
                            let (color, mark) = match step.state.as_str() {
                                "ok" => (GREEN, "✓"),
                                "fail" => (RED, "!"),
                                "skip" => (DIM, "–"),
                                "run" => (BLUE, "•"),
                                _ => (DIM, "·"),
                            };
                            let inner = ui.allocate_ui_with_layout(
                                Vec2::new(col, 18.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    if step.state.is_empty() || step.state == "run" {
                                        ui.add(egui::Spinner::new().size(11.0).color(color));
                                    } else {
                                        ui.label(
                                            RichText::new(mark).size(11.0).color(color).strong(),
                                        );
                                    }
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(shorten(step.label, 22))
                                            .size(12.0)
                                            .color(if step.state.is_empty() { MUTED } else { TEXT }),
                                    );
                                },
                            );
                            // The reason Windows gave stays one hover away; the
                            // full text is in the report.
                            if !step.text.is_empty()
                                && (step.state == "fail" || step.state == "skip")
                            {
                                inner.response.on_hover_text(&step.text);
                            }
                        }
                    });
                }
            });
    }

    fn queue_card(&self, ui: &mut egui::Ui) {
        let Some(q) = self.mon.queue.as_ref() else { return };
        if self.mon.jobs.is_empty() && q.jobs == 0 {
            return;
        }
        ui.set_max_width(560.0);
        Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(14.0))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(Margin::symmetric(16.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    dot(ui, GREEN, 3.5);
                    ui.label(RichText::new("Очередь печати").size(12.0).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{} заданий", q.jobs))
                                .size(11.5)
                                .color(DIM),
                        );
                    });
                });
                for job in self.mon.jobs.iter().take(3) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&job.name).size(12.5).color(TEXT));
                    ui.add_space(3.0);
                    let frac = job.progress();
                    bar(ui, frac);
                    ui.label(
                        RichText::new(format!("{} · {}%", job.status, (frac * 100.0).round() as i32))
                            .size(11.0)
                            .color(DIM),
                    );
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Страницу из другой программы приносит приём «Некромант»: она приходит \
                         уже свёрстанной, и капсула только печатает её.",
                    )
                    .size(10.5)
                    .color(DIM),
                );
            });
    }

    /// Files waiting for the printer: dropped into the window or picked with
    /// the button. This is the capsule's own queue, in front of Windows'.
    fn jobs_card(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(560.0);
        let waiting = self.jobs.iter().filter(|j| j.state.pending()).count();
        let to_send = jobs::batch_order(&self.jobs).len();
        let sheets: u32 = self
            .jobs
            .iter()
            .filter(|j| j.state.pending())
            .map(|j| j.sheets)
            .sum();
        // "3 файла · 3 листа" only when every waiting file is a picture and
        // its sheet count is known; a Word document's pages are counted while
        // it is laid out, so promising a number here would be a guess.
        let sheets_known = self
            .jobs
            .iter()
            .filter(|j| j.state.pending())
            .all(|j| j.sheets > 0);
        let mut print_now: Option<usize> = None;
        let mut export_now: Option<usize> = None;
        let mut remove: Option<usize> = None;
        let mut pick = false;
        let mut print_all = false;
        let mut clear = false;
        Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(16.0))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    dot(ui, if waiting > 0 { AMBER } else { GREEN }, 3.5);
                    ui.label(RichText::new(lang::tr("Очередь капсулы")).size(12.0).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let right = if waiting > 0 {
                            if self.paper_fault {
                                format!("ждут: {waiting}")
                            } else if self.printing() {
                                format!("печатается · ещё {}", waiting.saturating_sub(1))
                            } else if sheets > 0 && sheets_known {
                                format!("{waiting} · {sheets} {}", if sheets == 1 { "лист" } else { "листов" })
                            } else {
                                format!("ждут печати: {waiting}")
                            }
                        } else if self.jobs.is_empty() {
                            lang::tr("пусто")
                        } else if self.paper_fault {
                            "сохранено в файл".to_string()
                        } else {
                            "всё отправлено".to_string()
                        };
                        ui.label(RichText::new(right).size(11.5).color(DIM));
                    });
                });
                ui.add_space(6.0);
                if self.jobs.is_empty() {
                    // Nothing waiting: the whole card is the drop target.
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 40.0),
                        Sense::click(),
                    );
                    let p = ui.painter();
                    p.rect_filled(rect, Rounding::same(12.0), CARD2);
                    p.rect_stroke(
                        rect,
                        Rounding::same(12.0),
                        Stroke::new(
                            1.0_f32,
                            if resp.hovered() { GREEN_SOFT } else { BORDER },
                        ),
                    );
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        lang::tr("Перетащите файл в окно — или нажмите, чтобы выбрать"),
                        FontId::proportional(11.5),
                        if resp.hovered() { TEXT } else { MUTED },
                    );
                    if resp.clicked() {
                        pick = true;
                    }
                } else {
                    // Files already waiting: the list takes the room the drop
                    // zone had (dragging still works anywhere in the window).
                    egui::ScrollArea::vertical()
                        .max_height(if self.printing() { 78.0 } else { 112.0 })
                        .id_source("job-list")
                        .show(ui, |ui| {
                            for (i, job) in self.jobs.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    let color = match job.state {
                                        jobs::State::Waiting => AMBER,
                                        jobs::State::Queued => BLUE,
                                        jobs::State::Sent => GREEN,
                                        jobs::State::Failed => RED,
                                    };
                                    dot(ui, color, 3.0);
                                    ui.label(
                                        RichText::new(shorten(&job.name, 30))
                                            .size(12.0)
                                            .color(TEXT),
                                    );
                                    ui.label(
                                        RichText::new(jobs::human_size(job.size))
                                            .size(10.5)
                                            .color(DIM),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add_enabled(
                                                job.state != jobs::State::Queued,
                                                egui::Button::new(
                                                    RichText::new("×").size(13.0).color(DIM),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            remove = Some(i);
                                        }
                                        if ui
                                            .add_enabled(
                                                job.state == jobs::State::Waiting,
                                                egui::Button::new(
                                                    RichText::new(if self.paper_fault {
                                                        "В файл"
                                                    } else {
                                                        "Печать"
                                                    })
                                                    .size(11.0),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            if self.paper_fault {
                                                export_now = Some(i);
                                            } else {
                                                print_now = Some(i);
                                            }
                                        }
                                    });
                                });
                                if !job.note.is_empty() {
                                    ui.label(
                                        RichText::new(format!("    {}", shorten(&job.note, 62)))
                                            .size(10.0)
                                            .color(DIM),
                                    );
                                }
                            }
                        });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                to_send > 0
                                    && !self.printing()
                                    && (self.paper_fault || !self.queue_pick.is_empty()),
                                egui::Button::new(format!(
                                    "{} ({to_send})",
                                    if self.paper_fault {
                                        "Сохранить все"
                                    } else {
                                        "Печать всех"
                                    }
                                )),
                            )
                            .clicked()
                        {
                            print_all = true;
                        }
                        if ui.button("Добавить файл…").clicked() {
                            pick = true;
                        }
                        if ui
                            .add_enabled(!self.printing(), egui::Button::new("Очистить"))
                            .clicked()
                        {
                            clear = true;
                        }
                    });
                }
                if let Some(msg) = &self.job_msg {
                    ui.add_space(6.0);
                    notice(ui, msg.0, &msg.1);
                }
                // In a short window this line is the first thing to go: the
                // explanation is already on the settings page.
                if ui.ctx().screen_rect().height() >= 700.0 {
                    ui.label(
                        RichText::new(lang::tr(if self.paper_fault {
                            "Принтер не берёт бумагу: «В файл» сохраняет лист картинкой, \
                             на устройство ничего не уходит."
                        } else {
                            "Текст и картинки капсула печатает сама, прямо в принтер. \
                             Документы Word верстает Word, а её готовую страницу приносит \
                             приём «Некромант»."
                        }))
                        .size(10.0)
                        .color(DIM),
                    );
                }
            });
        if pick {
            self.add_files_dialog();
        }
        if let Some(i) = print_now {
            self.print_job(i);
        }
        if let Some(i) = export_now {
            self.export_job(i);
        }
        if print_all {
            self.print_all();
        }
        if let Some(i) = remove {
            self.jobs.remove(i);
        }
        if clear {
            self.jobs.clear();
            self.job_msg = None;
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(4.0);
        ui.label(RichText::new(lang::tr("Настройки")).size(24.0).strong().color(TEXT));
        ui.add_space(2.0);
        ui.label(
            RichText::new(lang::tr("Всё, что не нужно каждый день: принтер, драйверы, проверки, журнал и объяснения."))
                .size(12.5)
                .color(MUTED),
        );
        ui.add_space(14.0);

        // Язык: по умолчанию язык Windows, но человек может выбрать вручную.
        section(ui, "lang", &lang::tr("Язык"), true, |ui| {
            let stored = sys::read_setting("lang").unwrap_or_else(|| "auto".into());
            let mut choice = stored.clone();
            ui.horizontal(|ui| {
                for (key, label) in [
                    ("auto", "По системе"),
                    ("ru", "Русский"),
                    ("en", "Английский"),
                ] {
                    if ui.selectable_label(choice == key, lang::tr(label)).clicked() {
                        choice = key.to_string();
                    }
                }
            });
            if choice != stored {
                sys::write_setting("lang", &choice);
                lang::set(match choice.as_str() {
                    "ru" => lang::Lang::Ru,
                    "en" => lang::Lang::En,
                    _ => lang::pick(),
                });
                // The sample sheet follows the window; a page the person wrote
                // or opened is never touched.
                if self.text_is_sample {
                    self.job_text = sample_sheet();
                    self.preview_dirty = true;
                }
            }
            ui.add_space(6.0);
            if ui.button(lang::tr("Показать вступление")).clicked() {
                self.intro_start = Some(Instant::now());
                self.intro_at = None;
                sys::write_setting("intro_seen", "0");
            }
        });

        // Приём заданий с телефона: this computer offers its printer to the
        // phone, and can pass a page on to another «Некромант» with a printer.
        section(ui, "net", &lang::tr("Приём заданий с телефона"), true, |ui| {
            let mut on = self.net_on;
            if ui
                .checkbox(
                    &mut on,
                    RichText::new(lang::tr("Разрешить печать с телефона и других компьютеров"))
                        .size(12.0),
                )
                .changed()
            {
                self.toggle_net(on);
            }
            ui.add_space(4.0);
            // Was capt::Printer::present(): a blocking TCP connect on every
            // repaint, which is what made this page lag while scrolling. The
            // background probe already keeps this answer fresh.
            let role = if self.printer_seen().unwrap_or(false) {
                lang::tr("Принтер подключён к этому компьютеру")
            } else {
                lang::tr("Принтера здесь нет — задание можно передать другому «Некроманту»")
            };
            ui.label(RichText::new(role).size(11.5).color(GREEN_SOFT));
            if ui
                .button(lang::tr("Найти «Некромантов»"))
                .on_hover_text(lang::tr("Поиск других компьютеров с «Некромантом» в этой сети"))
                .clicked()
            {
                net::rescan(self.net_port, capt::Printer::present(), self.net_on);
                self.note(Level::Info, "Поиск «Некромантов» в сети");
            }
            if self.net_on {
                let host = net::local_ip().unwrap_or_else(|| "…".into());
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("ipp://{host}:{}/ipp/print", self.net_port))
                        .size(11.5)
                        .color(if self.net_on { GREEN_SOFT } else { DIM }),
                );
                ui.label(
                    RichText::new(lang::tr(
                        "Доступ открыт всем устройствам в этой сети, пока галочка стоит. Пароля и учётной записи у принтера нет.",
                    ))
                    .size(10.5)
                    .color(DIM),
                );
            }

            ui.add_space(8.0);
            ui.label(RichText::new(lang::tr("Найдены в сети")).size(11.5).color(MUTED));
            let found = net::peers();
            if found.is_empty() {
                ui.label(
                    RichText::new(lang::tr("пока никого — включите поиск на другом компьютере"))
                        .size(10.5)
                        .color(DIM),
                );
            }
            for peer in found {
                let mark = if peer.printer {
                    lang::tr("принтер здесь")
                } else {
                    lang::tr("без принтера")
                };
                ui.label(
                    RichText::new(format!("{} · {}:{} · {mark}", peer.name, peer.host, peer.port))
                        .size(11.0)
                        .color(if peer.printer { GREEN_SOFT } else { DIM }),
                );
            }
            if let Some(peer) = net::target() {
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        lang::tr("Печать пойдёт через:"),
                        peer.name
                    ))
                    .size(11.0)
                    .color(GREEN_SOFT),
                );
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(lang::tr("Адрес вручную")).size(11.5).color(MUTED));
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.net_manual)
                        .hint_text("IP:6310")
                        .desired_width(180.0),
                );
                if edit.lost_focus() {
                    net::set_manual(&self.net_manual);
                }
            });
        });

        // Счётчики и обслуживание
        section(ui, "counters", &lang::tr("Счётчики и обслуживание"), true, |ui| {
            kv(ui, &lang::tr("Всего листов"), &counters::pages_total().to_string());
            kv(ui, &lang::tr("После чистки"), &counters::pages_since_service().to_string());
            kv(ui, &lang::tr("Заданий"), &counters::jobs_total().to_string());
            kv(
                ui,
                &lang::tr("Случаев «лист остался»"),
                &counters::pickup_fails().to_string(),
            );
            if let Some(hint) = counters::service_hint() {
                ui.add_space(4.0);
                notice(ui, Level::Warn, &hint);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(lang::tr("Сбросить после чистки")).clicked() {
                    counters::reset_service();
                    self.note(Level::Info, lang::tr("Счётчик обслуживания сброшен"));
                }
                if ui.button(lang::tr("Сбросить всё")).clicked() {
                    counters::reset_all();
                    self.note(Level::Info, lang::tr("Все счётчики сброшены"));
                }
            });
        });

        // Принтер и печать
        section(ui, "printer", &lang::tr("Принтер и печать"), true, |ui| {
            if self.snap.queues.is_empty() {
                notice(ui, Level::Warn, "Очередей печати пока нет. Нажмите «Повторить настройку» ниже.");
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(lang::tr("Очередь")).size(12.0).color(MUTED));
                    egui::ComboBox::from_id_source("queue")
                        .selected_text(if self.queue_pick.is_empty() {
                            "— не выбрана —".to_string()
                        } else {
                            self.queue_pick.clone()
                        })
                        .width(320.0)
                        .show_ui(ui, |ui| {
                            for q in &self.snap.queues {
                                ui.selectable_value(&mut self.queue_pick, q.name.clone(), q.name.clone());
                            }
                        });
                });
                if let Some(q) = self.snap.queues.iter().find(|q| q.name == self.queue_pick).cloned() {
                    kv(ui, &lang::tr("Драйвер"), if q.driver.is_empty() { "—" } else { &q.driver });
                    kv(ui, &lang::tr("Порт"), if q.port.is_empty() { "—" } else { &q.port });
                    if q.port.to_ascii_uppercase().starts_with("USB")
                        && matches!(capt::transport(), capt::Transport::Usb)
                    {
                        ui.label(
                            RichText::new(
                                "Номер USB001 — это просто гнездо, которое выбрала Windows. \
                                 Принтер можно переставлять в любой USB-порт: программа находит его сама.",
                            )
                            .size(10.5)
                            .color(DIM),
                        );
                    }
                }
            }
            ui.add_space(6.0);
            let mut fault = self.paper_fault;
            if ui
                .checkbox(
                    &mut fault,
                    RichText::new(
                        lang::tr("Принтер не берёт бумагу — ничего не отправлять на устройство"),
                    )
                    .size(12.0),
                )
                .changed()
            {
                self.paper_fault = fault;
                sys::write_setting("paper_fault", if fault { "1" } else { "0" });
                let text = if fault {
                    "Режим без печати: листы сохраняются в файл"
                } else {
                    "Печать на устройство снова разрешена"
                };
                self.note(Level::Info, text);
            }
            if self.paper_fault {
                ui.add_space(4.0);
                notice(
                    ui,
                    Level::Warn,
                    "Отправка на принтер выключена: задания сохраняются картинками в файл. \
                     Когда подача бумаги заработает, снимите галочку. Если мотор крутится, \
                     а лист остаётся в лотке, — разрыхлите колоду и протрите ролик захвата.",
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(lang::tr("Качество печати")).size(12.0).color(MUTED));
                let mut q = capt::quality();
                egui::ComboBox::from_id_source("quality")
                    .selected_text(match q {
                        capt::Quality::Text => lang::tr("Текст"),
                        capt::Quality::Photo => lang::tr("Фото"),
                        capt::Quality::Draft => lang::tr("Черновик"),
                    })
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut q, capt::Quality::Text, lang::tr("Текст"));
                        ui.selectable_value(&mut q, capt::Quality::Photo, lang::tr("Фото"));
                        ui.selectable_value(&mut q, capt::Quality::Draft, lang::tr("Черновик"));
                    });
                if q != capt::quality() {
                    capt::set_quality(q);
                    self.note(Level::Info, lang::tr("Режим качества изменён"));
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(lang::tr("Подключение")).size(12.0).color(MUTED));
                let net = matches!(capt::transport(), capt::Transport::Net(..));
                if ui.selectable_label(!net, "USB").clicked() && net {
                    sys::write_setting("transport", "usb");
                }
                if ui.selectable_label(net, lang::tr("Сеть (роутер)")).clicked() && !net {
                    sys::write_setting("transport", "net");
                    self.note(
                        Level::Info,
                        lang::tr(
                            "Через роутер печать медленнее: лист идёт 15–30 с, документ \
                             печатается по листу.",
                        ),
                    );
                    // No address of somebody else's network is written here:
                    // the scan finds the print server and takes its real one.
                    if sys::read_setting("net_printer_host").unwrap_or_default().is_empty() {
                        self.scan_applied = false;
                        net::start_scan();
                    }
                }
            });
            if matches!(capt::transport(), capt::Transport::Net(..)) {
                // Said before the address, not after a failure: the router sets
                // the pace here, and a long document is slow by design.
                ui.label(
                    RichText::new(lang::tr(
                        "Скорость здесь задаёт принт-сервер роутера: 2–3 страницы в минуту, \
                         документ печатается по листу с остановкой между листами. На слабом \
                         роутере или большом документе печать может замедлиться и оборваться — \
                         отправьте задание заново; если порт принтера пропал, перезагрузите \
                         роутер. Быстро, 5–6 страниц в минуту, печатает компьютер с принтером \
                         на USB.",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(lang::tr("Роутер")).size(11.5).color(MUTED));
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.net_printer_host).desired_width(140.0),
                    );
                    if edit.lost_focus() {
                        sys::write_setting("net_printer_host", &self.net_printer_host);
                    }
                    ui.label(RichText::new(lang::tr("порт")).size(11.0).color(DIM));
                    let pe = ui.add(
                        egui::TextEdit::singleline(&mut self.net_printer_port).desired_width(56.0),
                    );
                    if pe.lost_focus() {
                        sys::write_setting("net_printer_port", &self.net_printer_port);
                    }
                    if ui.button(lang::tr("Проверить")).clicked() {
                        let ok = capt::Printer::present();
                        self.net_seen.store(ok, Ordering::Relaxed);
                        self.note(
                            if ok { Level::Info } else { Level::Warn },
                            lang::tr(if ok {
                                "Принт-сервер отвечает"
                            } else {
                                "Принт-сервер не отвечает"
                            }),
                        );
                    }
                    if ui.button(lang::tr("Найти в сети")).clicked() {
                        self.scan_applied = false;
                        net::start_scan();
                    }
                });
                if let crate::capt::Transport::Net(host, port) = crate::capt::transport() {
                    if host.is_empty() {
                        ui.label(
                            RichText::new(lang::tr(
                                "Адрес принтера не выбран — нажмите «Найти в сети»",
                            ))
                            .size(11.5)
                            .color(AMBER),
                        );
                    } else {
                        let (text, good) = match self.printer_seen() {
                            Some(true) => (format!("Принтер {host}:{port} отвечает"), true),
                            Some(false) => (format!("Принтер {host}:{port} не отвечает"), false),
                            None => (format!("Проверяю принтер {host}:{port}…"), false),
                        };
                        ui.label(
                            RichText::new(text)
                                .size(11.5)
                                .color(if good { GREEN } else { AMBER }),
                        );
                    }
                }
                if net::scan_running() {
                    ui.label(RichText::new(lang::tr("Ищу принт-серверы…")).size(11.0).color(DIM));
                } else if let Some(list) = net::scan_results() {
                    if list.is_empty() {
                        ui.label(
                            RichText::new(lang::tr("ничего не нашлось")).size(11.0).color(AMBER),
                        );
                    }
                    // Nothing is picked automatically: an address is only a
                    // port that answered, and a foreign printer may well be
                    // the one that answered. The person chooses; the CAPT
                    // handshake runs on that single address and says whether
                    // this is a print server this app can drive.
                    self.scan_applied = true;
                    ui.horizontal_wrapped(|ui| {
                        for host in list {
                            if ui.button(format!("{host}:9100")).clicked() {
                                let address = host.clone();
                                let port: u16 = self.net_printer_port.parse().unwrap_or(9100);
                                let speaks = net::capt_answers(&address, port);
                                self.net_printer_host = address.clone();
                                self.net_printer_port = "9100".into();
                                sys::write_setting("net_printer_host", &address);
                                sys::write_setting("net_printer_port", "9100");
                                sys::write_setting("transport", "net");
                                if speaks {
                                    self.note(
                                        Level::Info,
                                        format!("{address}:9100 отвечает как принт-сервер — выбран"),
                                    );
                                } else {
                                    self.note(
                                        Level::Warn,
                                        format!(
                                            "{address}:9100 не ответил как принт-сервер. \
                                             Возможно, это другой принтер. Адрес сохранён, но проверьте печать."
                                        ),
                                    );
                                }
                            }
                        }
                    });
                }
                ui.collapsing(lang::tr("Как включить принт-сервер на роутере"), |ui| {
                    ui.label(
                        RichText::new(lang::tr(
                            "Keenetic: «USB-диски и принтеры» → принтер → «Прямое», порт 9100, включите двухсторонний обмен.",
                        ))
                        .size(10.5)
                        .color(DIM),
                    );
                    ui.label(
                        RichText::new(lang::tr(
                            "Padavan / ASUS: «USB-приложения» → «Принтер» → включить, RAW 9100.",
                        ))
                        .size(10.5)
                        .color(DIM),
                    );
                    ui.label(
                        RichText::new(lang::tr(
                            "OpenWrt: пакеты kmod-usb-printer и p9100 (или CUPS), порт 9100.",
                        ))
                        .size(10.5)
                        .color(DIM),
                    );
                    ui.hyperlink_to(lang::tr("Справка Keenetic"), "https://support.keenetic.com/");
                });
            }
        });

        // Печать и проверка: sheets and test pages live apart from the
        // connection settings, so one screen is not both at once.
        section(ui, "sheets", &lang::tr("Печать и проверка"), true, |ui| {
            ui.add_space(8.0);
            let printer_here = self.printer_seen() != Some(false);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.paper_fault && !self.printing(),
                        egui::Button::new(lang::tr("Пробная страница")),
                    )
                    .clicked()
                {
                    self.test_page();
                }
                if ui
                    .add_enabled(
                        !self.paper_fault && printer_here && !self.printing(),
                        egui::Button::new(lang::tr("Печать листа")),
                    )
                    .clicked()
                {
                    self.print_text_page();
                }
                if ui.button(lang::tr("Сохранить лист в файл…")).clicked() {
                    self.export_sheet();
                }
                if self.export_dir.is_some() && ui.button("Открыть папку").clicked() {
                    if let Some(dir) = &self.export_dir {
                        sys::open_folder(dir);
                    }
                }
                if ui.button(lang::tr("Проверить снова")).clicked() {
                    self.refresh();
                    self.start_monitor();
                }
            });
            if let Some(msg) = &self.print_msg {
                ui.add_space(4.0);
                notice(ui, msg.0, &msg.1);
            }
            if self.printing() {
                ui.add_space(6.0);
                self.print_progress_ui(ui);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(lang::tr("Страница для печати")).size(12.0).color(MUTED));
                if let Some(name) = &self.doc_file {
                    ui.label(RichText::new(format!("файл: {name}")).size(11.0).color(GREEN_SOFT));
                }
                if self.preview_docx.is_some() {
                    ui.label(
                        RichText::new("вёрстка документа")
                            .size(11.0)
                            .color(GREEN),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(lang::tr("Открыть текст…")).clicked() {
                        if let Some(path) = sys::pick_text_file() {
                            self.load_text_file(&path);
                        }
                    }
                });
            });
            ui.label(
                RichText::new(lang::tr(
                    "Перетащите файл в окно — он встанет в очередь капсулы. \
                     Документ Word печатается со своим форматированием: заголовки, \
                     списки, таблицы, картинки. Текст ниже можно поправить перед печатью; \
                     правка возвращает простую страницу.",
                ))
                .size(10.5)
                .color(DIM),
            );
            let resp = ui.add(
                egui::TextEdit::multiline(&mut self.job_text)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Body),
            );
            if resp.changed() {
                self.preview_dirty = true;
                self.doc_file = None;
                self.preview_docx = None;
                self.text_is_sample = false;
            }
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_source("paper")
                    .selected_text(self.paper.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.paper, print::Paper::A4, "A4");
                        ui.selectable_value(&mut self.paper, print::Paper::Letter, "Letter");
                        ui.selectable_value(&mut self.paper, print::Paper::Legal, "Legal");
                    });
                if ui.button("−").clicked() && self.margin_mm > 5.0 {
                    self.margin_mm -= 1.0;
                    self.preview_dirty = true;
                }
                ui.label(RichText::new(format!("поля {:.0} мм", self.margin_mm)).size(11.5).color(MUTED));
                if ui.button("+").clicked() && self.margin_mm < 25.0 {
                    self.margin_mm += 1.0;
                    self.preview_dirty = true;
                }
            });
            if let Some(tex) = &self.preview {
                ui.add_space(8.0);
                ui.add(egui::Image::new(tex).rounding(Rounding::same(6.0)));
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.page_index > 0, egui::Button::new("‹")).clicked() {
                        self.page_index -= 1;
                        self.preview_dirty = true;
                    }
                    ui.label(
                        RichText::new(format!(
                            "предпросмотр · страница {} из {}",
                            self.page_index + 1,
                            self.page_count
                        ))
                        .size(10.5)
                        .color(DIM),
                    );
                    if ui
                        .add_enabled(self.page_index + 1 < self.page_count, egui::Button::new("›"))
                        .clicked()
                    {
                        self.page_index += 1;
                        self.preview_dirty = true;
                    }
                });
            }
            let _ = ctx;
        });

        // Принтер как устройство Windows
        section(ui, "device", &lang::tr("Принтер в Windows и в Word"), true, |ui| {
            let queue = self
                .our_queue()
                .map(|q| q.name.clone())
                .unwrap_or_else(|| self.queue_pick.clone());
            if queue.is_empty() {
                notice(
                    ui,
                    Level::Warn,
                    "Очереди ещё нет — Word и другие программы принтера не увидят. \
                     Нажмите «Повторить настройку» ниже.",
                );
            } else {
                kv(ui, "Очередь в системе", &queue);
                kv(
                    ui,
                    "Видна в программах",
                    "да — это обычный принтер Windows (Файл, затем Печать)",
                );
                // The printer programs should use is the receiver: it takes the
                // page before the old driver can swallow it.
                let target = if self.inbox_ready() {
                    bundle::RECEIVER_NAME.to_string()
                } else {
                    queue.clone()
                };
                let def = sys::is_default_printer(&target);
                kv(
                    ui,
                    "По умолчанию",
                    if def {
                        if self.inbox_ready() {
                            "«Некромант» — да, сюда печатает всё"
                        } else {
                            "да, сюда печатает всё"
                        }
                    } else if self.inbox_ready() {
                        "нет — выбран другой принтер, приём заданий не сработает"
                    } else {
                        "нет"
                    },
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let button = if self.inbox_ready() {
                        "Сделать «Некромант» по умолчанию"
                    } else {
                        "Сделать по умолчанию"
                    };
                    if ui
                        .add_enabled(
                            !def && !self.paper_fault,
                            egui::Button::new(button),
                        )
                        .clicked()
                    {
                        match sys::set_default_printer(&target) {
                            Ok(()) => {
                                self.print_msg =
                                    Some((Level::Ok, format!("«{target}» теперь принтер по умолчанию")));
                                self.note(Level::Ok, format!("Принтер по умолчанию: {target}"));
                            }
                            Err(e) => {
                                self.print_msg = Some((Level::Bad, e.clone()));
                                self.note(Level::Bad, e);
                            }
                        }
                    }
                    if ui.button("Устройства и принтеры").clicked() {
                        sys::open_devices_printers();
                    }
                    if ui.button("Свойства принтера").clicked() {
                        sys::printer_properties(&queue);
                    }
                });
                if self.paper_fault {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Пока принтер не берёт бумагу, по умолчанию его лучше не ставить — \
                             иначе чужие задания будут копиться в очереди.",
                        )
                        .size(10.5)
                        .color(DIM),
                    );
                }
            }
            ui.add_space(8.0);
            let state = self.inbox_state.clone();
            let ready = self.inbox_ready();
            kv(
                ui,
                "Приём заданий «Некромант»",
                if ready {
                    "включён — программа печатает на принтер «Некромант», готовую страницу забирает капсула"
                } else {
                    "не настроен — у программы нет своего принтера, страница уходит старому драйверу"
                },
            );
            if let Some(state) = &state {
                kv(ui, "Принтер «Некромант»", &format!("драйвер {}, порт {}", state.driver, state.port));
                if state.port.to_ascii_uppercase().contains("PROMPT") {
                    kv(
                        ui,
                        "Внимание",
                        "этот порт спрашивает имя файла: сохраняйте страницу в папку приёма, \
                         капсула заберёт её оттуда",
                    );
                }
            }
            kv(ui, "Папка приёма", &inbox::place_line());
            kv(
                ui,
                "Формат задания",
                "готовый PDF от той программы, которая печатала (Word, Chrome, просмотр PDF); \
                 капсула рисует его страницы в 600 dpi и печатает напрямую",
            );
            let mut auto = self.capture_auto;
            if ui
                .checkbox(
                    &mut auto,
                    RichText::new("Печатать пришедшие задания автоматически").size(12.0),
                )
                .changed()
            {
                self.capture_auto = auto;
                sys::write_setting("capture_auto", if auto { "1" } else { "0" });
                self.note(
                    Level::Info,
                    if auto {
                        "Автоматическая печать пришедших заданий включена"
                    } else {
                        "Пришедшие задания ждут кнопки"
                    },
                );
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.auto_running,
                        egui::Button::new("Настроить приём заданий"),
                    )
                    .clicked()
                {
                    self.start_setup();
                }
                if ui.button("Проверить приём").clicked() {
                    let name = bundle::RECEIVER_NAME;
                    let mut text = match spool::queue_state(name) {
                        Ok(state) => format!(
                            "Принтер «{}» — драйвер {}, порт {}, заданий {}",
                            state.name, state.driver, state.port, state.jobs
                        ),
                        Err(e) => e,
                    };
                    text.push_str(&format!(" · {}", inbox::place_line()));
                    text.push_str(&format!(" · файлов ждёт: {}", self.inbox.len()));
                    for arrival in self.inbox.iter().take(4) {
                        text.push_str(&format!(
                            " · {} ({} байт)",
                            arrival.name(),
                            arrival.bytes
                        ));
                    }
                    let report = sys::app_dir().join("logs").join("queue-probe.txt");
                    if let Some(dir) = report.parent() {
                        std::fs::create_dir_all(dir).ok();
                    }
                    let _ = std::fs::write(&report, format!("{text}\r\n"));
                    self.print_msg = Some((Level::Info, shorten(&text, 320)));
                    self.note(Level::Info, format!("{text} · отчёт {report:?}"));
                }
                if ui
                    .add_enabled(
                        !self.inbox.is_empty(),
                        egui::Button::new("Убрать пришедшие задания"),
                    )
                    .clicked()
                {
                    self.discard_all_arrivals();
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Приём — это самая обычная очередь Windows с именем «Некромант»: её видно в \
                     «Устройствах», в списке принтеров Word, Блокнота, Chrome и любой другой \
                     программы, и она назначена принтером по умолчанию. Печатает она не на бумагу, \
                     а в файл: драйвер PDF, который уже есть в Windows, кладёт готовую страницу в \
                     папку приёма. Капсула забирает её оттуда, рисует в 600 dpi и печатает на \
                     LBP-810 своим потоком CAPT 1. Поэтому вёрстку, поля и шрифты делает сама \
                     программа, а не капсула — на бумаге получается то же, что на экране.",
                )
                .size(11.0)
                .color(DIM),
            );
        });

        // Очередь капсулы: файлы, перетащенные в окно
        section(ui, "jobs", &lang::tr("Очередь капсулы (перетаскивание файлов)"), true, |ui| {
            self.jobs_card(ui);
        });

        // Трей и автозапуск
        section(ui, "tray", &lang::tr("Трей и автозапуск"), true, |ui| {
            if !self.tray_ready {
                notice(
                    ui,
                    Level::Warn,
                    "Значок в трее не появился — сворачивать окно в трей нельзя.",
                );
            }
            let mut auto = self.autostart;
            if ui
                .checkbox(&mut auto, "Запускать при входе в Windows свёрнуто в трей")
                .changed()
            {
                match sys::set_autostart(auto) {
                    Ok(()) => {
                        self.autostart = auto;
                        let text = if auto {
                            "Автозапуск включён: при входе в Windows программа ждёт в трее"
                        } else {
                            "Автозапуск выключен"
                        };
                        self.note(Level::Info, text);
                    }
                    Err(e) => {
                        self.autostart = sys::autostart_enabled();
                        self.note(Level::Bad, e);
                    }
                }
            }
            kv(ui, "Запись автозапуска", &sys::autostart_command());
            let mut close = self.close_to_tray;
            if ui
                .checkbox(&mut close, "Кнопка закрытия сворачивает в трей, а не закрывает")
                .changed()
            {
                self.close_to_tray = close;
                sys::write_setting("close_to_tray", if close { "1" } else { "0" });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.tray_ready, egui::Button::new("Свернуть в трей сейчас"))
                    .clicked()
                {
                    self.hide_to_tray(ctx);
                }
                ui.label(
                    RichText::new("Вернуть окно — двойной щелчок по значку у часов.")
                        .size(10.5)
                        .color(DIM),
                );
            });
        });

        // Кабель и порт: главный вопрос — «обязательно ли USB001?»
        section(ui, "usb", &lang::tr("Кабель и порт"), true, |ui| {
            let seen = self.printer_seen();
            let (found, found_level) = match &self.port {
                Some(p) if !p.port.is_empty() && seen == Some(true) => {
                    (format!("{} — подключён сейчас", p.port), Level::Ok)
                }
                Some(p) if !p.port.is_empty() && seen == Some(false) => (
                    format!("{} — Windows помнит, кабель сейчас не виден", p.port),
                    Level::Warn,
                ),
                Some(p) if !p.port.is_empty() => (p.port.clone(), Level::Warn),
                _ => ("не найден".into(), Level::Warn),
            };
            kv(ui, "Принтер по USB", &found);
            let queue = self
                .our_queue()
                .map(|q| {
                    format!(
                        "«{}» на {}",
                        q.name,
                        if q.port.is_empty() { "порту без имени" } else { &q.port }
                    )
                })
                .unwrap_or_else(|| "нет".into());
            kv(ui, "Очередь печати", &queue);
            let ports = install::usb_ports();
            let ports_line: String = if ports.is_empty() {
                "нет".to_string()
            } else {
                ports.join(", ")
            };
            kv(ui, "Гнёзда USB в системе", &ports_line);
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "USB001 — это не адрес, который нужно соблюдать, а просто номер, который \
                     Windows выдаёт гнезду при первом подключении. Программа каждый раз читает, \
                     в какое гнездо воткнут кабель, и сама перевязывает очередь. Переставлять \
                     кабель между портами можно свободно.",
                )
                .size(11.5)
                .color(DIM),
            );
            ui.add_space(6.0);
            if let Some((old, new)) = self.port_moved() {
                notice(
                    ui,
                    Level::Warn,
                    &format!("Очередь смотрит на {old}, принтер сейчас на {new}."),
                );
                ui.add_space(4.0);
                if ui
                    .add_enabled(
                        !self.auto_running,
                        egui::Button::new(format!("Перевязать очередь на {new}")),
                    )
                    .clicked()
                {
                    self.start_setup();
                }
            } else {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.auto_running, egui::Button::new("Проверить порт снова"))
                        .clicked()
                    {
                        self.refresh();
                        self.start_monitor();
                    }
                    ui.label(
                        RichText::new("Проверка читает систему заново, ничего не меняя.")
                            .size(10.5)
                            .color(DIM),
                    );
                });
            }
            if found_level == Level::Warn {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(
                        "Если кабель не виден: вставьте его в любой свободный USB-порт, \
                         дождитесь щелчка Windows и нажмите «Проверить порт снова». \
                         Порт USB001 соблюдать не нужно.",
                    )
                    .size(11.0)
                    .color(DIM),
                );
            }
        });

        // Установка и драйверы
        section(ui, "install", &lang::tr("Установка и драйверы"), true, |ui| {
            kv(ui, "Встроенный драйвер", &format!("{} · {}", bundle::CAPT_MODEL, bundle::CAPT_ENGINE));
            kv(ui, "Версия", &format!("{} от {}", bundle::CAPT_DRIVER_VERSION, bundle::CAPT_DRIVER_DATE));
            kv(ui, "Подпись", "Microsoft · WHQL");
            kv(ui, "Файлы", &format!("{} в папке программы", install::capt_file_count()));
            kv(
                ui,
                "Размер набора",
                &format!(
                    "{} · оригинал {}",
                    pkg::human_size(bundle::CAPT_BYTES as u64),
                    pkg::human_size(bundle::ORIGINAL_BYTES as u64)
                ),
            );
            kv(ui, "Оригинал 2007", &format!("Canon LBP-810, версия {}, только 32-бит", install::ORIGINAL_DRIVER_VERSION));
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Установка идёт одним запросом прав администратора: дальше окна нет, \
                     весь ответ Windows остаётся в отчёте ниже. Скачивать ничего не нужно.",
                )
                .size(11.5)
                .color(DIM),
            );
            let missing = install::missing_highlights();
            if !missing.is_empty() {
                ui.add_space(4.0);
                notice(ui, Level::Bad, &format!("Не хватает файлов: {}", missing.join(", ")));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = if self.auto_running { "Идёт настройка…" } else { "Повторить настройку" };
                let btn = ui.add_enabled(!self.auto_running, egui::Button::new(label));
                if btn.clicked() {
                    self.start_setup();
                }
                if ui.button("Открыть папку драйвера").clicked() {
                    sys::open_folder(&bundle::capt_dir());
                }
                if ui.button("Открыть папку журналов").clicked() {
                    sys::open_folder(&sys::app_dir().join("logs"));
                }
            });
            if let Some(msg) = &self.auto_msg {
                ui.add_space(6.0);
                notice(ui, msg.0, &msg.1);
            }
            ui.add_space(8.0);
            let can_show_steps = self.auto_any_marker || self.auto_msg.is_some() || self.show_install;
            if can_show_steps {
                let title = if self.show_install { "Скрыть шаги установки" } else { "Показать шаги установки" };
                if ui
                    .add(egui::Button::new(RichText::new(title).size(12.0).color(MUTED)).frame(false))
                    .clicked()
                {
                    self.show_install = !self.show_install;
                }
            }
            if self.show_install {
                ui.add_space(4.0);
                for step in &self.auto_steps {
                    let (color, mark) = match step.state.as_str() {
                        "ok" => (GREEN, "✓"),
                        "fail" => (RED, "!"),
                        "skip" => (DIM, "–"),
                        "run" => (BLUE, "•"),
                        _ => (DIM, "·"),
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(mark).size(12.0).color(color));
                        ui.label(RichText::new(step.label).size(12.0).color(TEXT));
                        if !step.text.is_empty() {
                            ui.label(RichText::new(&step.text).size(11.5).color(MUTED));
                        }
                    });
                }
                if !self.auto_detail.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Ответ Windows").size(11.5).color(MUTED));
                    egui::ScrollArea::vertical()
                        .max_height(150.0)
                        .id_source("install-detail")
                        .show(ui, |ui| {
                            for line in self.auto_detail.iter().rev().take(80).rev() {
                                ui.label(RichText::new(line).size(10.5).monospace().color(DIM));
                            }
                        });
                }
            }
        });

        // Проверка системы
        section(ui, "checks", &lang::tr("Проверка системы"), self.show_checks, |ui| {
            for (title, value, level, hint) in self.checks() {
                ui.horizontal(|ui| {
                    dot(ui, level.color(), 3.5);
                    ui.label(RichText::new(title).size(12.5).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(shorten(&value, 62)).size(11.5).color(MUTED));
                    });
                });
                if !hint.is_empty() {
                    ui.label(RichText::new(format!("    {hint}")).size(10.5).color(DIM));
                }
                ui.add_space(4.0);
            }
        });

        // Журнал
        section(ui, "log", &lang::tr("Журнал"), self.show_log, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Открыть папку журналов").clicked() {
                    sys::open_folder(&sys::app_dir().join("logs"));
                }
                if ui.button("Скопировать всё").clicked() {
                    let text: Vec<String> = self
                        .log
                        .iter()
                        .map(|l| format!("{} {}", l.at, l.text))
                        .collect();
                    ctx.copy_text(text.join("\n"));
                }
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .id_source("log-lines")
                .show(ui, |ui| {
                    for line in self.log.iter().rev() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&line.at).size(10.5).monospace().color(DIM));
                            ui.label(RichText::new(&line.text).size(11.0).color(line.level.color()));
                        });
                    }
                });
        });

        // О программе
        section(ui, "about", &lang::tr("Что такое «Некромант»"), self.show_about, |ui| {
            ui.label(
                RichText::new(
                    "Капсула — это небольшая программа-обёртка. Старый принтер не умеет объясняться с \
                     новой Windows, а Windows не умеет загружать его 32-битный драйвер 2007 года. \
                     «Некромант» ставит рядом подписанный 64-битный драйвер того же языка печати, \
                     кладёт оригинальный архив внутрь себя и связывает драйвер с портом, на котором \
                     висит принтер. Печать идёт обычным путём Windows: программа, очередь, драйвер, принтер.",
                )
                .size(12.0)
                .color(MUTED),
            );
            ui.add_space(8.0);
            ui.collapsing("Почему берётся драйвер другой модели", |ui| {
                ui.label(
                    RichText::new(
                        "Canon LBP3010/3018/3050 говорит на том же языке CAPT и выпустил для него \
                         подписанный 64-битный драйвер. Родной драйвер LBP-810 — только 32-битный и без \
                         подписи, поэтому на 64-битной системе его невозможно загрузить. Ничего в \
                         скачанном драйвере не правится: изменённый файл описания перестаёт совпадать с \
                         подписью, и Windows отказывается его ставить.",
                    )
                    .size(11.5)
                    .color(MUTED),
                );
            });
            egui::CollapsingHeader::new("Что лежит внутри")
                .default_open(self.show_files)
                .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Оригинальный самораспаковывающийся архив Canon LBP-810 (2007, 34 файла) и \
                         распакованный набор драйвера CAPT для 64-битной Windows с каталогом подписи \
                         Microsoft. Оба набора вложены в программу при сборке: интернет не нужен.",
                    )
                    .size(11.5)
                    .color(MUTED),
                );
                if let Some(p) = &self.package {
                    ui.add_space(6.0);
                    if ui
                        .add(egui::Button::new(RichText::new("Показать файлы оригинального архива").size(11.5)).fill(CARD2))
                        .clicked()
                    {
                        self.show_files = !self.show_files;
                    }
                    if self.show_files {
                        egui::ScrollArea::vertical().max_height(180.0).id_source("pkg-files").show(ui, |ui| {
                            for e in &p.entries {
                                ui.label(
                                    RichText::new(format!(
                                        "{}  {}",
                                        pkg::human_size(e.size),
                                        if e.is_dir { format!("{}/", e.name) } else { e.name.clone() }
                                    ))
                                    .size(10.5)
                                    .monospace()
                                    .color(DIM),
                                );
                            }
                        });
                    }
                    ui.add_space(4.0);
                    for (ok, text) in p.cross_checks() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if ok { "✓" } else { "!" }).size(11.0).color(if ok { GREEN } else { RED }));
                            ui.label(RichText::new(text).size(10.5).color(DIM));
                        });
                    }
                    if let Some(s) = &p.settings {
                        ui.label(
                            RichText::new(format!(
                                "Настройки оригинала (0x403858): папка «{}», лицензия «{}»; строку «{}» оригинал печатает по ключу -info.",
                                s.folder, s.licensee, s.text8
                            ))
                            .size(10.5)
                            .color(DIM),
                        );
                        // 0x402511 hides the "open when done" box when the
                        // second settings string is empty; 0x403218 opens that
                        // file through 0x401eb4 with the third string as its
                        // arguments. The fifth string is a box shown before the
                        // window at all.
                        ui.label(
                            RichText::new(if s.open_file.is_empty() {
                                "Вторая и третья строки настроек пусты: запускать после распаковки нечего, флажок «открыть» оригинал скрывает (0x402511).".to_string()
                            } else if s.open_args.is_empty() {
                                format!(
                                    "После распаковки оригинал открыл бы «{}» без аргументов (0x403218 → 0x401eb4).",
                                    s.open_file
                                )
                            } else {
                                format!(
                                    "После распаковки оригинал открыл бы «{}» с аргументами «{}» (0x403218 → 0x401eb4).",
                                    s.open_file, s.open_args
                                )
                            })
                            .size(10.5)
                            .color(DIM),
                        );
                        if let Some(m) = &s.message {
                            ui.label(
                                RichText::new(format!(
                                    "Пятая строка настроек показала бы отдельное окно до главного (0x403218): «{m}»."
                                ))
                                .size(10.5)
                                .color(DIM),
                            );
                        }
                    }
                    if let Some(m) = &p.messages {
                        ui.label(
                            RichText::new(format!(
                                "Таблица сообщений (0x407000): {} строк; о неизвестном сжатии оригинал говорит «{}».",
                                m.len(),
                                m.get(29).map(|s| s.as_str()).unwrap_or("")
                            ))
                            .size(10.5)
                            .color(DIM),
                        );
                        if let Some(offs) = &p.message_offsets {
                            egui::CollapsingHeader::new("Сообщения и их смещения (0x407000, 0x40108f)")
                                .default_open(self.show_files)
                                .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(170.0)
                                    .id_source("pkg-messages")
                                    .show(ui, |ui| {
                                        for (i, text) in m.iter().enumerate() {
                                            let off = offs.get(i).copied().unwrap_or(0);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{i:2}  {off:4}  {}",
                                                    text.replace('\n', " ")
                                                ))
                                                .size(10.0)
                                                .monospace()
                                                .color(DIM),
                                            );
                                        }
                                        if let Some(off) = offs.get(pkg::MESSAGE_COUNT) {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{:2}  {:4}  шаблон окна, {} байт",
                                                    pkg::MESSAGE_COUNT,
                                                    off,
                                                    pkg::DIALOG_TEMPLATE_LEN
                                                ))
                                                .size(10.0)
                                                .monospace()
                                                .color(DIM),
                                            );
                                        }
                                    });
                            });
                        }
                    }
                }
            });
            ui.collapsing("Ограничения и честные оговорки", |ui| {
                ui.label(
                    RichText::new(
                        "Совместимость языка CAPT у разных поколений Canon не документирована: \
                         пробная страница — единственная настоящая проверка. Если принтер не отвечает, \
                         проверка системы покажет, дошло ли дело до порта. У LBP-810 нет датчика остатка \
                         тонера, поэтому процент тонера не выдумывается.",
                    )
                    .size(11.5)
                    .color(MUTED),
                );
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("Папка программы: {}", sys::app_dir().display()))
                    .size(10.5)
                    .color(DIM),
            );
        });
        ui.add_space(24.0);
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frames += 1;
        ctx.request_repaint();
        for event in ctx.input(|i| i.raw.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                if self.shot_saved {
                    continue;
                }
                let w = image.size[0] as u32;
                let h = image.size[1] as u32;
                let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                for px in &image.pixels {
                    rgba.extend_from_slice(&[px.r(), px.g(), px.b(), px.a()]);
                }
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).ok();
                }
                match image::save_buffer(&path, &rgba, w, h, image::ColorType::Rgba8) {
                    Ok(()) => {
                        println!("screenshot saved: {}", path.display());
                        self.shot_saved = true;
                    }
                    Err(e) => eprintln!("screenshot failed: {e}"),
                }
                // The self-test must really exit, not fold into the tray.
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        // Give the background check a moment to answer: the picture should show
        // the port Windows really has, not "checking". The frame cap keeps a
        // stuck PowerShell from turning the self-test into a hung window.
        let live_pending = self.live_rx.is_some();
        if (self.frames >= 120 && !live_pending) || self.frames >= 300 {
            if !self.shot_requested {
                self.shot_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // A frame that takes a second means something blocking sits in the UI
        // thread. CAPT_DEBUG=1 makes those frames say so by name in the log.
        let frame_start = std::time::Instant::now();
        self.pulse += 0.016;
        self.ticks += 1;
        if self.ticks == 1 {
            self.fit_to_screen(ctx);
        }
        self.poll_tray(ctx);
        // A window hidden in the tray renders nothing and schedules no frames.
        // Printing from the receiving folder is done by its own worker thread;
        // the tray thread shows the window and poll_tray turns that into SHOW/PRINT.
        if self.tray_hidden {
            // The tray thread calls ShowWindow(SW_RESTORE) itself; if the window
            // was restored by any other route, pick that up as well instead of
            // staying hidden from our point of view.
            let still_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(true));
            if still_minimized {
                return;
            }
            self.tray_hidden = false;
        }
        // Started by the Run key: leave only the icon by the clock.
        if self.start_minimized && self.ticks > 3 {
            self.start_minimized = false;
            self.hide_to_tray(ctx);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && self.close_to_tray
            && self.tray_ready
            && !self.quitting
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
        }
        let live_done = self.live_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(live) = live_done {
            self.apply_live(live);
        }
        if let Some(rx) = &self.mon_rx {
            if let Ok(m) = rx.try_recv() {
                self.apply_monitor(m);
            }
        }
        self.poll_setup();
        self.poll_print();
        self.poll_inbox();
        // Задания из папки приёма печатает отдельный поток (start_inbox_worker):
        // скрытое в трей окно не рисует кадры, и опрос из интерфейса замирал.
        if self.mon_rx.is_none() && self.mon_at.elapsed() > Duration::from_secs(10) {
            self.start_monitor();
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_files(dropped);
        }
        self.hover_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if self.preview_dirty {
            self.rebuild_preview(ctx);
        }
        if self.screenshot.is_some() {
            self.handle_screenshot(ctx);
        }

        // Escape leaves a secondary page: without it the journal had no way
        // back at all once the window was gone.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.page != Page::Home {
            self.page = Page::Home;
        }
        self.top_bar(ctx);
        self.footer(ctx);
        self.intro(ctx);
        egui::CentralPanel::default()
            .frame(Frame::none().fill(BG).inner_margin(Margin::symmetric(26.0, 10.0)))
            .show(ctx, |ui| match self.page {
                Page::Home => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.home(ui, ctx));
                }
                Page::Journal => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.journal_page(ui, ctx));
                }
                Page::Settings => {
                    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
                    if let Some(offset) = self.scroll {
                        area = area.vertical_scroll_offset(offset);
                    }
                    area.show(ui, |ui| self.settings(ui, ctx));
                }
            });

        if !self.tray_hidden {
            if self.auto_running || self.mon_rx.is_some() || self.printing() {
                ctx.request_repaint_after(Duration::from_millis(250));
            } else if self.screenshot.is_none() {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        if self.hover_files {
            self.drop_overlay(ctx);
        }
        self.author_window(ctx);
        if std::env::var_os("CAPT_DEBUG").is_some() {
            let took = frame_start.elapsed();
            if took.as_millis() > 150 {
                eprintln!("frame {} tick {} ms", self.ticks, took.as_millis());
            }
        }
    }
}

// ---------- small pieces ----------

/// One control in the title bar. Every control is drawn here — same width, same
/// fill, same rounding — so the row reads as one set. The lamp and the wording
/// are measured together and centred as one group; a chip may carry a cog on its
/// right edge, which is a second, independent target.
struct ChipHit {
    main: egui::Response,
    gear: Option<egui::Response>,
}

fn bar_chip(
    ui: &mut egui::Ui,
    label: &str,
    dot: Option<Color32>,
    left_icon: Option<(&egui::TextureHandle, Color32)>,
    right_icon: Option<&egui::TextureHandle>,
    fill: Color32,
    sense: Sense,
) -> ChipHit {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(118.0, 34.0), Sense::hover());
    let font = egui::FontId::proportional(12.0);
    let galley = ui.fonts(|f| f.layout_no_wrap(label.to_string(), font, TEXT));

    let slot = if right_icon.is_some() { 28.0 } else { 0.0 };
    let right = rect.right() - slot;
    let main_rect = egui::Rect::from_min_max(rect.min, egui::pos2(right, rect.bottom()));
    let main = ui.interact(main_rect, ui.id().with(("chip", label)), sense);

    let mut gear_hit = None;
    if right_icon.is_some() {
        let g_rect = egui::Rect::from_min_max(egui::pos2(right, rect.top()), rect.max);
        gear_hit = Some(ui.interact(g_rect, ui.id().with(("cog", label)), Sense::click()));
    }

    let p = ui.painter().clone();
    let hovered = main.hovered() || gear_hit.as_ref().map(|g| g.hovered()).unwrap_or(false);
    let fill = if hovered {
        lerp_color(fill, Color32::WHITE, 0.05)
    } else {
        fill
    };
    p.rect_filled(rect, Rounding::same(10.0), fill);
    p.rect_stroke(rect, Rounding::same(10.0), Stroke::new(1.0_f32, BORDER));

    let left_slot = if left_icon.is_some() {
        20.0
    } else if dot.is_some() {
        15.0
    } else {
        0.0
    };
    let total = left_slot + galley.size().x;
    let start = (rect.left() + right) / 2.0 - total / 2.0;

    if let Some((tex, tint)) = left_icon {
        let box_rect = egui::Rect::from_center_size(
            egui::pos2(start + 7.5, rect.center().y),
            Vec2::splat(15.0),
        );
        p.image(
            tex.id(),
            box_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    } else if let Some(color) = dot {
        p.circle_filled(egui::pos2(start + 3.5, rect.center().y), 3.5, color);
    }
    p.galley(
        egui::pos2(start + left_slot, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );

    if let (Some(tex), Some(hit)) = (right_icon, gear_hit.as_ref()) {
        p.line_segment(
            [
                egui::pos2(right, rect.top() + 9.0),
                egui::pos2(right, rect.bottom() - 9.0),
            ],
            Stroke::new(1.0_f32, BORDER),
        );
        let box_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 16.0, rect.center().y),
            Vec2::splat(15.0),
        );
        let tint = if hit.hovered() { TEXT } else { MUTED };
        p.image(
            tex.id(),
            box_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }

    ChipHit {
        main,
        gear: gear_hit,
    }
}

/// The test page in the language the window speaks.
// The receiving folder is watched by a thread of its own: a window hidden to the
// tray stops drawing frames, so polling from the interface would stop with it.
// Both the print and the claim live here, independent of the window.
static INBOX_BUSY: AtomicBool = AtomicBool::new(false);
static INBOX_LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn start_inbox_worker() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(400));
        if sys::read_setting("capture_auto").map(|v| v == "0").unwrap_or(false) {
            continue;
        }
        if INBOX_BUSY.swap(true, Ordering::SeqCst) {
            continue;
        }
        if let Some(arrival) = inbox::arrivals().into_iter().find(|a| a.finished()) {
            let name = arrival.name();
            // Settings the phone sent with the page sit next to it, before the
            // page is moved into the work folder.
            let sidecar = jobopts::sidecar(&arrival.path);
            let options = jobopts::Options::read(&sidecar);
            if let Ok(path) = inbox::claim(&arrival) {
                let cancel = Arc::new(AtomicBool::new(false));
                let mut quiet = |_: &str, _: f32| {};
                let answer = capture::print_file_with(&path, &name, &options, &mut quiet, &cancel)
                    .unwrap_or_else(|e| e);
                let _ = std::fs::remove_file(&sidecar);
                if let Ok(mut slot) = INBOX_LAST.lock() {
                    *slot = answer;
                }
            }
        }
        INBOX_BUSY.store(false, Ordering::SeqCst);
    });
}

fn sample_sheet() -> String {
    if lang::current() == lang::Lang::En {
        print::sample_text_en()
    } else {
        print::sample_text()
    }
}

fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    Frame::none()
        .fill(color.linear_multiply(0.12))
        .stroke(Stroke::new(1.0_f32, color.linear_multiply(0.35)))
        .rounding(Rounding::same(20.0))
        .inner_margin(Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                dot(ui, color, 3.0);
                ui.label(RichText::new(text).size(11.0).color(color));
            });
        });
}

fn chip(ui: &mut egui::Ui, label: &str, level: Level) {
    ui.horizontal(|ui| {
        dot(ui, level.color(), 3.0);
        ui.label(RichText::new(label).size(11.0).color(MUTED));
    });
    ui.add_space(10.0);
}

fn dot(ui: &mut egui::Ui, color: Color32, r: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(r * 2.0 + 4.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), r + 2.5, color.linear_multiply(0.18));
    ui.painter().circle_filled(rect.center(), r, color);
}

fn kv(ui: &mut egui::Ui, key: &str, value: &str) {
    if value.chars().count() > 48 {
        // A long path or command needs the whole width; putting it on its own
        // line keeps it readable instead of cutting it to an ellipsis.
        ui.label(RichText::new(key).size(11.5).color(MUTED));
        ui.add(egui::Label::new(
            RichText::new(value).size(10.5).monospace().color(TEXT),
        ));
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(11.5).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(11.5).color(TEXT));
        });
    });
}

fn notice(ui: &mut egui::Ui, level: Level, text: &str) {
    let color = level.color();
    Frame::none()
        .fill(color.linear_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, color.linear_multiply(0.30)))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

fn bar(ui: &mut egui::Ui, frac: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(420.0), 5.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(3.0), CARD2);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 1.0 {
        let fill = egui::Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        p.rect_filled(fill, Rounding::same(3.0), GREEN_SOFT);
    }
}

fn section(
    ui: &mut egui::Ui,
    id: &str,
    title: &str,
    open: bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(6.0);
    let _ = id;
    egui::CollapsingHeader::new(RichText::new(title).size(14.5).strong().color(TEXT))
        .default_open(open)
        .show(ui, |ui| {
            ui.add_space(4.0);
            Frame::none()
                .fill(CARD)
                .rounding(Rounding::same(14.0))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add(ui);
                });
        });
}

/// A page is identified by where it sits and how big it is: the same file with
/// a new job written into it counts as a new page.
fn arrival_key(arrival: &inbox::Arrival) -> String {
    format!("{}:{}", arrival.path.display(), arrival.bytes)
}

/// A page that could not be printed is moved out of the receiving folder, so it
/// is not retried every second, and kept where the person can print it again.
fn keep_failed_page(path: &std::path::Path) -> Option<PathBuf> {
    let dir = inbox::drop_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "pdf".into());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let target = dir.join(format!("не-напечаталось-{stamp}.{ext}"));
    if std::fs::rename(path, &target).is_ok() || std::fs::copy(path, &target).is_ok() {
        Some(target)
    } else {
        None
    }
}

/// Where sheets are written while printing on paper is off.
fn export_dir() -> PathBuf {
    sys::app_dir().join("Листы")
}

/// A safe file name for a sheet: no characters Windows forbids in a name.
fn file_stem(name: &str) -> String {
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    let cleaned: String = stem
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    if cleaned.trim().is_empty() {
        "лист".to_string()
    } else {
        cleaned
    }
}

fn shorten(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let take: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{take}…")
}

/// The eye: a dark lens with a live green core. It burns steadily when the
/// printer is ready, pulses while work is happening and turns amber when
/// something is missing.
/// The colour and the breathing of the living light: the eye and the
/// photograph of the machine share it, so the whole page pulses as one.
fn glow_of(phase: Phase, t: f32) -> (Color32, f32) {
    match phase {
        Phase::Ready => (GREEN, 0.88 + 0.12 * (t * 1.1).sin()),
        Phase::Working => (GREEN, 0.95 + 0.05 * (t * 4.0).sin().abs()),
        Phase::Attention => (AMBER, 0.84 + 0.10 * (t * 2.0).sin().abs()),
        Phase::NeedsSetup => (Color32::from_rgb(0x3f, 0xb8, 0x78), 0.62),
    }
}

fn draw_eye(p: &egui::Painter, rect: egui::Rect, phase: Phase, t: f32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.32;

    let (core, breath) = glow_of(phase, t);

    // A quiet halo: the lens glows a little past its rim, nothing more.
    for i in 0..28 {
        let f = i as f32 / 27.0;
        let rr = r * (1.42 - 0.38 * f);
        let a = (f.powf(2.5) * 8.0 * breath) as u8;
        p.circle_filled(c, rr, Color32::from_rgba_unmultiplied(core.r(), core.g(), core.b(), a));
    }

    // housing
    p.circle_filled(c, r * 1.09, Color32::from_rgb(0x0b, 0x11, 0x0e));
    p.circle_stroke(c, r * 1.09, Stroke::new(1.4_f32, Color32::from_rgb(0x26, 0x32, 0x2c)));
    p.circle_filled(c, r * 1.02, Color32::from_rgb(0x04, 0x0a, 0x07));

    // lens: dark rim into a living green orb
    let rim = Color32::from_rgb(0x08, 0x14, 0x0d);
    for i in 0..128 {
        let f = i as f32 / 127.0;
        let rr = r * 0.99 * (1.0 - f);
        let mix = f.powf(0.85) * 0.98;
        let base = lerp_color(rim, core.linear_multiply(breath), mix);
        let col = lerp_color(base, Color32::from_rgb(220, 255, 235), f.powf(7.0) * 0.22);
        p.circle_filled(c, rr, col);
    }
    p.circle_stroke(c, r * 0.70, Stroke::new(0.9_f32, core.linear_multiply(0.10)));

    // working: small satellites rotating around the housing
    if phase == Phase::Working {
        for k in 0..3 {
            let a = t * 2.4 + k as f32 * 2.094;
            let pos = c + Vec2::angled(a) * (r * 1.19);
            p.circle_filled(pos, 2.6, core);
            p.circle_filled(pos, 5.4, Color32::from_rgba_unmultiplied(core.r(), core.g(), core.b(), 26));
        }
    }
}

/// The machine itself: the photograph bundled in the executable, standing in
/// the same living light as the eye. Falling back to the eye alone keeps the
/// page whole if the picture cannot be decoded.
fn printer_hero(
    ui: &mut egui::Ui,
    tex: Option<&egui::TextureHandle>,
    glow: Option<&egui::TextureHandle>,
    skull: Option<&egui::TextureHandle>,
    phase: Phase,
    t: f32,
    h: f32,
) -> egui::Response {
    let ratio = if skull.is_some() {
        1.0
    } else {
        tex.map(|t| {
            let s = t.size_vec2();
            s.x / s.y.max(1.0)
        })
        .unwrap_or(0.86)
    };
    let w = (h * ratio).clamp(96.0, 300.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter();
    let c = rect.center();

    let (core, breath) = glow_of(phase, t);
    let base = w.max(h) * 0.5;
    if let Some(glow) = glow {
        let r = egui::Rect::from_center_size(c, Vec2::splat(base * 3.4));
        p.image(
            glow.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::from_rgba_unmultiplied(core.r(), core.g(), core.b(), (215.0 * breath) as u8),
        );
    }

    if let Some(skull) = skull {
        let s = skull.size_vec2();
        let k = (w / s.x).min(h / s.y);
        let img = egui::Rect::from_center_size(c, s * k);
        p.image(
            skull.id(),
            img,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        match tex {
            Some(tex) => {
                let s = tex.size_vec2();
                let k = (w / s.x).min(h / s.y);
                let img = egui::Rect::from_center_size(c, s * k);
                p.image(
                    tex.id(),
                    img,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => draw_eye(p, egui::Rect::from_center_size(c, Vec2::splat(h)), phase, t),
        }
    }
    response
}

/// The easter egg: one texture replaced with the next frame of the bundled
/// animated WebP. A hundred frames would be a hundred textures in video memory;
/// the file is small enough to decode a frame at a time.
struct Skull {
    decoder: image_webp::WebPDecoder<std::io::Cursor<&'static [u8]>>,
    texture: egui::TextureHandle,
    buffer: Vec<u8>,
    size: [usize; 2],
    next_at: f64,
}

impl Skull {
    fn new(ctx: &egui::Context) -> Option<Skull> {
        let decoder =
            image_webp::WebPDecoder::new(std::io::Cursor::new(crate::bundle::SKULL_WEBP)).ok()?;
        let (w, h) = decoder.dimensions();
        let len = decoder.output_buffer_size()?;
        let mut skull = Skull {
            decoder,
            texture: ctx.load_texture(
                "skull",
                egui::ColorImage {
                    size: [w as usize, h as usize],
                    pixels: vec![Color32::TRANSPARENT; w as usize * h as usize],
                },
                egui::TextureOptions::LINEAR,
            ),
            buffer: vec![0; len],
            size: [w as usize, h as usize],
            next_at: 0.0,
        };
        skull.step(0.0);
        Some(skull)
    }

    /// Show the next frame when its time has come; the file loops forever.
    fn advance(&mut self, now: f64) {
        if now >= self.next_at {
            self.step(now);
        }
    }

    fn step(&mut self, now: f64) {
        let delay = match self.decoder.read_frame(&mut self.buffer) {
            Ok(ms) => ms.clamp(20, 200),
            Err(_) => {
                self.decoder.reset_animation();
                self.decoder
                    .read_frame(&mut self.buffer)
                    .unwrap_or(40)
                    .clamp(20, 200)
            }
        };
        let image = egui::ColorImage::from_rgba_unmultiplied(self.size, &self.buffer);
        self.texture.set(image, egui::TextureOptions::LINEAR);
        self.next_at = now + delay as f64 / 1000.0;
    }
}

/// A soft round light, built once as a texture so the halo around the printer
/// stays smooth instead of showing the rings of a stack of circles.
fn load_glow(ctx: &egui::Context) -> egui::TextureHandle {
    let n = 96usize;
    let mut pixels = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let dx = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let dy = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let d = (dx * dx + dy * dy).sqrt().min(1.0);
            let a = ((1.0 - d).powf(2.4) * 150.0) as u8;
            pixels.push(Color32::from_rgba_premultiplied(a, a, a, a));
        }
    }
    ctx.load_texture(
        "glow",
        egui::ColorImage {
            size: [n, n],
            pixels,
        },
        egui::TextureOptions::LINEAR,
    )
}

/// The photograph out of the executable with the empty transparent margin
/// around the printer dropped, so both the window picture and the icon show
/// the machine itself and nothing else.
fn cropped_photo() -> Option<image::RgbaImage> {
    let full = image::load_from_memory_with_format(bundle::PRINTER_PNG, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (w, h) = full.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for (x, y, px) in full.enumerate_pixels() {
        if px[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image())
}

/// The app's mark for the title bar, the task bar and Alt+Tab: the same
/// artwork as the phone icon, at a size Windows asks for.
fn window_icon() -> Option<egui::IconData> {
    let full = image::load_from_memory_with_format(bundle::ICON_PNG, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let small = image::imageops::resize(&full, 64, 64, image::imageops::FilterType::Lanczos3);
    Some(egui::IconData {
        rgba: small.into_raw(),
        width: 64,
        height: 64,
    })
}

/// Reads the photograph out of the executable, drops the empty transparent
/// margin around the printer and keeps it at a size a texture likes.
fn load_photo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let crop = cropped_photo()?;
    let target_h = 440.0_f32;
    let k = (target_h / crop.height() as f32).min(1.0);
    let tw = ((crop.width() as f32 * k).round() as u32).max(1);
    let th = ((crop.height() as f32 * k).round() as u32).max(1);
    let small = if k < 1.0 {
        image::imageops::resize(&crop, tw, th, image::imageops::FilterType::Lanczos3)
    } else {
        crop
    };
    let pixels: Vec<Color32> = small
        .pixels()
        .map(|p| {
            let a = p[3] as u32;
            let m = |v: u8| ((v as u32 * a) / 255) as u8;
            Color32::from_rgba_premultiplied(m(p[0]), m(p[1]), m(p[2]), p[3])
        })
        .collect();
    let size = [small.width() as usize, small.height() as usize];
    Some(ctx.load_texture(
        "printer",
        egui::ColorImage { size, pixels },
        egui::TextureOptions::LINEAR,
    ))
}

fn load_gear(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    load_icon(ctx, "gear", crate::bundle::GEAR_PNG)
}

/// A white-on-transparent PNG from the assets: tinted when painted, so one file
/// serves the lit and the dimmed state.
fn load_icon(ctx: &egui::Context, name: &str, png: &[u8]) -> Option<egui::TextureHandle> {    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let pixels: Vec<Color32> = img
        .pixels()
        .map(|p| {
            let a = p[3] as u32;
            let m = |v: u8| ((v as u32 * a) / 255) as u8;
            Color32::from_rgba_premultiplied(m(p[0]), m(p[1]), m(p[2]), p[3])
        })
        .collect();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(
        name,
        egui::ColorImage { size, pixels },
        egui::TextureOptions::LINEAR,
    ))
}

/// A page of the journal: a PNG written by the PDF reader.
fn load_image_file(ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureHandle> {
    let img = image::open(path).ok()?.to_rgba8();
    let pixels: Vec<Color32> = img
        .pixels()
        .map(|p| {
            let a = p[3] as u32;
            let m = |v: u8| ((v as u32 * a) / 255) as u8;
            Color32::from_rgba_premultiplied(m(p[0]), m(p[1]), m(p[2]), p[3])
        })
        .collect();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(
        format!("page-{}", path.display()),
        egui::ColorImage { size, pixels },
        egui::TextureOptions::LINEAR,
    ))
}

/// "5 мин назад" without pulling in a date library: the journal only needs the
/// rough age of a job.
fn age_text(at_ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let secs = now.saturating_sub(at_ms) / 1000;
    if secs < 60 {
        lang::tr("только что")
    } else if secs < 3600 {
        format!("{} {}", secs / 60, lang::tr("мин назад"))
    } else if secs < 86_400 {
        format!("{} {}", secs / 3600, lang::tr("ч назад"))
    } else {
        format!("{} {}", secs / 86_400, lang::tr("дн назад"))
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

fn parse_page(name: &str) -> Option<Page> {
    match name.to_ascii_lowercase().as_str() {
        "home" | "главная" | "main" => Some(Page::Home),
        "settings" | "настройки" | "настройка" => Some(Page::Settings),
        "journal" | "журнал" => Some(Page::Journal),
        _ => None,
    }
}

fn parse_demo(name: &str) -> Demo {
    match name.to_ascii_lowercase().as_str() {
        "ready" | "готово" => Demo::Ready,
        "setup" | "настроить" => Demo::Setup,
        "working" | "процесс" => Demo::Working,
        "files" | "очередь" => Demo::Files,
        "moved" | "переставлен" => Demo::Moved,
        "printing" | "печать" => Demo::Printing,
        "batch" | "пачка" => Demo::Batch,
        _ => Demo::None,
    }
}

/// An exclusive lock file: the second process cannot open it and exits.
fn single_instance() -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    let path = crate::sys::app_dir().join("capsule.lock");
    let _ = std::fs::create_dir_all(crate::sys::app_dir());
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .share_mode(0)
        .open(path)
        .ok()
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // One capsule at a time. A second copy opened by hand while the autostart
    // one is running used to fight the first for the print queue and the port,
    // and jobs got stuck between them.
    if !args.iter().any(|a| a.starts_with("--")) {
        if let Some(_lock) = single_instance() {
            // Keep the handle alive for the whole run.
            std::mem::forget(_lock);
        } else {
            return Ok(());
        }
    }
    // The release program is built for the Windows GUI subsystem, so it starts
    // with no console and `println!` from a check (`--queue-probe`, `--xps-render`)
    // would vanish. When any switch is given, borrow the console of the shell
    // that started the program.
    if args.iter().any(|a| a.starts_with("--")) {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        unsafe {
            AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
        }
    }
    let arg = |name: &str| -> Option<String> {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    // The interface speaks the language of Windows unless the person chose one
    // in the settings; `--lang ru|en` overrides both for a check or a screenshot.
    lang::set(match arg("--lang").as_deref() {
        Some("ru") => lang::Lang::Ru,
        Some("en") => lang::Lang::En,
        _ => lang::pick(),
    });
    // Nothing goes to the printer while the owner has marked it as unable to
    // pick paper up. The command-line self-tests are covered by the same rule,
    // so a script cannot send a sheet either; `--force-print` is the explicit
    // override for after the repair.
    if args
        .iter()
        .any(|a| a == "--print-capt" || a == "--print-self" || a == "--print-image" || a == "--queue-print")
        && !args.iter().any(|a| a == "--force-print")
        && sys::read_setting("paper_fault").map(|v| v != "0").unwrap_or(false)
    {
        eprintln!(
            "Отправка на принтер выключена: отмечено, что принтер не берёт бумагу. \
             Запустите с --force-print, когда подача заработает."
        );
        std::process::exit(4);
    }
    // Internal self-test: render the capsule's page and send it straight to
    // the LBP-810 over CAPT, bypassing the x64 queue and its CAPT 3 driver.
    if args.iter().any(|a| a == "--print-capt") {
        let text = print::sample_text();
        let lines = match print::Renderer::new() {
            Ok(r) => {
                let dpi = print::PREVIEW_DPI as f32;
                let px = 10.5 * dpi / 72.0;
                let (w_mm, _) = print::Paper::A4.mm();
                let usable = (w_mm - 2.0 * 12.0) / 25.4 * dpi;
                r.wrap(&text, px, usable)
            }
            Err(_) => text.lines().map(|s| s.to_string()).collect(),
        };
        let mut progress = |text: &str, part: f32| {
            println!("{:>5.1}% {text}", part * 100.0);
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        match capt::print_lines_if_lbp(
            "Canon LBP-810",
            &lines,
            12.0,
            10.5,
            print::Paper::A4,
            &mut progress,
            &cancel,
        ) {
            Some(Ok(note)) => {
                println!("{note}");
                std::process::exit(0);
            }
            Some(Err(e)) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
            None => {
                eprintln!("LBP-810 не найден на USB (или выбрана не A4)");
                std::process::exit(3);
            }
        }
    }

    // Diagnostic: draw a PDF (a page another program printed to «Некромант»)
    // into PNG pages, without touching the printer. This is what the capsule
    // does before turning a page into printer dots.
    if let Some(file) = arg("--pdf-render") {
        let out = arg("--out").unwrap_or_else(|| "shots/pdf".into());
        let dpi: u32 = arg("--dpi").and_then(|v| v.parse().ok()).unwrap_or(600);
        match pdf::render(
            std::path::Path::new(&file),
            std::path::Path::new(&out),
            dpi,
        ) {
            Ok(pages) => {
                for page in &pages {
                    println!("{}: {}×{}", page.path.display(), page.width, page.height);
                }
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: let Word write a .docx to PDF, the same call a dropped
    // document uses. Nothing is printed.
    if let Some(file) = arg("--word-pdf") {
        let out = arg("--out").unwrap_or_else(|| "shots/word.pdf".into());
        match word::export_pdf(std::path::Path::new(&file), std::path::Path::new(&out)) {
            Ok(done) => {
                println!(
                    "Word свёрстал {} стр.: {}",
                    done.pages,
                    done.pdf.display()
                );
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: write the setup script where the window would put it, without
    // asking for rights. The script can then be started by hand — the same
    // installation the button runs, with the same log to read.
    if args.iter().any(|a| a == "--setup-script") {
        if let Err(e) = bundle::ensure_capt() {
            eprintln!("{e}");
            std::process::exit(2);
        }
        let dir = crate::sys::app_dir().join("logs");
        let inputs = setup::Inputs {
            capt_dir: install::capt_path_string(),
            model: bundle::CAPT_MODEL.to_string(),
            queue: bundle::QUEUE_NAME.to_string(),
            receiver: bundle::RECEIVER_NAME.to_string(),
            receiver_driver: bundle::RECEIVER_DRIVER.to_string(),
            port_hint: String::new(),
            log: dir.join("setup.log").display().to_string(),
        };
        match setup::write_script(&inputs, &dir) {
            Ok(path) => {
                println!("{}", path.display());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: what the network discovery sees, and what this copy calls
    // itself. Nothing is printed.
    if args.iter().any(|a| a == "--net-probe") {
        let port = arg("--port")
            .and_then(|v| v.parse().ok())
            .unwrap_or(net::DEFAULT_PORT);
        net::start_discovery(port, crate::capt::Printer::present(), true);
        std::thread::sleep(std::time::Duration::from_secs(4));
        println!("сам: {}", net::self_line());
        let found = net::peers();
        if found.is_empty() {
            println!("других «Некромантов» в сети не видно");
        }
        for p in found {
            println!(
                "{} · {}:{} · принтер={}",
                p.name,
                p.host,
                p.port,
                if p.printer { "да" } else { "нет" }
            );
        }
        std::process::exit(0);
    }

    // Diagnostic: what is waiting in the receiving folder right now.
    if args.iter().any(|a| a == "--inbox") {
        println!("{}", inbox::place_line());
        let arrivals = inbox::arrivals();
        if arrivals.is_empty() {
            println!("готовых страниц нет");
        }
        for arrival in &arrivals {
            println!(
                "{} — {} байт, {}{}",
                arrival.path.display(),
                arrival.bytes,
                arrival.kind(),
                if arrival.finished() { ", готова" } else { ", ещё пишется" }
            );
        }
        std::process::exit(0);
    }

    // Diagnostic: print one page file exactly the way a received page is
    // printed (PDF, XPS or EMF), for a check with paper in the printer.
    if let Some(file) = arg("--print-inbox") {
        // Headless printing needs wall-clock marks: the log is the only way to
        // see whether a job is slow in the engine or on the wire.
        let began = std::time::Instant::now();
        let mut progress = |text: &str, part: f32| {
            println!(
                "[{:>6.1}s] {:>5.1}% {text}",
                began.elapsed().as_secs_f32(),
                part * 100.0
            );
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        match capture::print_file(std::path::Path::new(&file), "проверка", &mut progress, &cancel) {
            Ok(note) => {
                println!("{note}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: what the receiving side looks like right now — the queue
    // «Некромант», its port and the pages waiting in the receiving folder.
    // Read-only; this is what to send when a page does not come out.
    if args.iter().any(|a| a == "--queue-probe") {
        let queue = arg("--queue").unwrap_or_else(|| bundle::RECEIVER_NAME.to_string());
        let mut lines: Vec<String> = Vec::new();
        match spool::queue_state(&queue) {
            Ok(state) => {
                lines.push(format!(
                    "очередь «{}»: драйвер {}, порт {}, заданий {}",
                    state.name, state.driver, state.port, state.jobs
                ));
                lines.push(format!(
                    "состояние: {}",
                    if state.paused() {
                        "на паузе"
                    } else {
                        "готова принимать задания"
                    }
                ));
                lines.push(format!(
                    "папка заданий: {} ({})",
                    state.spool_dir.display(),
                    if std::fs::read_dir(&state.spool_dir).is_ok() {
                        "читается"
                    } else {
                        "не читается"
                    }
                ));
            }
            Err(e) => lines.push(e),
        }
        lines.push(format!("папка приёма: {}", inbox::place_line()));
        let waiting = inbox::arrivals();
        if waiting.is_empty() {
            lines.push("готовых страниц в папке приёма нет".into());
        } else {
            for arrival in &waiting {
                lines.push(format!(
                    "  {} — {} байт, {}{}",
                    arrival.name(),
                    arrival.bytes,
                    arrival.kind(),
                    if arrival.finished() {
                        ", готова"
                    } else {
                        ", ещё записывается"
                    }
                ));
            }
        }
        match spool::jobs(&queue) {
            Ok(jobs) if jobs.is_empty() => lines.push("заданий в очереди нет".into()),
            Ok(jobs) => {
                for job in jobs {
                    lines.push(format!("  задание {}: «{}»", job.id, job.name));
                }
            }
            Err(e) => lines.push(e),
        }
        for line in lines.iter() {
            println!("{line}");
        }
        // A GUI program's console output is easy to lose when it is started
        // from a shortcut; the same text goes to a file the person can send.
        let log = sys::app_dir().join("logs").join("queue-probe.txt");
        if let Some(dir) = log.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let _ = std::fs::write(&log, lines.join("\r\n") + "\r\n");
        println!("отчёт: {}", log.display());
        std::process::exit(0);
    }

    // Diagnostic: print one job from the queue the same way the window does.
    if let Some(id) = arg("--queue-print") {
        let id: u32 = id.trim().parse().unwrap_or(0);
        let queue = arg("--queue").unwrap_or_else(|| bundle::QUEUE_NAME.to_string());
        let mut progress = |text: &str, part: f32| {
            println!("{:>5.1}% {text}", part * 100.0);
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        match capture::print_job(&queue, id, &format!("задание {id}"), &mut progress, &cancel) {
            Ok(note) => {
                println!("{note}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: take every job out of the queue, e.g. after a job the old
    // driver already swallowed.
    if args.iter().any(|a| a == "--queue-clear") {
        let queue = arg("--queue").unwrap_or_else(|| bundle::QUEUE_NAME.to_string());
        match spool::jobs(&queue) {
            Ok(jobs) => {
                let mut done = 0;
                for job in &jobs {
                    match spool::delete_job(&queue, job.id) {
                        Ok(()) => done += 1,
                        Err(e) => eprintln!("{e}"),
                    }
                }
                println!("снято заданий: {done} из {}", jobs.len());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: render an XPS page package to PNG the way a captured job is
    // rendered, without touching the printer or the queue.
    if let Some(file) = arg("--xps-render") {
        let out = arg("--out").unwrap_or_else(|| "shots/xps".into());
        match xps::render(
            std::path::Path::new(&file),
            std::path::Path::new(&out),
            600,
        ) {
            Ok(pages) => {
                for page in &pages {
                    println!(
                        "{}: {}×{}",
                        page.path.display(),
                        page.width,
                        page.height
                    );
                }
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: turn a rendered page PNG into printer rows and report where
    // the ink landed, without sending anything to the printer.
    if let Some(file) = arg("--sheet-check") {
        match capt::rasterise_sheet(std::path::Path::new(&file)) {
            Ok(rows) => {
                let mut first = None;
                let mut last = 0usize;
                let mut ink = 0usize;
                let mut columns = (usize::MAX, 0usize);
                for (y, row) in rows.iter().enumerate() {
                    for (x, byte) in row.iter().enumerate() {
                        if *byte == 0 {
                            continue;
                        }
                        for bit in 0..8 {
                            if byte & (0x80 >> bit) != 0 {
                                ink += 1;
                                let px = x * 8 + bit;
                                columns.0 = columns.0.min(px);
                                columns.1 = columns.1.max(px);
                            }
                        }
                    }
                    if row.iter().any(|b| *b != 0) {
                        if first.is_none() {
                            first = Some(y);
                        }
                        last = y;
                    }
                }
                println!(
                    "строк {}, точка {}..{}, тёмных точек {}, столбцы {}..{}",
                    rows.len(),
                    first.unwrap_or(0),
                    last,
                    ink,
                    columns.0.min(columns.1),
                    columns.1
                );
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: the text the capsule reads out of a .docx without Word.
    if let Some(file) = arg("--docx-text") {
        match doc::read_docx_text(std::path::Path::new(&file)) {
            Ok(text) => {
                println!("{text}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: write a small .docx so the Word path can be checked on a
    // machine without Word.
    if let Some(file) = arg("--make-docx") {
        let paragraphs = [
            "Проверка документа Word",
            "Капсула читает абзацы из .docx и печатает их без Word и без драйвера.",
            "Третья строка: 0123456789",
        ];
        match doc::write_docx(std::path::Path::new(&file), &paragraphs) {
            Ok(()) => {
                println!("{file}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: a .docx that exercises the formatting — a heading, a centred
    // line, a numbered list, a bordered table and a picture.
    if let Some(file) = arg("--make-docx-rich") {
        let mut png = Vec::new();
        let drawn = {
            let img = image::GrayImage::from_fn(240, 160, |x, y| {
                // A dark diagonal band, so the picture is obvious on paper.
                let v = if (x as i32 - y as i32).abs() < 26 { 0 } else { 255 };
                image::Luma([v])
            });
            img.write_to(
                &mut std::io::Cursor::new(&mut png),
                image::ImageOutputFormat::Png,
            )
            .is_ok()
        };
        let picture = if drawn { Some(png.as_slice()) } else { None };
        match doc::write_docx_rich(std::path::Path::new(&file), picture) {
            Ok(()) => {
                println!("{file}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: lay a .docx out and save every page as a PNG, so the result
    // can be looked at without a printer. `--out` names the folder, `--dpi`
    // the resolution (default 150), `--page` keeps only one page.
    if let Some(file) = arg("--docx-render") {
        let out = arg("--out").unwrap_or_else(|| "shots/docx".into());
        let dpi: u32 = arg("--dpi")
            .and_then(|v| v.parse().ok())
            .unwrap_or(doc::PREVIEW_DPI);
        let only: Option<usize> = arg("--page").and_then(|v| v.parse().ok());
        let dir = std::path::PathBuf::from(&out);
        let result = (|| -> Result<(usize, Vec<String>), String> {
            std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
            let mut saved = Vec::new();
            let mut count = 0usize;
            let info = doc::layout_docx(
                std::path::Path::new(&file),
                dpi,
                print::Paper::A4,
                12.0,
                &mut |page| {
                    count += 1;
                    if only.is_none() || only == Some(count) {
                        let name = dir.join(format!("page-{count:03}.png"));
                        print::save_png(page, &name)?;
                        saved.push(name.display().to_string());
                    }
                    Ok(())
                },
            )?;
            Ok((info.pages.max(count), saved))
        })();
        match result {
            Ok((pages, files)) => {
                println!("страниц: {pages}");
                for f in files {
                    println!("{f}");
                }
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: what a spooled EMF holds — pages, size and how much ink.
    if let Some(file) = arg("--emf-probe") {
        let bytes = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{file}: {e}");
                std::process::exit(2);
            }
        };
        let parts = emf::split_pages(&bytes);
        println!("{}: {} байт, страниц {}", file, bytes.len(), parts.len());
        let out = arg("--out");
        match emf::render(&bytes, 150) {
            Ok(pages) => {
                for (i, page) in pages.iter().enumerate() {
                    let ink = page.pixels.iter().filter(|v| **v < 128).count();
                    println!(
                        "  страница {}: {}×{} точек, краски {}",
                        i + 1,
                        page.width,
                        page.height,
                        ink
                    );
                    if let Some(dir) = &out {
                        let dir = std::path::PathBuf::from(dir);
                        let _ = std::fs::create_dir_all(&dir);
                        let name = dir.join(format!("emf-{:03}.png", i + 1));
                        if let Err(e) = print::save_png(page, &name) {
                            eprintln!("{e}");
                        } else {
                            println!("  {}", name.display());
                        }
                    }
                }
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: how long the controller needs to accept data again after a
    // rejected job, printed second by second.
    if args.iter().any(|a| a == "--printer-wake") {
        let result = (|| -> Result<(), String> {
            let mut printer = capt::Printer::open()?;
            let info = printer.info()?;
            println!(
                "модель {:#04x}, версия {}.{}, блок {} байт, буферов {}",
                info.device_id, info.version_major, info.version_minor, info.block_size, info.buffers
            );
            let _ = printer.cmd(0xE0A3, &[]);
            let _ = printer.cmd(0xE0A2, &[]);
            let _ = printer.cmd(0xE0A4, &[]);
            let start = std::time::Instant::now();
            loop {
                let st = printer.status()?;
                println!(
                    "{:>5.1}s {} (raw {})",
                    start.elapsed().as_secs_f32(),
                    st.describe(),
                    st.raw.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
                );
                if !st.image_busy() {
                    println!("ready");
                    return Ok(());
                }
                if start.elapsed() > std::time::Duration::from_secs(30) {
                    println!("буфер данных всё ещё занят через 30 с");
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
        })();
        match result {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: render the capsule's test page and write the SCoA stream to
    // a file, so the encoder can be checked against the reference decoder
    // without sending anything to the printer.
    if let Some(out) = arg("--capt-stream") {
        let text = print::sample_text();
        let lines = match print::Renderer::new() {
            Ok(r) => {
                let dpi = print::PREVIEW_DPI as f32;
                let px = 10.5 * dpi / 72.0;
                let (w_mm, _) = print::Paper::A4.mm();
                let usable = (w_mm - 2.0 * 12.0) / 25.4 * dpi;
                r.wrap(&text, px, usable)
            }
            Err(_) => text.lines().map(|s| s.to_string()).collect(),
        };
        let result = (|| -> Result<String, String> {
            let rows = capt::rasterise(&lines, 12.0, 10.5)?;
            let stream = capt::encode_page(&rows, capt::A4_LINE_BYTES);
            std::fs::write(&out, &stream).map_err(|e| format!("Не записалось: {e}"))?;
            Ok(format!(
                "{} строк по {} байт, поток {} байт → {out}",
                rows.len(),
                capt::A4_LINE_BYTES,
                stream.len()
            ))
        })();
        match result {
            Ok(note) => {
                println!("{note}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: which page number does the printer accept for going online?
    if let Some(n) = arg("--capt-online") {
        let page: u16 = n.parse().unwrap_or(0);
        let result = (|| -> Result<(), String> {
            let mut printer = capt::Printer::open()?;
            let _ = printer.probe(0xA2A0);
            let reply = printer.probe_payload(
                0xE0A5,
                &[0xee, 0xdb, 0xea, 0xad, (page & 0xff) as u8, (page >> 8) as u8, 0, 0],
            )?;
            println!(
                "страница {page}: ответ [{}]",
                reply.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
            );
            let st = printer.status()?;
            println!("{}", st.describe());
            let _ = printer.probe(0xE0A9);
            Ok(())
        })();
        match result {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Diagnostic: try each clear/release command in turn and show what the
    // status looks like afterwards. This is how the stale `IM_DATA_BUSY` state
    // left by an aborted page is told apart from a healthy idle printer.
    if args.iter().any(|a| a == "--capt-probe") {
        let result = (|| -> Result<(), String> {
            let mut printer = capt::Printer::open()?;
            let info = printer.info()?;
            println!(
                "модель {:#04x}, версия {}.{}, блок {} байт, буферов {}",
                info.device_id, info.version_major, info.version_minor, info.block_size, info.buffers
            );
            let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ");
            for (label, op) in [
                ("статус 0xA0A0", 0xA0A0u16),
                ("снять ошибку 0xE0A2", 0xE0A2),
                ("сбросить данные 0xE0A4", 0xE0A4),
                ("снять брак 0xE0A3", 0xE0A3),
                ("сброс движка 0xE0A1", 0xE0A1),
                ("офлайн 0xE0A6", 0xE0A6),
                ("освободить 0xE0A9", 0xE0A9),
                ("онлайн 0xE0A5", 0xE0A5),
            ] {
                let payload = match op {
                    0xE0A5 => printer.probe_payload(op, &[0xee, 0xdb, 0xea, 0xad, 1, 0, 0, 0]),
                    _ => printer.probe(op),
                };
                match payload {
                    Ok(p) => println!("{label} -> [{}]", hex(&p)),
                    Err(e) => println!("{label} -> ошибка: {e}"),
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                match printer.status() {
                    Ok(st) => println!("    {}", st.describe()),
                    Err(e) => println!("    статус не прочитан: {e}"),
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Read-only: what the printer says about itself, without printing.
    if args.iter().any(|a| a == "--printer-reset") {
        let result = (|| -> Result<String, String> {
            let mut printer = capt::Printer::open()?;
            // Release first: a dead job leaves the unit reserved and no other
            // command can take it back.
            let _ = printer.cmd(0xE0A9, &[]);
            let _ = printer.cmd(0xE0A3, &[]);
            let _ = printer.cmd(0xE0A2, &[]);
            let _ = printer.cmd(0xE0A4, &[]);
            std::thread::sleep(std::time::Duration::from_millis(600));
            let st = printer.status_paper()?;
            Ok(st.describe())
        })();
        match result {
            Ok(text) => {
                println!("{text}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Read-only: what the printer says about itself, without printing.
    if args.iter().any(|a| a == "--printer-status") {        let result = (|| -> Result<String, String> {
            let mut printer = capt::Printer::open()?;
            let st = printer.status_paper()?;
            Ok(format!(
                "{} | raw {}",
                st.describe(),
                st.raw.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
            ))
        })();
        match result {
            Ok(text) => {
                println!("{text}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Internal self-test: send a picture straight over CAPT, the same path a
    // dropped image takes in the window.
    if let Some(file) = arg("--print-image") {
        let path = std::path::PathBuf::from(&file);
        let result = (|| -> Result<String, String> {
            let mut printer = capt::Printer::open()?;
            let rows = capt::rasterise_image(&path)?;
            let stream = capt::encode_page(&rows, capt::A4_LINE_BYTES);
            if std::env::var_os("CAPT_DEBUG").is_some() {
                eprintln!("{} строк, поток {} байт", rows.len(), stream.len());
            }
            let mut progress = |text: &str, part: f32| {
                eprintln!("{:>5.1}% {text}", part * 100.0);
            };
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let status = printer.send_page(
                &rows,
                capt::A4_LINE_BYTES,
                capt::A4_ROWS,
                true,
                &mut progress,
                &cancel,
            )?;
            Ok(format!("принтер принял картинку ({})", status.describe()))
        })();
        match result {
            Ok(note) => {
                println!("{note}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Internal self-test: print the capsule's own test page through a real
    // Windows queue. Used to prove that the installed driver and the printer
    // agree, without opening the window.
    if let Some(queue) = arg("--print-self") {
        let paper = match arg("--paper").unwrap_or_default().to_ascii_lowercase().as_str() {
            "letter" => print::Paper::Letter,
            "legal" => print::Paper::Legal,
            _ => print::Paper::A4,
        };
        let text = print::sample_text();
        let lines = match print::Renderer::new() {
            Ok(r) => {
                let dpi = print::PREVIEW_DPI as f32;
                let px = 10.5 * dpi / 72.0;
                let (w_mm, _) = paper.mm();
                let usable = (w_mm - 2.0 * 12.0) / 25.4 * dpi;
                r.wrap(&text, px, usable)
            }
            Err(_) => text.lines().map(|s| s.to_string()).collect(),
        };
        match print::print_text(&queue, &lines, 12.0, 10.5, paper) {
            Ok(()) => {
                println!("sent {} lines to {queue}", lines.len());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }

    // Internal self-test: print through a real Windows queue into a file, so
    // the multi-page path and the paper setting can be checked without paper.
    if let Some(out) = arg("--print-test") {
        let mut lines = Vec::new();
        for i in 1..=90 {
            lines.push(format!(
                "Строка {i:03}: проверка многостраничной печати — A4, поля 12 мм, Arial 10,5."
            ));
        }
        let paper = match arg("--paper").unwrap_or_default().to_ascii_lowercase().as_str() {
            "letter" => print::Paper::Letter,
            "legal" => print::Paper::Legal,
            _ => print::Paper::A4,
        };
        let result = print::print_text_to(
            "Microsoft Print to PDF",
            &lines,
            12.0,
            10.5,
            paper,
            Some(std::path::Path::new(&out)),
        );
        let log = format!("{out}.log");
        match result {
            Ok(()) => {
                // Give the PDF writer time to finish after EndDoc.
                std::thread::sleep(std::time::Duration::from_secs(6));
                let made = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
                let _ = std::fs::write(&log, format!("ok, file bytes = {made}\n"));
                std::process::exit(if made > 0 { 0 } else { 3 });
            }
            Err(e) => {
                let _ = std::fs::write(&log, format!("failed: {e}\n"));
                std::process::exit(2);
            }
        }
    }

    // Internal self-test: does Windows accept the tray icon on this machine?
    if let Some(out) = arg("--tray-test") {        let ok = tray::start();
        let _ = std::fs::write(&out, if ok { "tray ok\n" } else { "tray failed\n" });
        std::thread::sleep(std::time::Duration::from_millis(400));
        std::process::exit(if ok { 0 } else { 4 });
    }

    // `--autostart on|off` does the same thing as the checkbox, for scripts.
    if let Some(mode) = arg("--autostart") {
        let on = mode.eq_ignore_ascii_case("on") || mode == "1";
        std::process::exit(match sys::set_autostart(on) {
            Ok(()) => 0,
            Err(_) => 5,
        });
    }

    let screenshot = arg("--screenshot").map(PathBuf::from);
    let page = arg("--page").and_then(|s| parse_page(&s)).unwrap_or(Page::Home);
    let demo = arg("--demo").map(|s| parse_demo(&s)).unwrap_or(Demo::None);
    let expand = args.iter().any(|a| a == "--expand");
    let scroll = arg("--scroll").and_then(|s| s.parse::<f32>().ok());
    // Window size for layout checks: --size 760x620.
    let size = arg("--size")
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?])
        });
    // The Run key starts the program with --minimized: it lives in the tray.
    let minimized = args
        .iter()
        .any(|a| a == "--minimized" || a == "--tray" || a == "-m");

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size.unwrap_or([1120.0, 720.0]))
        .with_min_inner_size([760.0, 560.0])
        .with_taskbar(false)
        .with_title("Некромант — LBP810");
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    let intro_at: Option<f32> = arg("--intro-at").and_then(|v| v.parse().ok());

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let shot = screenshot.clone();
    eframe::run_native(
        "necromant-lbp810",
        options,
        Box::new(move |cc| {
            let mut app = App::new(cc, shot.clone(), page, demo, minimized);
            app.scroll = scroll;
            app.intro_at = intro_at;
            if args.iter().any(|a| a == "--journal") {
                app.page = Page::Journal;
            }
            if args.iter().any(|a| a == "--no-intro") {
                app.intro_start = None;
            }
            if expand {
                app.show_checks = true;
                app.show_log = true;
                app.show_about = true;
                app.show_install = true;
                // The package section (origin's settings, message table and
                // their offsets) is behind a collapsible too; expand it for
                // layout screenshots.
                app.show_files = true;
            }
            Ok(Box::new(app))
        }),
    )
}

