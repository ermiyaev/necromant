// What this PC looks like: Windows version, print spooler, printer queues,
// installed print drivers and whether an LBP-810 was ever plugged in.
//
// The `monitor` part is the live half: queue status, print jobs, whatever
// consumable levels the driver is willing to report, and recent messages from
// the Windows print service log.

use std::path::PathBuf;
use winreg::enums::*;
use winreg::RegKey;

#[derive(Clone, Debug, Default)]
pub struct Queue {
    pub name: String,
    pub driver: String,
    pub port: String,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub product: String,
    pub display_version: String,
    pub build: u32,
    pub ubr: u32,
    pub bits: u32,
    pub spooler_start: Option<u32>,
    pub queues: Vec<Queue>,
    pub drivers64: Vec<String>,
    pub drivers32: Vec<String>,
    pub usb_instance: Option<String>,
    pub usb_ports: Vec<String>,
    pub legacy_files: bool,
    pub cap_files: Vec<String>,
    pub package_path: Option<String>,
    pub package_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Live {
    pub spooler: Option<String>,
    pub printers: Vec<String>,
    pub devices: Vec<String>,
    /// Instance paths of the printer devices Windows reports as attached right
    /// now, e.g. USBPRINT\CANONLBP-810AC2D\6&1a2b3c4d&0&USB001. Used to tell a
    /// live USB port from the leftover entry of an old socket.
    pub device_ids: Vec<String>,
    /// The printer's own USB device (VID_04A9 PID_260A) is enumerated and
    /// started. True even when the print side has no driver yet — that is the
    /// difference between "cable not seen" and "Windows has not made a port".
    pub usb_printer: bool,
    pub drivers: Vec<String>,
    pub error: Option<String>,
}

fn hklm(path: &str) -> Option<RegKey> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
        .ok()
}

fn get_str(key: &RegKey, name: &str) -> Option<String> {
    key.get_value::<String, _>(name).ok().filter(|s| !s.is_empty())
}

pub fn snapshot() -> Snapshot {
    let mut s = Snapshot {
        bits: if cfg!(target_pointer_width = "64") { 64 } else { 32 },
        ..Default::default()
    };
    if let Some(win) = hklm("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion") {
        s.product = get_str(&win, "ProductName").unwrap_or_default();
        s.display_version = get_str(&win, "DisplayVersion").unwrap_or_default();
        s.build = win
            .get_value::<String, _>("CurrentBuildNumber")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .or_else(|| win.get_value::<u32, _>("CurrentBuildNumber").ok())
            .unwrap_or(0);
        s.ubr = win.get_value::<u32, _>("UBR").unwrap_or(0);
    }
    if let Some(svc) = hklm("SYSTEM\\CurrentControlSet\\Services\\Spooler") {
        s.spooler_start = svc.get_value::<u32, _>("Start").ok();
    }
    if let Some(printers) = hklm("SYSTEM\\CurrentControlSet\\Control\\Print\\Printers") {
        for name in printers.enum_keys().flatten() {
            if let Ok(k) = printers.open_subkey(&name) {
                s.queues.push(Queue {
                    name: name.clone(),
                    driver: get_str(&k, "Printer Driver").unwrap_or_default(),
                    port: get_str(&k, "Port").unwrap_or_default(),
                });
            }
        }
    }
    let env64 = "SYSTEM\\CurrentControlSet\\Control\\Print\\Environments\\Windows x64\\Drivers\\Version-3";
    let env32 = "SYSTEM\\CurrentControlSet\\Control\\Print\\Environments\\Windows NT x86\\Drivers\\Version-3";
    if let Some(k) = hklm(env64) {
        s.drivers64 = k.enum_keys().flatten().collect();
    }
    if let Some(k) = hklm(env32) {
        s.drivers32 = k.enum_keys().flatten().collect();
    }
    if let Some(usb) = hklm("SYSTEM\\CurrentControlSet\\Enum\\USBPRINT") {
        for id in usb.enum_keys().flatten() {
            if id.to_ascii_uppercase().contains("LBP-810") {
                s.usb_instance = Some(id.clone());
            }
            s.usb_ports.push(id);
        }
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let spool = PathBuf::from(&windir).join("System32\\spool\\drivers");
    for dir in ["x64\\3", "W32X86\\3"] {
        let cap = spool.join(dir).join("CAP1K.DLL");
        if cap.exists() {
            s.legacy_files = true;
        }
        let path = spool.join(dir);
        if let Ok(read) = std::fs::read_dir(&path) {
            for e in read.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.to_ascii_uppercase().starts_with("CAP") {
                    s.cap_files.push(format!("{dir}\\{name}"));
                }
            }
        }
    }
    s
}

pub fn live_check() -> Live {
    let script = r#"
'SPOOLER=' + (Get-Service -Name Spooler).Status
'PRINTERS=' + ((Get-Printer | ForEach-Object { "$($_.Name)|$($_.DriverName)|$($_.PortName)" }) -join ';')
'DEVICES=' + ((Get-PnpDevice -Class Printer -PresentOnly | ForEach-Object { "$($_.FriendlyName)|$($_.Status)|$($_.InstanceId)" }) -join ';')
'DRIVERS=' + ((Get-PrinterDriver | ForEach-Object { "$($_.Name)|$($_.DriverVersion)" }) -join ';')
'USBCABLE=' + [string](@(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
    Where-Object { $_.InstanceId -match 'USB\\VID_04A9&PID_(260A|2617|262B|2636)' }).Count)
"#;
    match crate::sys::run_ps(script, std::time::Duration::from_secs(20)) {
        Ok(text) => {
            let mut live = Live {
                ..Default::default()
            };
            for line in text.lines() {
                let line = line.trim();
                if let Some(v) = line.strip_prefix("SPOOLER=") {
                    live.spooler = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("PRINTERS=") {
                    live.printers = v
                        .split(';')
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect();
                } else if let Some(v) = line.strip_prefix("DEVICES=") {
                    for entry in v.split(';').filter(|s| !s.is_empty()) {
                        let fields: Vec<&str> = entry.split('|').collect();
                        live.devices.push(
                            fields
                                .iter()
                                .take(2)
                                .copied()
                                .collect::<Vec<_>>()
                                .join("|"),
                        );
                        if let Some(id) = fields.get(2).filter(|s| !s.is_empty()) {
                            live.device_ids.push((*id).to_string());
                        }
                    }
                } else if let Some(v) = line.strip_prefix("DRIVERS=") {
                    live.drivers = v
                        .split(';')
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect();
                } else if let Some(v) = line.strip_prefix("USBCABLE=") {
                    live.usb_printer = v.trim().parse::<u32>().unwrap_or(0) > 0;
                }
            }
            live
        }
        Err(e) => Live {
            error: Some(e),
            ..Default::default()
        },
    }
}

pub fn find_package() -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(downloads) = std::env::var("USERPROFILE") {
        let d = PathBuf::from(downloads).join("Downloads");
        if let Ok(read) = std::fs::read_dir(&d) {
            for e in read.flatten() {
                let name = e.file_name().to_string_lossy().to_ascii_uppercase();
                if name.contains("LBP-810") && name.ends_with(".EXE") {
                    candidates.push(e.path());
                }
            }
        }
    }
    for c in [
        "C:\\Users\\user\\Downloads\\LBP-810_R110_V110_Win_x32_RU_7.exe",
        "C:\\Users\\Public\\Downloads\\LBP-810_R110_V110_Win_x32_RU_7.exe",
    ] {
        let p = PathBuf::from(c);
        if p.exists() {
            candidates.push(p);
        }
    }
    candidates
        .into_iter()
        .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .map(|p| p.display().to_string())
}

pub fn os_short(s: &Snapshot) -> String {
    let base = if s.build >= 22000 {
        "Windows 11"
    } else if s.build >= 10240 {
        "Windows 10"
    } else if s.product.is_empty() {
        "Windows"
    } else {
        s.product.as_str()
    };
    if s.display_version.is_empty() {
        base.to_string()
    } else {
        format!("{base} {}", s.display_version)
    }
}

// ---------- live printer monitor ----------

#[derive(Clone, Debug, Default)]
pub struct QueueInfo {
    pub name: String,
    pub driver: String,
    pub port: String,
    pub status: String,
    pub jobs: u32,
    pub offline: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub name: String,
    pub status: String,
    pub total: u32,
    pub done: u32,
    pub submitted: String,
}

impl Job {
    pub fn progress(&self) -> f32 {
        if self.total == 0 {
            if self.status.to_ascii_lowercase().contains("print") {
                0.5
            } else {
                0.0
            }
        } else {
            (self.done as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Consumable {
    pub name: String,
    pub value: String,
    /// 0..100 when the value looks like a percentage.
    pub percent: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Message {
    pub at: String,
    pub level: String,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Monitor {
    pub spooler: Option<String>,
    pub queue_names: Vec<String>,
    pub queue: Option<QueueInfo>,
    pub jobs: Vec<Job>,
    pub devices: Vec<String>,
    pub consumables: Vec<Consumable>,
    pub wmi_state: Option<u32>,
    pub wmi_error: Option<u32>,
    pub wmi_status: Option<String>,
    pub events: Vec<Message>,
    pub error: Option<String>,
    pub at: Option<String>,
    /// The printer's own complaint (jam, cover, no toner), in plain words.
    pub printer_fault: Option<String>,
}

const MON_SCRIPT: &str = r#"
'SPOOLER=' + (Get-Service -Name Spooler).Status
$hint = '__HINT__'
$all = @(Get-Printer -ErrorAction SilentlyContinue)
$q = $null
if ($hint -ne '') { $q = $all | Where-Object { $_.Name -eq $hint } | Select-Object -First 1 }
if (-not $q) { $q = $all | Where-Object { $_.Name -match 'LBP-810' } | Select-Object -First 1 }
'QUEUES=' + ((@($all | ForEach-Object { $_.Name })) -join ';')
if ($q) {
  'QUEUE=' + $q.Name + '|' + $q.DriverName + '|' + $q.PortName + '|' + $q.PrinterStatus + '|' + $q.JobCount + '|' + $q.WorkOffline
  $jobs = @(Get-PrintJob -PrinterName $q.Name -ErrorAction SilentlyContinue)
  foreach ($j in $jobs) {
    $when = ''
    try { $when = $j.SubmittedTime.ToString('HH:mm') } catch {}
    'JOB=' + $j.DocumentName + '|' + $j.JobStatus + '|' + $j.TotalPages + '|' + $j.PagesPrinted + '|' + $when
  }
  $props = @(Get-PrinterProperty -PrinterName $q.Name -ErrorAction SilentlyContinue)
  foreach ($p in $props) {
    if ($p.PropertyName -match 'Toner|Ink|Cartridge|Consum|Life|Level|Drum') {
      'PROP=' + $p.PropertyName + '|' + $p.Value
    }
  }
  $safe = $q.Name.Replace("'", "''")
  $w = Get-CimInstance Win32_Printer -Filter ("Name='" + $safe + "'") -ErrorAction SilentlyContinue
  if ($w) { 'WMI=' + $w.PrinterState + '|' + $w.DetectedErrorState + '|' + $w.Status + '|' + $w.ExtendedPrinterStatus }
}
'DEVICES=' + ((Get-PnpDevice -Class Printer -PresentOnly -ErrorAction SilentlyContinue | ForEach-Object { $_.FriendlyName + '|' + $_.Status }) -join ';')
try {
  $ev = Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-PrintService/Admin'; StartTime=(Get-Date).AddHours(-72)} -MaxEvents 8 -ErrorAction Stop
  foreach ($e in $ev) {
    $m = ($e.Message -split "`r?`n")[0]
    'EVENT=' + $e.TimeCreated.ToString('dd.MM HH:mm') + '|' + $e.LevelDisplayName + '|' + $m
  }
} catch {}
"#;

fn stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{:02}:{:02}:{:02}", (now / 3600) % 24, (now / 60) % 60, now % 60)
}

/// One poll of the printer: queue state, active jobs, consumables and the
/// latest messages the print service wrote to its own log.
pub fn monitor(queue_hint: &str) -> Monitor {
    let fault = crate::capt::current_fault();
    let hint = queue_hint.replace('\'', "''");
    let script = MON_SCRIPT.replace("__HINT__", &hint);
    match crate::sys::run_ps(&script, std::time::Duration::from_secs(25)) {
        Ok(text) => {
            let mut m = parse_monitor(&text);
            m.printer_fault = fault;
            m
        }
        Err(e) => Monitor {
            error: Some(e),
            at: Some(stamp()),
            printer_fault: fault,
            ..Default::default()
        },
    }
}

fn parse_monitor(text: &str) -> Monitor {
    let mut m = Monitor {
        at: Some(stamp()),
        ..Default::default()
    };
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(v) = line.strip_prefix("SPOOLER=") {
            m.spooler = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("QUEUES=") {
            m.queue_names = v
                .split(';')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        } else if let Some(v) = line.strip_prefix("QUEUE=") {
            let p: Vec<&str> = v.split('|').collect();
            let get = |i: usize| p.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
            m.queue = Some(QueueInfo {
                name: get(0),
                driver: get(1),
                port: get(2),
                status: get(3),
                jobs: get(4).parse::<u32>().unwrap_or(0),
                offline: get(5).eq_ignore_ascii_case("true"),
            });
        } else if let Some(v) = line.strip_prefix("JOB=") {
            let p: Vec<&str> = v.splitn(5, '|').collect();
            let get = |i: usize| p.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
            m.jobs.push(Job {
                name: get(0),
                status: get(1),
                total: get(2).parse::<u32>().unwrap_or(0),
                done: get(3).parse::<u32>().unwrap_or(0),
                submitted: get(4),
            });
        } else if let Some(v) = line.strip_prefix("PROP=") {
            let p: Vec<&str> = v.splitn(2, '|').collect();
            let name = p.first().map(|s| s.trim().to_string()).unwrap_or_default();
            let value = p.get(1).map(|s| s.trim().to_string()).unwrap_or_default();
            if !name.is_empty() {
                let percent = value
                    .trim_end_matches('%')
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n <= 100);
                m.consumables.push(Consumable {
                    name,
                    value,
                    percent,
                });
            }
        } else if let Some(v) = line.strip_prefix("WMI=") {
            let p: Vec<&str> = v.splitn(4, '|').collect();
            let get = |i: usize| p.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
            m.wmi_state = get(0).parse().ok();
            m.wmi_error = get(1).parse().ok();
            let status = get(2);
            if !status.is_empty() && status != "Unknown" {
                m.wmi_status = Some(status);
            }
        } else if let Some(v) = line.strip_prefix("DEVICES=") {
            m.devices = v
                .split(';')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        } else if let Some(v) = line.strip_prefix("EVENT=") {
            let p: Vec<&str> = v.splitn(3, '|').collect();
            let get = |i: usize| p.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
            let text = get(2);
            if !text.is_empty() {
                m.events.push(Message {
                    at: get(0),
                    level: get(1),
                    text,
                });
            }
        }
    }
    m
}

impl Monitor {
    pub fn active_jobs(&self) -> usize {
        self.jobs.len()
    }

    pub fn toner(&self) -> Option<&Consumable> {
        self.consumables
            .iter()
            .find(|c| c.percent.is_some())
            .or_else(|| self.consumables.first())
    }

    pub fn printer_online(&self) -> bool {
        let Some(q) = &self.queue else { return false };
        !q.offline
    }

    /// Human sentences about what the printer is doing right now. These are
    /// observations from Windows, not guesses about the hardware.
    pub fn messages(&self) -> Vec<Message> {
        let mut out = Vec::new();
        if let Some(err) = &self.error {
            out.push(Message {
                at: self.at.clone().unwrap_or_default(),
                level: "Ошибка".into(),
                text: err.clone(),
            });
        }
        let Some(q) = &self.queue else {
            out.push(Message {
                at: self.at.clone().unwrap_or_default(),
                level: "Внимание".into(),
                text: "Очередь печати не создана — задание отправить некуда.".into(),
            });
            return out;
        };
        let status = q.status.to_ascii_lowercase();
        let at = self.at.clone().unwrap_or_default();
        if q.offline || status.contains("offline") || status.contains("офлайн") {
            out.push(Message {
                at: at.clone(),
                level: "Ошибка".into(),
                text: "Принтер не в сети: Windows не видит его подключённым.".into(),
            });
        } else if status.contains("error") || status.contains("ошиб") {
            out.push(Message {
                at: at.clone(),
                level: "Ошибка".into(),
                text: format!("Windows сообщает об ошибке очереди «{}».", q.name),
            });
        } else if !status.is_empty() {
            out.push(Message {
                at: at.clone(),
                level: "Норма".into(),
                text: format!("Очередь «{}»: состояние «{}».", q.name, q.status),
            });
        }
        if !self.jobs.is_empty() {
            let job = &self.jobs[0];
            let progress = if job.total > 0 {
                format!(" {}/{} стр.", job.done, job.total)
            } else {
                String::new()
            };
            out.push(Message {
                at: at.clone(),
                level: "Печать".into(),
                text: format!("Задание «{}» — {}{}.", job.name, job.status, progress),
            });
        }
        if let Some(err) = self.wmi_error {
            if let Some(text) = error_state_text(err) {
                out.push(Message {
                    at: at.clone(),
                    level: if err >= 20 { "Ошибка" } else { "Внимание" }.into(),
                    text: text.to_string(),
                });
            }
        }
        if let Some(c) = self.consumables.iter().find(|c| c.percent.map(|p| p < 20).unwrap_or(false)) {
            out.push(Message {
                at: at.clone(),
                level: "Внимание".into(),
                text: format!("{}: {} — пора заменить картридж.", c.name, c.value),
            });
        }
        if self.consumables.is_empty() {
            out.push(Message {
                at,
                level: "Нет данных".into(),
                text: "Драйвер не передаёт уровень тонера: у этой модели нет электронного датчика, остаток виден только по отпечаткам.".into(),
            });
        }
        for e in &self.events {
            out.push(Message {
                at: e.at.clone(),
                level: e.level.clone(),
                text: format!("Служба печати: {}", e.text),
            });
        }
        out
    }
}

pub fn error_state_text(code: u32) -> Option<&'static str> {
    match code {
        3 => Some("Принтер свободен и готов к печати."),
        4 => Some("Принтер печатает задание."),
        5 => Some("Принтер прогревается."),
        6 => Some("Печать остановлена."),
        7 => Some("Принтер отключён от компьютера."),
        8 => Some("Очередь приостановлена."),
        9 => Some("Принтер сообщил об ошибке."),
        10 => Some("Принтер занят."),
        11 => Some("Принтер недоступен."),
        12 => Some("Задание ждёт отправки."),
        13 => Some("Идёт обработка задания."),
        16 => Some("Задание удаляется из очереди."),
        18 => Some("Нужна подача бумаги вручную."),
        19 => Some("Проблема с бумагой."),
        20 => Some("Нет доступа к принтеру."),
        21 => Some("Нужно вмешательство: проверьте крышку, бумагу и картридж."),
        22 => Some("Закончилась бумага."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_monitor_snapshot() {
        let text = "SPOOLER=Running\n\
QUEUES=Canon LBP-810;Microsoft Print to PDF\n\
QUEUE=Canon LBP-810|Canon LBP-810|USB001|Normal|2|False\n\
JOB=Пробная страница|Printing|3|1|12:04\n\
PROP=Toner Level|15%\n\
WMI=0|4|OK|\n\
DEVICES=Canon LBP-810|OK\n\
EVENT=10.11 12:00|Информация|Document 4 printed\n";
        let m = parse_monitor(text);
        let q = m.queue.as_ref().expect("queue");
        assert_eq!(q.name, "Canon LBP-810");
        assert_eq!(q.jobs, 2);
        assert_eq!(m.jobs.len(), 1);
        assert_eq!(m.jobs[0].progress(), 1.0 / 3.0);
        assert_eq!(m.consumables[0].percent, Some(15));
        assert!(m.printer_online());
        let messages = m.messages();
        assert!(messages.iter().any(|x| x.text.contains("15%")));
    }
}
