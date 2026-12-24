// One-button setup: a single PowerShell run (one administrator prompt) that
// puts the signed CAPT driver into the Windows driver store, registers it,
// finds the port the LBP-810 is attached to and creates the queue.
//
// Every step writes a marker line into a log file the window reads, so the
// person never has to catch a console window: the result, the exact Windows
// message and the verdict all stay on screen.
//
// Two mistakes from the first version are gone on purpose:
//   * no edited INF (a changed INF no longer matches the catalog signature,
//     pnputil answers "недопустимые аргументы" and nothing is installed);
//   * no inventing a driver name ("Canon LBP-810" was never registered, so
//     Add-Printer answered "Указанный драйвер не существует").

use std::path::Path;

pub const MARK: &str = "AUTO|";
pub const LOG: &str = "LOG|";

#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// Folder with the unpacked CAPT driver files.
    pub capt_dir: String,
    /// Published model name from the INF, e.g. Canon LBP3010/LBP3018/LBP3050.
    pub model: String,
    /// Queue name to create or repair.
    pub queue: String,
    /// The receiving queue other programs print to.
    pub receiver: String,
    /// The PDF driver Windows already carries.
    pub receiver_driver: String,
    /// A port found in the registry, may be empty.
    pub port_hint: String,
    /// Marker file the window follows.
    pub log: String,
}

pub struct Progress {
    pub key: String,
    pub state: String,
    pub text: String,
}

fn q(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

const TEMPLATE: &str = r#"$ErrorActionPreference = 'Continue'
$log = @@LOG@@
function Mark([string]$k, [string]$s, [string]$t) {
  try { Add-Content -LiteralPath $log -Value ('AUTO|' + $k + '|' + $s + '|' + $t) -Encoding UTF8 } catch {}
}
function Say([string]$t) {
  if ([string]::IsNullOrWhiteSpace($t)) { return }
  try { Add-Content -LiteralPath $log -Value ('LOG|' + $t.Trim()) -Encoding UTF8 } catch {}
}
Set-Content -LiteralPath $log -Value '' -Encoding UTF8
Say 'Установка запущена с правами администратора'
Mark 'admin' 'ok' 'Разрешение администратора получено'

# --- 1. print service -------------------------------------------------------
try {
  $svc = Get-Service -Name Spooler -ErrorAction Stop
  if ($svc.Status -ne 'Running') { Start-Service -Name Spooler -ErrorAction Stop }
  Mark 'spooler' 'ok' 'Служба печати работает'
} catch {
  Mark 'spooler' 'fail' ('Служба печати недоступна: ' + $_.Exception.Message)
}

# --- 1b. firewall ------------------------------------------------------------
# Printing from a phone or another computer needs an inbound rule; without it
# Windows drops the packets and the device never sees the printer.
try {
  $rule = Get-NetFirewallRule -DisplayName 'Necromant IPP' -ErrorAction SilentlyContinue
  if (-not $rule) {
    New-NetFirewallRule -DisplayName 'Necromant IPP' -Direction Inbound -Action Allow `
      -Protocol TCP -LocalPort 6310 -Profile Any -ErrorAction Stop | Out-Null
    New-NetFirewallRule -DisplayName 'Necromant mDNS' -Direction Inbound -Action Allow `
      -Protocol UDP -LocalPort 5353 -Profile Any -ErrorAction Stop | Out-Null
    Mark 'firewall' 'ok' 'Правила брандмауэра для печати по сети добавлены'
  } else {
    Mark 'firewall' 'skip' 'Правила брандмауэра уже есть'
  }
} catch {
  Mark 'firewall' 'fail' ('Правила брандмауэра не добавились: ' + $_.Exception.Message)
}

# --- 2. driver into the Windows driver store --------------------------------
$dir   = @@DIR@@
$inf   = Join-Path $dir 'CNAB8STD.INF'
$model = @@MODEL@@
$qname = @@QUEUE@@
$port  = @@PORT@@

if (-not (Test-Path -LiteralPath $inf)) {
  Mark 'store' 'fail' 'Встроенный драйвер не распаковался — файл CNAB8STD.INF не найден'
} else {
  Mark 'store' 'run' 'Передаём подписанный драйвер в хранилище Windows'
  $out  = (& pnputil.exe /add-driver $inf 2>&1 | Out-String)
  $code = $LASTEXITCODE
  Say $out
  if ($code -eq 0) {
    Mark 'store' 'ok' 'Windows принял драйвер в своё хранилище'
  } elseif ($code -eq 259) {
    Mark 'store' 'ok' 'Драйвер уже был в хранилище Windows'
  } else {
    $last = (($out -split "`r?`n") | Where-Object { $_.Trim() -ne '' } | Select-Object -Last 1)
    Mark 'store' 'fail' ('Хранилище Windows отказало (код ' + $code + '): ' + $last)
  }
}

# --- 3. register the printer driver ----------------------------------------
$driver = Get-PrinterDriver -Name $model -ErrorAction SilentlyContinue
if ($driver) {
  Mark 'driver' 'skip' 'Драйвер уже зарегистрирован в системе'
} else {
  Mark 'driver' 'run' 'Регистрируем драйвер печати'
  $err = ''
  try {
    Add-PrinterDriver -Name $model -InfPath $inf -ErrorAction Stop
  } catch {
    $err = $_.Exception.Message
    Say ('Первый способ: ' + $err)
    try {
      Add-PrinterDriver -Name $model -ErrorAction Stop
    } catch {
      $err = $_.Exception.Message
      Say ('Второй способ: ' + $err)
    }
  }
  $driver = Get-PrinterDriver -Name $model -ErrorAction SilentlyContinue
  if ($driver) {
    Mark 'driver' 'ok' ('Драйвер зарегистрирован: ' + $model)
  } else {
    Mark 'driver' 'fail' ('Не удалось зарегистрировать драйвер: ' + $err)
  }
}

# --- 4. the port Windows assigned the printer ------------------------------
# The port is not something the person chooses: Windows names the socket the
# cable is in (USB001, USB002, ...). Moving the cable creates a second entry
# in the registry and leaves the old one behind, so the port is looked up
# fresh every run, and the queue is pointed at whatever is attached now.
$source = 'из прошлой настройки'
$devicePort = ''
try {
  $ids = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
           Where-Object { $_.InstanceId -like 'USBPRINT*' } |
           ForEach-Object { $_.InstanceId })
  foreach ($iid in $ids) {
    if ($iid -notmatch 'LBP-?(800|810|1120|1210|3200)') { continue }
    $path = 'HKLM:\SYSTEM\CurrentControlSet\Enum\' + $iid
    $pn = (Get-ItemProperty -LiteralPath $path -Name PortName -ErrorAction SilentlyContinue).PortName
    if (-not $pn) {
      $pn = (Get-ItemProperty -LiteralPath ($path + '\Device Parameters') -Name PortName -ErrorAction SilentlyContinue).PortName
    }
    if ($pn) { $devicePort = $pn; break }
  }
} catch { Say ('Живой поиск устройства: ' + $_.Exception.Message) }
if ($devicePort) { $port = $devicePort; $source = 'устройство подключено сейчас' }
if (-not $devicePort) {
  $root = 'HKLM:\SYSTEM\CurrentControlSet\Enum\USBPRINT'
  if (Test-Path -LiteralPath $root) {
    foreach ($dev in Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue) {
      foreach ($inst in Get-ChildItem -LiteralPath $dev.PSPath -ErrorAction SilentlyContinue) {
        $pn = (Get-ItemProperty -LiteralPath (Join-Path $inst.PSPath 'Device Parameters') -Name PortName -ErrorAction SilentlyContinue).PortName
        if (-not $pn) { continue }
        if ($dev.PSChildName -match 'LBP-?(800|810|1120|1210|3200)' -or $inst.PSChildName -match 'LBP-?(800|810|1120|1210|3200)') {
          if (-not $port) { $port = $pn }
        }
      }
    }
  }
}
if (-not $port) {
  $used = @(Get-Printer -ErrorAction SilentlyContinue | ForEach-Object { $_.PortName })
  $free = @(Get-PrinterPort -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -like 'USB*' -and ($used -notcontains $_.Name) } |
            Select-Object -First 1)
  if ($free.Count -gt 0) { $port = $free[0].Name; $source = 'свободный порт USB' }
}
if ($port) {
  Mark 'port' 'ok' ('Порт принтера: ' + $port + ' (' + $source + ') — подойдёт любой USB-порт')
} else {
  Mark 'port' 'skip' 'Принтер не найден по USB — вставьте кабель в любой свободный порт и запустите настройку ещё раз'
}

# --- 5. the queue -----------------------------------------------------------
if ($driver -and $port) {
  $existing = Get-Printer -Name $qname -ErrorAction SilentlyContinue
  if ($existing) {
    if ($existing.DriverName -eq $model -and $existing.PortName -eq $port) {
      Mark 'queue' 'skip' ('Очередь уже настроена правильно: порт ' + $port)
    } else {
      $moved = ($existing.PortName -ne $port)
      try {
        Set-Printer -Name $qname -DriverName $model -PortName $port -ErrorAction Stop
        if ($moved) {
          Mark 'queue' 'ok' ('Принтер в другом USB-порту — очередь перевязана с ' + $existing.PortName + ' на ' + $port)
        } else {
          Mark 'queue' 'ok' ('Очередь исправлена: драйвер ' + $model + ', порт ' + $port)
        }
      } catch {
        Mark 'queue' 'fail' ('Не удалось исправить очередь: ' + $_.Exception.Message)
      }
    }
  } else {
    try {
      Add-Printer -Name $qname -DriverName $model -PortName $port -ErrorAction Stop
      Mark 'queue' 'ok' ('Создана очередь «' + $qname + '» на порту ' + $port)
    } catch {
      Mark 'queue' 'fail' ('Не удалось создать очередь: ' + $_.Exception.Message)
    }
  }
} else {
  Mark 'queue' 'skip' 'Очередь не создана: ждём подключения принтера'
}

# --- 6. the receiver: a queue that hands the page over as a file -----------
# Word (and Chrome, and every PDF viewer) prints through the spooler and a
# printer driver. The driver the LBP-810 has now speaks CAPT 3, which this
# firmware cannot read, and a job that reaches it is gone. So the capsule gives
# programs a queue of its own, «Некромант», whose driver is the PDF writer
# Windows already carries and whose port is a file. The finished page lands on
# disk; the capsule reads that page and prints it over CAPT 1. No spool folder
# of another queue is touched and nothing is paused.
$rxName   = @@RECEIVER@@
$rxDriver = @@RXDRIVER@@
$portDir  = Join-Path $env:ProgramData 'Necromant-LBP810\port'
$portFile = Join-Path $portDir 'job.pdf'
$rxReady  = $false
try {
  New-Item -ItemType Directory -Force -Path $portDir -ErrorAction Stop | Out-Null
  $null = (& icacls.exe $portDir /grant '*S-1-5-32-545:(OI)(CI)M' /T /C 2>&1 | Out-String)
  if ($LASTEXITCODE -eq 0) {
    Mark 'receiver' 'ok' ('Папка приёма готова: ' + $portDir)
  } else {
    Mark 'receiver' 'fail' ('Права на папку приёма не выдались, код ' + $LASTEXITCODE)
  }
} catch {
  Mark 'receiver' 'fail' ('Папка приёма не создалась: ' + $_.Exception.Message)
}

$rxDrv = Get-PrinterDriver -Name $rxDriver -ErrorAction SilentlyContinue
if (-not $rxDrv) {
  $rxDrv = Get-PrinterDriver -ErrorAction SilentlyContinue | Where-Object { $_.Name -like 'Microsoft Print To PDF*' } | Select-Object -First 1
  if ($rxDrv) { $rxDriver = $rxDrv.Name }
}
if (-not $rxDrv) {
  Mark 'receiver' 'fail' 'В Windows нет драйвера «Microsoft Print To PDF» — приём заданий невозможен'
} else {
  Say ('Драйвер приёма: ' + $rxDriver)
  # The port name is a path: the spooler writes the finished PDF there instead
  # of asking "save as".
  $portOk = $false
  $existingPort = Get-PrinterPort -Name $portFile -ErrorAction SilentlyContinue
  if ($existingPort) {
    $portOk = $true
    Mark 'portwrite' 'skip' ('Порт-файл уже есть: ' + $portFile)
  } else {
    try {
      Add-PrinterPort -Name $portFile -ErrorAction Stop
      $portOk = $true
      Mark 'portwrite' 'ok' ('Порт-файл создан: ' + $portFile)
    } catch {
      Mark 'portwrite' 'fail' ('Порт-файл не создался: ' + $_.Exception.Message)
    }
  }
  if (-not $portOk) { $portFile = 'PORTPROMPT:' }
  $existing = Get-Printer -Name $rxName -ErrorAction SilentlyContinue
  try {
    if ($existing) {
      Set-Printer -Name $rxName -DriverName $rxDriver -PortName $portFile -ErrorAction Stop
      Mark 'receiver' 'ok' ('Приёмник «' + $rxName + '»: ' + $rxDriver + ' на ' + $portFile)
    } else {
      Add-Printer -Name $rxName -DriverName $rxDriver -PortName $portFile -ErrorAction Stop
      Mark 'receiver' 'ok' ('Создан приёмник «' + $rxName + '»: ' + $rxDriver + ' на ' + $portFile)
    }
    $rxReady = $true
  } catch {
    Mark 'receiver' 'fail' ('Приёмник не создался: ' + $_.Exception.Message)
  }
}

# A previous version held the LBP-810 queue on pause and moved its spool
# folder. The pause is lifted, so that queue behaves like any other printer and
# cannot keep a job for ever.
try {
  $old = Get-Printer -Name $qname -ErrorAction SilentlyContinue
  if ($old -and $old.PrinterStatus -eq 'Paused') { Resume-Printer -Name $qname -ErrorAction SilentlyContinue }
} catch {}

# The receiver has to be the printer programs fall back on, otherwise Word
# keeps sending pages to the dead queue. A printer the person deliberately made
# default stays default: taking a working printer away is not this script's job.
if ($rxReady) {
  $current = ''
  try {
    $current = (@(Get-CimInstance Win32_Printer -Filter 'Default=TRUE' -ErrorAction SilentlyContinue) |
                Select-Object -First 1).Name
  } catch {}
  if ($current -and $current -ne $qname) {
    Mark 'default' 'skip' ('Принтер по умолчанию оставлен: ' + $current)
  } else {
    try {
      $w = New-Object -ComObject WScript.Network
      $w.SetDefaultPrinter($rxName)
      Mark 'default' 'ok' ('«' + $rxName + '» назначен принтером по умолчанию')
    } catch {
      Mark 'default' 'fail' ('Не удалось назначить приёмник по умолчанию: ' + $_.Exception.Message)
    }
  }
}

# A real test: print one line through the receiver and see whether the page
# appears. This is the only honest way to know that Windows writes the file.
if ($rxReady -and $portFile -ne 'PORTPROMPT:') {
  try {
    if (Test-Path -LiteralPath $portFile) { Remove-Item -LiteralPath $portFile -Force -ErrorAction SilentlyContinue }
    $probe = Join-Path $env:TEMP ('necromant-probe-' + [Guid]::NewGuid().ToString('N') + '.txt')
    Set-Content -LiteralPath $probe -Value 'Necromant receiver test' -Encoding ASCII
    $job = Start-Job -ScriptBlock { param($f, $n) Get-Content -LiteralPath $f | Out-Printer -Name $n } -ArgumentList $probe, $rxName
    $null = Wait-Job $job -Timeout 25
    Remove-Job $job -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
    $found = $false
    for ($i = 0; $i -lt 40; $i++) {
      if (Test-Path -LiteralPath $portFile) {
        $head = ''
        try { $head = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($portFile)[0..3]) } catch {}
        if ($head -eq '%PDF') { $found = $true; break }
      }
      Start-Sleep -Milliseconds 500
    }
    if ($found) {
      Mark 'portwrite' 'ok' 'Проверка приёма: PDF дошёл до папки'
      Remove-Item -LiteralPath $portFile -Force -ErrorAction SilentlyContinue
    } else {
      Mark 'portwrite' 'fail' 'Проверка приёма не дала файла: страница не дошла до папки'
    }
  } catch {
    Mark 'portwrite' 'fail' ('Проверка приёма: ' + $_.Exception.Message)
  }
}
if (-not $rxReady) {
  Mark 'receiver' 'fail' 'Приёмник не настроен — печать из Word и других программ работать не будет'
}

# --- 7. verdict -------------------------------------------------------------
$final = Get-Printer -Name $qname -ErrorAction SilentlyContinue
$rxFinal = Get-Printer -Name $rxName -ErrorAction SilentlyContinue
if ($final -and $rxFinal) {
  Mark 'done' 'ok' ('Готово: «' + $qname + '» — драйвер ' + $final.DriverName + ', порт ' + $final.PortName + '; приём «' + $rxName + '» — ' + $rxFinal.PortName)
} elseif ($rxFinal) {
  Mark 'done' 'ok' ('Приём «' + $rxName + '» готов, но очередь LBP-810 не создана: ' + $qname)
} else {
  $why = @()
  $why += 'приёмник не создан'
  if (-not $final) { $why += 'очередь LBP-810 не создана' }
  if (-not $driver) { $why += 'драйвер не зарегистрирован' }
  if (-not $port) { $why += 'принтер не подключён' }
  Mark 'done' 'fail' ('Не всё готово: ' + ($why -join ', '))
}
"#;

pub fn build_script(i: &Inputs) -> String {
    TEMPLATE
        .replace("@@LOG@@", &q(&i.log))
        .replace("@@DIR@@", &q(&i.capt_dir))
        .replace("@@MODEL@@", &q(&i.model))
        .replace("@@QUEUE@@", &q(&i.queue))
        .replace("@@RECEIVER@@", &q(&i.receiver))
        .replace("@@RXDRIVER@@", &q(&i.receiver_driver))
        .replace("@@PORT@@", &q(&i.port_hint))
}

pub fn write_script(i: &Inputs, dir: &Path) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    let path = dir.join("autosetup.ps1");
    let text = build_script(i);
    // PowerShell 5.1 reads a .ps1 without a BOM as ANSI, which would garble
    // the Russian progress lines. Write UTF-8 with a BOM.
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(text.as_bytes());
    std::fs::write(&path, bytes).map_err(|e| format!("Не удалось записать сценарий: {e}"))?;
    Ok(path)
}

/// Start the prepared script with one UAC prompt. The window reads the log.
pub fn launch(script: &Path) -> Result<(), String> {
    crate::sys::run_elevated_file(script)
}

pub fn parse_line(line: &str) -> Option<Progress> {
    let line = line.trim().trim_start_matches('\u{feff}');
    let body = line.strip_prefix(MARK)?;
    let mut parts = body.splitn(3, '|');
    let key = parts.next()?.trim().to_string();
    let state = parts.next().unwrap_or("").trim().to_string();
    let text = parts.next().unwrap_or("").trim().to_string();
    if key.is_empty() {
        return None;
    }
    Some(Progress { key, state, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> Inputs {
        Inputs {
            capt_dir: "C:\\Users\\me\\AppData\\Local\\Necromant-LBP810\\capt64".into(),
            model: crate::bundle::CAPT_MODEL.into(),
            queue: crate::bundle::QUEUE_NAME.into(),
            receiver: crate::bundle::RECEIVER_NAME.into(),
            receiver_driver: crate::bundle::RECEIVER_DRIVER.into(),
            port_hint: "USB001".into(),
            log: "C:\\Temp\\auto.log".into(),
        }
    }

    #[test]
    fn script_installs_the_signed_driver_without_editing_it() {
        let text = build_script(&inputs());
        assert!(text.contains("pnputil.exe /add-driver $inf"));
        assert!(!text.contains("/install"), "pnputil /install rejects printer INFs");
        assert!(text.contains("Add-PrinterDriver -Name $model -InfPath $inf"));
        assert!(text.contains("Add-Printer -Name $qname"));
        assert!(text.contains("Set-Printer -Name $qname"));
        assert!(!text.contains("LBP810_Bridge"));
        assert!(!text.contains("RunAs"));
    }

    #[test]
    fn marks_the_port_and_the_verdict() {
        let text = build_script(&inputs());
        assert!(text.contains("Mark 'port' 'ok'"));
        assert!(text.contains("Mark 'done'"));
        assert!(text.contains("Enum\\USBPRINT"));
        assert!(text.contains("$qname = 'Canon LBP-810'"));
    }

    #[test]
    fn looks_for_the_printer_on_any_usb_port() {
        let text = build_script(&inputs());
        // The attached device wins over a stale registry entry from an old socket.
        assert!(text.contains("Get-PnpDevice -PresentOnly"));
        assert!(text.contains("Where-Object { $_.InstanceId -like 'USBPRINT*' }"));
        assert!(text.contains("if ($devicePort) { $port = $devicePort"));
        // A moved cable is repaired, not reported as an error.
        assert!(text.contains("Set-Printer -Name $qname"));
        assert!(text.contains("перевязана с "));
        assert!(text.contains("подойдёт любой USB-порт"));
    }

    #[test]
    fn the_setup_builds_a_receiver_queue_on_a_file_port() {
        let text = build_script(&inputs());
        // The page has to be taken before the dead CAPT 3 driver sees it, so
        // the receiver queue writes a PDF into a file the capsule can read.
        assert!(text.contains("Add-PrinterPort -Name $portFile"));
        assert!(text.contains("$portFile = Join-Path $portDir 'job.pdf'"));
        assert!(text.contains("Microsoft Print To PDF"));
        assert!(text.contains("$rxName") && text.contains("'Некромант'"));
        assert!(text.contains("SetDefaultPrinter"));
        // A real page is printed through it and looked for on disk.
        assert!(text.contains("Out-Printer"));
        assert!(text.contains("'%PDF'"));
        assert!(text.contains("'*S-1-5-32-545:(OI)(CI)M'"));
        // The old pause and spool-folder tricks are gone, and a queue the
        // previous version paused is resumed.
        assert!(!text.contains("SpoolDirectory"));
        assert!(!text.contains("Hold($qname, 1)"));
        assert!(text.contains("Resume-Printer"));
    }

    #[test]
    fn parses_progress_markers() {        let p = parse_line("AUTO|driver|ok|Драйвер зарегистрирован").expect("marker");
        assert_eq!(p.key, "driver");
        assert_eq!(p.state, "ok");
        assert_eq!(p.text, "Драйвер зарегистрирован");
        assert!(parse_line("noise").is_none());
        assert!(parse_line("\u{feff}AUTO|admin|ok|Права получены").is_some());
    }

    #[test]
    fn script_is_valid_powershell() {
        let dir = std::env::temp_dir().join("necromant-setup-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = write_script(&inputs(), &dir).expect("script");
        let quoted = path.display().to_string().replace('\'', "''");
        let check = format!(
            "$t=$null;$e=$null;[void][System.Management.Automation.Language.Parser]::ParseFile('{quoted}',[ref]$t,[ref]$e);\
             if ($e.Count -gt 0) {{ $e | ForEach-Object {{ $_.Message }}; exit 2 }} else {{ 'ok' }}"
        );
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &check])
            .output()
            .expect("powershell");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "PowerShell rejected the setup script: {text}");
        assert!(text.contains("ok"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
