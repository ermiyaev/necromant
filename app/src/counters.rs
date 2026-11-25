//! Counters and upkeep.
//!
//! A 2007 laser printer has no chip that reports its wear, so the capsule counts
//! what it can see: sheets that went through, jobs, and cases when the engine
//! turned but the sheet stayed in the tray. The second counter is the useful one
//! — it says when the pickup roller wants cleaning, and it can be reset after the
//! work is done.

use crate::sys;

fn read(key: &str) -> u64 {
    sys::read_setting(key)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

pub fn pages_total() -> u64 {
    read("pages_total")
}

pub fn pages_since_service() -> u64 {
    read("pages_service")
}

pub fn jobs_total() -> u64 {
    read("jobs_total")
}

pub fn pickup_fails() -> u64 {
    read("pickup_fails")
}

fn write(key: &str, value: u64) {
    sys::write_setting(key, &value.to_string());
}

/// One finished job: its sheets go to both the lifetime and the service counter.
pub fn add_job(pages: usize) {
    write("pages_total", pages_total() + pages as u64);
    write("pages_service", pages_since_service() + pages as u64);
    write("jobs_total", jobs_total() + 1);
}

/// The engine turned and the sheet stayed: the pickup roller is the usual cause.
pub fn add_pickup_failure() {
    write("pickup_fails", pickup_fails() + 1);
}

/// After cleaning the roller: the service counter and the failure count start
/// again, the lifetime counter stays as it is.
pub fn reset_service() {
    write("pages_service", 0);
    write("pickup_fails", 0);
}

/// Everything to zero, lifetime included.
pub fn reset_all() {
    write("pages_total", 0);
    write("jobs_total", 0);
    reset_service();
}

/// A friendly line for the window: when the roller deserves attention.
pub fn service_hint() -> Option<String> {
    let pages = pages_since_service();
    let fails = pickup_fails();
    if fails >= 3 {
        return Some(crate::lang::tr(
            "Три раза подряд лист остался в лотке — протрите ролик захвата и сбросьте счётчик.",
        ));
    }
    if pages >= 1500 {
        return Some(crate::lang::tr(
            "С последней чистки прошло больше 1500 листов — стоит протереть ролик захвата.",
        ));
    }
    None
}
