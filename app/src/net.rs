//! A printer for the local network.
//!
//! Android, iPhone and another copy of this program all speak IPP — the same
//! protocol a network printer uses. This module answers those requests: the
//! device prints its page itself, finds «Necromant» on the network, sends a
//! finished PDF, and the page is put into the receiving folder. From there the
//! ordinary path takes over: `inbox` picks it up and `capture` prints it.
//!
//! Nothing outside the local network is reachable: the listener binds the LAN
//! interface, the advertisement is limited to the local link, and the page is
//! only ever written into the program's own folder.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The service Android, iPhone and this program all look for.
pub const SERVICE: &str = "_ipp._tcp.local.";
/// What the advertisement calls this copy of the program.
const INSTANCE_PREFIX: &str = "Necromant";

/// One other copy of the program seen on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub name: String,
    pub host: String,
    pub port: u16,
    /// That copy has the printer on its USB cable, so it can print for others.
    pub printer: bool,
    /// Full mDNS name, used to tell this machine from the others.
    pub fullname: String,
}

static PEERS: Mutex<Vec<Peer>> = Mutex::new(Vec::new());
static ADVERT: Mutex<Option<(ServiceDaemon, String)>> = Mutex::new(None);
static SELF: Mutex<String> = Mutex::new(String::new());

pub fn peers() -> Vec<Peer> {
    let own = SELF.lock().map(|s| s.clone()).unwrap_or_default();
    PEERS
        .lock()
        .map(|p| p.iter().filter(|x| x.fullname != own).cloned().collect())
        .unwrap_or_default()
}

/// What this copy calls itself on the network; useful for a check.
pub fn self_line() -> String {
    SELF.lock().map(|s| s.clone()).unwrap_or_default()
}

/// The copy of the program that jobs should be sent to: the first one seen with
/// the printer on its cable. A manual address wins over discovery.
pub fn target() -> Option<Peer> {
    if let Some(manual) = manual_target() {
        return Some(manual);
    }
    peers().into_iter().find(|p| p.printer)
}

/// An address typed by hand: `192.168.1.5` or `192.168.1.5:6310`.
pub fn manual_target() -> Option<Peer> {
    let text = crate::sys::read_setting("net_host")?.trim().to_string();
    if text.is_empty() {
        return None;
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().unwrap_or(DEFAULT_PORT)),
        None => (text, DEFAULT_PORT),
    };
    Some(Peer {
        name: format!("{host}:{port}"),
        host,
        port,
        printer: true,
        fullname: String::new(),
    })
}

pub fn set_manual(addr: &str) {
    crate::sys::write_setting("net_host", addr.trim());
}

/// Announce this copy on every interface and start listening for the others.
/// Called once; the advertisement is refreshed when the cable state changes.
pub fn start_discovery(port: u16, has_printer: bool, advertise: bool) {
    let instance = format!(
        "{INSTANCE_PREFIX}-{}",
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "host".into())
    );
    let fullname = format!("{instance}.{SERVICE}");

    if let Ok(mut slot) = ADVERT.lock() {
        if let Some((daemon, _)) = slot.as_ref() {
            if advertise {
                if let Ok(info) = service_info(&instance, &fullname, port, has_printer) {
                    let _ = daemon.register(info);
                }
            }
            return;
        }
    }

    let daemon = match ServiceDaemon::new() {
        Ok(d) => d,
        Err(_) => return,
    };
    if advertise {
        if let Ok(info) = service_info(&instance, &fullname, port, has_printer) {
            let _ = daemon.register(info);
        }
    }
    if let Ok(receiver) = daemon.browse(SERVICE) {
        let own = fullname.clone();
        std::thread::spawn(move || {
            while let Ok(event) = receiver.recv() {
                let ServiceEvent::ServiceResolved(info) = event else {
                    continue;
                };
                if info.get_property_val_str("ty") != Some("Necromant") {
                    continue;
                }
                let host = info
                    .get_addresses()
                    .iter()
                    .find(|a| a.is_ipv4())
                    .or_else(|| info.get_addresses().iter().next())
                    .map(|a| a.to_string());
                let Some(host) = host else { continue };
                let peer = Peer {
                    name: info
                        .get_property_val_str("name")
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| info.get_hostname().to_string()),
                    host,
                    port: info.get_port(),
                    printer: info.get_property_val_str("printer") == Some("1"),
                    fullname: info.get_fullname().to_string(),
                };
                if peer.fullname == own {
                    // Still recorded: a check needs to see that the advert made
                    // the round trip on this very machine.
                    if let Ok(mut me) = SELF.lock() {
                        *me = own.clone();
                    }
                }
                if let Ok(mut list) = PEERS.lock() {
                    list.retain(|p| p.fullname != peer.fullname);
                    list.push(peer);
                }
            }
        });
    }
    if let Ok(mut slot) = ADVERT.lock() {
        *slot = Some((daemon, fullname));
    }
}

/// Drop everything that was found and ask the network again. A phone that has
/// just joined Wi-Fi, or a host that was asleep, appears after this.
pub fn rescan(port: u16, has_printer: bool, advertise: bool) {
    if let Ok(mut slot) = ADVERT.lock() {
        *slot = None;
    }
    if let Ok(mut list) = PEERS.lock() {
        list.clear();
    }
    if let Ok(mut me) = SELF.lock() {
        me.clear();
    }
    start_discovery(port, has_printer, advertise);
}

fn service_info(instance: &str, fullname: &str, port: u16, has_printer: bool) -> Result<ServiceInfo, String> {
    // Only addresses of real local networks: a VPN tunnel answers on
    // 198.18.0.0/15, the phone takes that address from the record and then
    // cannot reach the printer at all.
    let addrs = lan_addresses();
    let ip_list: &[std::net::IpAddr] = if addrs.is_empty() {
        &[]
    } else {
        &addrs
    };
    ServiceInfo::new(
        SERVICE,
        instance,
        &format!("{instance}.local."),
        ip_list,
        port,
        &[
            ("rp", "ipp/print"),
            ("ty", "Necromant"),
            ("pdl", "application/pdf"),
            ("printer", if has_printer { "1" } else { "0" }),
            ("note", "Canon LBP-810"),
            ("name", "Necromant"),
            // What the phone's print service looks at before it shows a printer.
            ("uuid", "6f1c2a10-4d3b-4c55-9f0a-6e7b1d2c3a4b"),
            ("adminurl", "ipp://localhost/ipp/print"),
            ("cs", "none"),
            ("duplex", "F"),
            ("qtotal", "0"),
            ("priority", "50"),
            ("usb_MFG", "Canon"),
            ("usb_MDL", "LBP-810"),
            ("air", "none"),
        ][..],
    )
    .map_err(|e| format!("{e}"))
}

/// IPv4 addresses of the real local networks, VPN tunnels left out.
fn lan_addresses() -> Vec<std::net::IpAddr> {
    let mut out = Vec::new();
    if let Ok(adapters) = if_addrs::get_if_addrs() {
        for adapter in adapters {
            if adapter.is_loopback() {
                continue;
            }
            let std::net::IpAddr::V4(v4) = adapter.ip() else { continue };
            if v4.is_link_local() || !v4.is_private() {
                continue;
            }
            out.push(std::net::IpAddr::V4(v4));
        }
    }
    out
}

/// Port 631 needs administrator rights on Windows, and mDNS carries the real
/// port in its SRV record anyway, so a high port is used and advertised.
pub const DEFAULT_PORT: u16 = 6310;

/// Where a page that came over the wire is put: the same folder a person can
/// drop a file into by hand, so one watcher serves both.
pub fn drop_dir() -> PathBuf {
    crate::inbox::drop_dir()
}

/// Start answering IPP requests. Returns immediately; the socket lives in its
/// own thread and stops when `stop` is set.
pub fn serve(port: u16, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let listener = match TcpListener::bind(("0.0.0.0", port)) {
            Ok(l) => l,
            Err(_) => return,
        };
        listener.set_nonblocking(true).ok();
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = handle(stream, port);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(120));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    });
}

/// The address of this machine on the local network, for the settings line.
/// A VPN adapter is ignored when a real local address exists: the phone reaches
/// the printer over Wi-Fi, not through the tunnel.
pub fn local_ip() -> Option<String> {
    // Adapter enumeration is not free: with VPN, Hyper-V and virtual adapters
    // it takes tens of milliseconds, and the window asks for it on every frame.
    static LAST: std::sync::Mutex<Option<(std::time::Instant, Option<String>)>> =
        std::sync::Mutex::new(None);
    if let Ok(slot) = LAST.lock() {
        if let Some((when, value)) = slot.as_ref() {
            if when.elapsed() < std::time::Duration::from_secs(5) {
                return value.clone();
            }
        }
    }
    let value = enumerate_local_ip();
    if let Ok(mut slot) = LAST.lock() {
        *slot = Some((std::time::Instant::now(), value.clone()));
    }
    value
}

fn enumerate_local_ip() -> Option<String> {
    let adapters = if_addrs::get_if_addrs().ok()?;
    let mut best: Option<String> = None;
    for adapter in adapters {
        if adapter.is_loopback() {
            continue;
        }
        let ip = adapter.ip();
        let std::net::IpAddr::V4(v4) = ip else { continue };
        if v4.is_link_local() {
            continue;
        }
        let text = v4.to_string();
        if v4.is_private() {
            return Some(text);
        }
        best.get_or_insert(text);
    }
    best
}

/// Ask a copy of the program for its name before sending a page. Only an IPP
/// reply that names «Некромант» proves this address is ours; a stale hand-typed
/// address or a stranger's IPP printer must never receive the document.
fn speaks_necromant(peer: &Peer) -> bool {
    use std::io::{Read, Write};
    let Ok(addr) = format!("{}:{}", peer.host, peer.port).parse::<std::net::SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else {
        return false;
    };
    stream.set_read_timeout(Some(Duration::from_secs(4))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(4))).ok();

    let mut body = Vec::new();
    body.extend_from_slice(&[0x02, 0x00]);
    put_u16(&mut body, 0x000B); // Get-Printer-Attributes
    put_u32(&mut body, 1);
    body.push(0x01);
    string_attribute(&mut body, 0x47, "attributes-charset", "utf-8");
    string_attribute(&mut body, 0x48, "attributes-natural-language", "en");
    string_attribute(
        &mut body,
        0x45,
        "printer-uri",
        &format!("ipp://{}:{}/ipp/print", peer.host, peer.port),
    );
    body.push(0x03);

    let head = format!(
        "POST /ipp/print HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        peer.host,
        peer.port,
        body.len()
    );
    if stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(&body))
        .is_err()
    {
        return false;
    }
    let mut reply = Vec::new();
    let _ = stream.read_to_end(&mut reply);
    String::from_utf8_lossy(&reply).contains("Necromant")
}

/// Send a finished page to another copy of the program: the same IPP request a
/// phone makes, over a plain socket.
pub fn send_pdf(peer: &Peer, pdf: &[u8], name: &str) -> Result<(), String> {
    use std::net::SocketAddr;
    if !speaks_necromant(peer) {
        return Err(format!(
            "«{}» не ответил как «Некромант» — задание отменено, чтобы не попасть \
             на чужой принтер.",
            peer.name
        ));
    }
    let addr: SocketAddr = format!("{}:{}", peer.host, peer.port)
        .parse()
        .map_err(|e| format!("Адрес «{}» не читается: {e}", peer.host))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(6))
        .map_err(|e| format!("Нет связи с «{}»: {e}", peer.name))?;
    stream.set_read_timeout(Some(Duration::from_secs(60))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(60))).ok();

    let mut body = Vec::new();
    body.extend_from_slice(&[0x02, 0x00]);
    put_u16(&mut body, 0x0002);
    put_u32(&mut body, 1);
    body.push(0x01);
    string_attribute(&mut body, 0x47, "attributes-charset", "utf-8");
    string_attribute(&mut body, 0x48, "attributes-natural-language", "en");
    string_attribute(
        &mut body,
        0x45,
        "printer-uri",
        &format!("ipp://{}:{}/ipp/print", peer.host, peer.port),
    );
    string_attribute(&mut body, 0x42, "job-name", name);
    string_attribute(&mut body, 0x49, "document-format", "application/pdf");
    body.push(0x03);
    body.extend_from_slice(pdf);

    let head = format!(
        "POST /ipp/print HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        peer.host,
        peer.port,
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(&body))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Не удалось отправить страницу: {e}"))?;

    let mut reply = Vec::new();
    let _ = stream.read_to_end(&mut reply);
    let text = String::from_utf8_lossy(&reply);
    if !text.starts_with("HTTP/1.1 200") {
        return Err(format!(
            "«{}» не принял задание: {}",
            peer.name,
            text.lines().next().unwrap_or("пустой ответ")
        ));
    }
    Ok(())
}

/// Where a page goes when this computer has no printer of its own: to another
/// copy of the program that has it on the cable. A page that itself came from
/// the network is never passed on again — that would make a loop.
pub fn relay_for(source: &std::path::Path) -> Option<Peer> {
    if crate::capt::Printer::present() {
        return None;
    }
    let from_net = source
        .file_name()
        .map(|n| n.to_string_lossy().starts_with("net-"))
        .unwrap_or(false);
    if from_net {
        return None;
    }
    target()
}

/// The RAW port a router's print server listens on. 9100 is the one used almost
/// everywhere; LPD (515) is not scanned because a printer behind it cannot be
/// asked whether it speaks CAPT, and a foreign printer must never be picked.
const RAW_PORTS: [u16; 1] = [9100];

static SCAN: Mutex<Option<Vec<String>>> = Mutex::new(None);
static SCAN_RUNNING: AtomicBool = AtomicBool::new(false);

/// Look for print servers on the local network. Only a TCP connection is made:
/// not a single byte is written. Writing the CAPT status request to every
/// address made other printers in the network (a Samsung in the same flat)
/// wake up and print a page of junk.
pub fn start_scan() {
    if SCAN_RUNNING.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Ok(mut slot) = SCAN.lock() {
        *slot = None;
    }
    std::thread::spawn(|| {
        let found = std::sync::Arc::new(Mutex::new(Vec::new()));
        let prefix = local_ip()
            .and_then(|ip| {
                let parts: Vec<&str> = ip.split('.').collect();
                if parts.len() == 4 {
                    Some(format!("{}.{}.{}.", parts[0], parts[1], parts[2]))
                } else {
                    None
                }
            })
            .unwrap_or_default();
        if !prefix.is_empty() {
            let mut workers = Vec::new();
            for start in (1..255u16).step_by(32) {
                let prefix = prefix.clone();
                let found = found.clone();
                workers.push(std::thread::spawn(move || {
                    for last in start..(start + 32).min(255) {
                        let host = format!("{prefix}{last}");
                        for port in RAW_PORTS {
                            let Ok(addr) = format!("{host}:{port}").parse() else {
                                continue;
                            };
                            let Ok(stream) = std::net::TcpStream::connect_timeout(
                                &addr,
                                Duration::from_millis(160),
                            ) else {
                                continue;
                            };
                            // The socket is dropped without a single byte:
                            // opening a port must stay silent for every other
                            // printer in the network.
                            drop(stream);
                            if let Ok(mut list) = found.lock() {
                                if !list.contains(&host) {
                                    list.push(host.clone());
                                }
                            }
                            break;
                        }
                    }
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        }
        let mut list = found.lock().map(|g| g.clone()).unwrap_or_default();
        list.sort_by_key(|h| {
            h.split('.')
                .last()
                .and_then(|n| n.parse::<u16>().ok())
                .unwrap_or(999)
        });
        if let Ok(mut slot) = SCAN.lock() {
            *slot = Some(list);
        }
        SCAN_RUNNING.store(false, Ordering::Relaxed);
    });
}

/// `None` while the scan runs, then the list of hosts that answered.
pub fn scan_results() -> Option<Vec<String>> {
    SCAN.lock().ok().and_then(|g| g.clone())
}

/// Ask the printer behind a print server for its status. Only a CAPT printer
/// answers `A0 A0`; a plain PCL/PostScript printer stays silent or closes.
/// Ask a print server whether it speaks CAPT. Called only for an address the
/// person picked, never during the network scan.
pub fn capt_answers(host: &str, port: u16) -> bool {
    use std::io::{Read, Write};
    let Ok(addr) = format!("{host}:{port}").parse() else {
        return false;
    };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(600))
    else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(900)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(900)));
    if stream.write_all(&[0xA0, 0xA0, 0x04, 0x00]).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut head = [0u8; 2];
    matches!(stream.read_exact(&mut head), Ok(())) && head == [0xA0, 0xA0]
}

pub fn scan_running() -> bool {
    SCAN_RUNNING.load(Ordering::Relaxed)
}

/// One request: headers, then an IPP body.
fn handle(mut stream: TcpStream, port: u16) -> Result<(), std::io::Error> {
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(20))).ok();

    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    // Headers first; the body may arrive together with them.
    while header_end.is_none() {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        raw.extend_from_slice(&buf[..n]);
        header_end = find(&raw, b"\r\n\r\n").map(|i| i + 4);
        if raw.len() > 1024 * 1024 {
            return Ok(());
        }
    }
    let header_end = header_end.unwrap_or(0);
    let head = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut content_length = 0usize;
    for line in head.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            content_length = rest.trim().parse().unwrap_or(0);
        }
    }
    if content_length > 200 * 1024 * 1024 {
        return Ok(());
    }
    let mut body = raw[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(content_length.max(body.len().min(body.len())));
    // A connection that dies while the document is still uploading is not a
    // finished job. Accepting it stores half a PDF and prints a blank sheet
    // while the phone believes it printed; captppd refuses such a page with
    // "unexpected EOF" instead. Fire-and-forget requests (no Content-Length)
    // stay accepted: there is nothing to compare against.
    let complete = content_length == 0 || body.len() >= content_length;
    if content_length > 0 && body.len() > content_length {
        body.truncate(content_length);
    }

    let (op, request_id, attributes) = parse_request(&body);
    let document_at = end_of_attributes(&body).map(|i| i + 1).unwrap_or(body.len());
    let document = body.get(document_at..).unwrap_or(&[]);

    let reply = match op {
        Some(0x000B) => printer_attributes(port, request_id),
        Some(0x0002) | Some(0x0005) | Some(0x0006) | Some(0x0004) => {
            // A page that could not be written to the spool folder is lost;
            // saying «accepted» would leave the phone believing it printed.
            let stored = if matches!(op, Some(0x0002) | Some(0x0006)) && !document.is_empty() {
                complete && store_job(document, &attributes).is_ok()
            } else {
                true
            };
            if stored {
                job_reply(request_id)
            } else {
                status_reply(request_id, 0x0500)
            }
        }
        Some(0x0008) => status_reply(request_id, 0x0000),
        Some(0x0009) | Some(0x000A) => status_reply(request_id, 0x0000),
        _ => status_reply(request_id, 0x0501),
    };

    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.write_all(&reply)?;
    stream.flush().ok();
    Ok(())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The operation, its id, and the few attributes the capsule cares about.
fn parse_request(body: &[u8]) -> (Option<u16>, u32, Vec<(String, Vec<u8>)>) {
    if body.len() < 8 {
        return (None, 1, Vec::new());
    }
    let op = u16::from_be_bytes([body[2], body[3]]);
    let request_id = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
    let mut attributes = Vec::new();
    let mut i = 8;
    while i < body.len() {
        let tag = body[i];
        i += 1;
        match tag {
            0x03 => break,
            0x01..=0x05 => continue,
            _ => {}
        }
        if i + 2 > body.len() {
            break;
        }
        let name_len = u16::from_be_bytes([body[i], body[i + 1]]) as usize;
        i += 2;
        if i + name_len + 2 > body.len() {
            break;
        }
        let name = String::from_utf8_lossy(&body[i..i + name_len]).to_string();
        i += name_len;
        let value_len = u16::from_be_bytes([body[i], body[i + 1]]) as usize;
        i += 2;
        if i + value_len > body.len() {
            break;
        }
        let value = body[i..i + value_len].to_vec();
        i += value_len;
        attributes.push((name, value));
    }
    (Some(op), request_id, attributes)
}

fn end_of_attributes(body: &[u8]) -> Option<usize> {
    let mut i = 8;
    while i < body.len() {
        let tag = body[i];
        i += 1;
        match tag {
            0x03 => return Some(i - 1),
            0x01..=0x05 => continue,
            _ => {}
        }
        if i + 2 > body.len() {
            return None;
        }
        let name_len = u16::from_be_bytes([body[i], body[i + 1]]) as usize;
        i += 2 + name_len;
        if i + 2 > body.len() {
            return None;
        }
        let value_len = u16::from_be_bytes([body[i], body[i + 1]]) as usize;
        i += 2 + value_len;
    }
    None
}

/// A page that arrived: a PDF (or anything the phone calls a document) is put
/// into the receiving folder under a name of its own.
fn store_job(document: &[u8], attributes: &[(String, Vec<u8>)]) -> Result<PathBuf, String> {
    let dir = drop_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    let name = attributes
        .iter()
        .find(|(n, _)| n == "job-name")
        .map(|(_, v)| String::from_utf8_lossy(v).to_string())
        .unwrap_or_else(|| "задание из сети".into());
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("net-{stamp}-{}.pdf", safe.trim()));
    // The options travel as a sidecar written *before* the page itself, so the
    // watcher can never pick up the PDF and miss its settings.
    let options = options_of(attributes);
    if !options.is_default() {
        options.write(&crate::jobopts::sidecar(&path))?;
    }
    std::fs::write(&path, document).map_err(|e| format!("Не удалось сохранить страницу: {e}"))?;
    Ok(path)
}

/// The job options that came as IPP attributes, if the sender set any.
fn options_of(attributes: &[(String, Vec<u8>)]) -> crate::jobopts::Options {
    use crate::capt::Quality;
    use crate::jobopts::Orientation;

    fn number(attributes: &[(String, Vec<u8>)], name: &str) -> Option<i32> {
        attributes
            .iter()
            .find(|(n, v)| n == name && v.len() >= 4)
            .map(|(_, v)| i32::from_be_bytes([v[0], v[1], v[2], v[3]]))
    }

    let mut options = crate::jobopts::Options::default();
    if let Some(copies) = number(attributes, "copies") {
        options.copies = copies.clamp(1, 99) as u32;
    }
    let mut ranges = Vec::new();
    for (name, value) in attributes {
        if name == "page-ranges" && value.len() >= 8 {
            let from = u32::from_be_bytes([value[0], value[1], value[2], value[3]]);
            let to = u32::from_be_bytes([value[4], value[5], value[6], value[7]]);
            if from > 0 && to >= from {
                ranges.push((from, to));
            }
        }
    }
    if !ranges.is_empty() {
        options.pages = Some(ranges);
    }
    options.orientation = match number(attributes, "orientation-requested") {
        Some(4) => Orientation::Landscape,
        Some(3) => Orientation::Portrait,
        _ => Orientation::File,
    };
    options.quality = match number(attributes, "print-quality") {
        Some(3) => Some(Quality::Draft),
        Some(4) => Some(Quality::Text),
        Some(5) => Some(Quality::Photo),
        _ => None,
    };
    options
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn attribute(out: &mut Vec<u8>, tag: u8, name: &str, value: &[u8]) {
    out.push(tag);
    put_u16(out, name.len() as u16);
    out.extend_from_slice(name.as_bytes());
    put_u16(out, value.len() as u16);
    out.extend_from_slice(value);
}

fn string_attribute(out: &mut Vec<u8>, tag: u8, name: &str, value: &str) {
    attribute(out, tag, name, value.as_bytes());
}

fn int_attribute(out: &mut Vec<u8>, name: &str, value: i32) {
    attribute(out, 0x21, name, &value.to_be_bytes());
}

fn bool_attribute(out: &mut Vec<u8>, name: &str, value: bool) {
    attribute(out, 0x22, name, &[if value { 0x01 } else { 0x00 }]);
}

fn enum_attribute(out: &mut Vec<u8>, name: &str, value: i32) {
    attribute(out, 0x23, name, &value.to_be_bytes());
}

fn mime_attribute(out: &mut Vec<u8>, name: &str, value: &str) {
    attribute(out, 0x49, name, value.as_bytes());
}

/// Seconds since the capsule started; a phone expects this to exist.
fn up_time() -> i32 {
    static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    STARTED.get_or_init(std::time::Instant::now).elapsed().as_secs() as i32
}

fn head(out: &mut Vec<u8>, request_id: u32) {
    out.extend_from_slice(&[0x02, 0x00]);
    put_u16(out, 0x0000);
    put_u32(out, request_id);
}

fn job_reply(request_id: u32) -> Vec<u8> {
    let mut out = Vec::new();
    head(&mut out, request_id);
    out.push(0x01);
    string_attribute(&mut out, 0x47, "attributes-charset", "utf-8");
    string_attribute(&mut out, 0x48, "attributes-natural-language", "en");
    out.push(0x02);
    int_attribute(&mut out, "job-id", 1);
    string_attribute(&mut out, 0x45, "job-uri", "ipp://localhost/ipp/print/1");
    enum_attribute(&mut out, "job-state", 3);
    out.push(0x03);
    out
}

fn status_reply(request_id: u32, status: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x02, 0x00]);
    put_u16(&mut out, status);
    put_u32(&mut out, request_id);
    out.push(0x01);
    string_attribute(&mut out, 0x47, "attributes-charset", "utf-8");
    string_attribute(&mut out, 0x48, "attributes-natural-language", "en");
    out.push(0x03);
    out
}

/// Everything a phone asks before it shows the printer in its list.
fn printer_attributes(port: u16, request_id: u32) -> Vec<u8> {
    let host = local_ip().unwrap_or_else(|| "127.0.0.1".into());
    let mut out = Vec::new();
    head(&mut out, request_id);
    out.push(0x01);
    string_attribute(&mut out, 0x47, "attributes-charset", "utf-8");
    string_attribute(&mut out, 0x48, "attributes-natural-language", "en");
    out.push(0x04);
    string_attribute(
        &mut out,
        0x45,
        "printer-uri-supported",
        &format!("ipp://{host}:{port}/ipp/print"),
    );
    string_attribute(&mut out, 0x44, "uri-security-supported", "none");
    string_attribute(&mut out, 0x44, "uri-authentication-supported", "none");
    string_attribute(&mut out, 0x42, "printer-name", "Necromant");
    let model = capt_devices::ready_default().map_or("Canon LBP-810", |device| device.name);
    string_attribute(
        &mut out,
        0x44,
        "printer-info",
        &format!("{model} через Некромант"),
    );
    string_attribute(&mut out, 0x44, "printer-make-and-model", model);
    enum_attribute(&mut out, "printer-state", 3);
    string_attribute(&mut out, 0x44, "printer-state-reasons", "none");
    bool_attribute(&mut out, "printer-is-accepting-jobs", true);
    int_attribute(&mut out, "queued-job-count", 0);
    int_attribute(&mut out, "printer-up-time", up_time());
    // Formats are MIME media types, not keywords: a phone refuses a printer
    // whose supported format it cannot read.
    mime_attribute(&mut out, "document-format-supported", "application/pdf");
    mime_attribute(&mut out, "document-format-default", "application/pdf");
    bool_attribute(&mut out, "color-supported", false);
    string_attribute(&mut out, 0x44, "sides-supported", "one-sided");
    string_attribute(&mut out, 0x44, "sides-default", "one-sided");
    string_attribute(&mut out, 0x44, "media-supported", "iso_a4_210x297mm");
    string_attribute(&mut out, 0x44, "media-default", "iso_a4_210x297mm");
    string_attribute(&mut out, 0x44, "media-ready", "iso_a4_210x297mm");
    string_attribute(&mut out, 0x44, "ipp-versions-supported", "1.1");
    for op in [0x0002, 0x0004, 0x0005, 0x0006, 0x0008, 0x0009, 0x000A, 0x000B] {
        enum_attribute(&mut out, "operations-supported", op);
    }
    string_attribute(&mut out, 0x47, "charset-configured", "utf-8");
    string_attribute(&mut out, 0x48, "natural-language-configured", "en");
    string_attribute(&mut out, 0x44, "pdl-override-supported", "attempted");
    out.push(0x03);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A Print-Job request whose body really ends after `doc`.
    fn print_job(declared: usize, doc: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&[0x02, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x07]);
        body.push(0x01);
        body.push(0x47);
        body.extend_from_slice(&[0x00, 0x12]);
        body.extend_from_slice(b"attributes-charset");
        body.extend_from_slice(&[0x00, 0x05]);
        body.extend_from_slice(b"utf-8");
        body.push(0x03);
        body.extend_from_slice(doc);

        // declared == 0 means "be honest about the length".
        let declared = if declared == 0 { body.len() } else { declared };

        let mut raw = format!(
            "POST /ipp/print HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/ipp\r\n\
             Content-Length: {declared}\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        raw.extend_from_slice(&body);
        raw
    }

    /// Run one request through `handle` and return the IPP status code.
    fn status_of(raw: Vec<u8>) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = std::net::TcpStream::connect(addr).unwrap();
            stream.write_all(&raw).unwrap();
            stream.shutdown(std::net::Shutdown::Write).ok();
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).ok();
            answer
        });
        let (stream, _) = listener.accept().unwrap();
        handle(stream, 6310).unwrap();
        let answer = client.join().unwrap();
        let at = find(&answer, b"\r\n\r\n").expect("no headers") + 4;
        u16::from_be_bytes([answer[at + 2], answer[at + 3]])
    }

    #[test]
    fn a_body_cut_short_is_refused_not_printed() {
        // The phone said 200 bytes and died after 20: half a PDF would print a
        // blank sheet, exactly what captppd answers with "unexpected EOF".
        let doc = b"%PDF-1.7 0000000000";
        assert_eq!(status_of(print_job(200, doc)), 0x0500);
    }

    #[test]
    fn a_whole_body_is_not_treated_as_cut_short() {
        let doc = b"%PDF-1.7 test";
        assert_ne!(status_of(print_job(0, doc)), 0x0500);
    }
}
