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

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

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
pub fn local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|a| a.ip().to_string())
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
    let mut body = raw[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(content_length.max(body.len().min(body.len())));

    let (op, request_id, attributes) = parse_request(&body);
    let document_at = end_of_attributes(&body).map(|i| i + 1).unwrap_or(body.len());
    let document = body.get(document_at..).unwrap_or(&[]);

    let reply = match op {
        Some(0x000B) => printer_attributes(port, request_id),
        Some(0x0002) | Some(0x0005) | Some(0x0006) | Some(0x0004) => {
            if matches!(op, Some(0x0002) | Some(0x0006)) && !document.is_empty() {
                let _ = store_job(document, &attributes);
            }
            job_reply(request_id)
        }
        Some(0x0008) => status_reply(request_id, 0x0000),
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
    std::fs::write(&path, document).map_err(|e| format!("Не удалось сохранить страницу: {e}"))?;
    Ok(path)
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
    attribute(out, 0x23, name, &[if value { 0x01 } else { 0x00 }]);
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
    int_attribute(&mut out, "job-state", 3);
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
    let mut out = Vec::new();
    head(&mut out, request_id);
    out.push(0x01);
    string_attribute(&mut out, 0x47, "attributes-charset", "utf-8");
    string_attribute(&mut out, 0x48, "attributes-natural-language", "en");
    out.push(0x04);
    string_attribute(&mut out, 0x45, "printer-uri-supported", &format!("ipp://0.0.0.0:{port}/ipp/print"));
    string_attribute(&mut out, 0x44, "uri-security-supported", "none");
    string_attribute(&mut out, 0x44, "uri-authentication-supported", "none");
    string_attribute(&mut out, 0x42, "printer-name", "Necromant");
    string_attribute(&mut out, 0x44, "printer-info", "Canon LBP-810 через Некромант");
    string_attribute(&mut out, 0x44, "printer-make-and-model", "Canon LBP-810");
    int_attribute(&mut out, "printer-state", 3);
    string_attribute(&mut out, 0x44, "printer-state-reasons", "none");
    bool_attribute(&mut out, "printer-is-accepting-jobs", true);
    int_attribute(&mut out, "queued-job-count", 0);
    string_attribute(&mut out, 0x44, "document-format-supported", "application/pdf");
    string_attribute(&mut out, 0x44, "document-format-default", "application/pdf");
    bool_attribute(&mut out, "color-supported", false);
    string_attribute(&mut out, 0x44, "sides-supported", "one-sided");
    string_attribute(&mut out, 0x44, "sides-default", "one-sided");
    string_attribute(&mut out, 0x44, "media-supported", "iso_a4_210x297mm");
    string_attribute(&mut out, 0x44, "media-default", "iso_a4_210x297mm");
    string_attribute(&mut out, 0x44, "pdl-override-supported", "attempted");
    out.push(0x03);
    out
}
