//! The printing core of the mobile capsule.
//!
//! This library is the same encoder that sends pages to the LBP-810 on the
//! desktop: it takes a raster, turns it into the printer's own CAPT 1 stream and
//! writes it to the print server. Kept in Rust so both the Windows program and
//! the phone use one implementation instead of two drifting copies.

use jni::objects::{JClass, JString};
use jni::sys::jstring;
use jni::JNIEnv;

/// A first hand-shake: proves the library is linked and callable from Kotlin.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativeHello<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jstring {
    let text = concat!("necro-core ", env!("CARGO_PKG_VERSION"));
    match env.new_string(text) {
        Ok(value) => value.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Kept for the next step: the page will be sent from here.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativeVersion<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    _host: JString<'local>,
) -> jstring {
    let text = "encoders ready";
    match env.new_string(text) {
        Ok(value) => value.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// The models the shared table knows, one per line as `name|protocol|state`.
/// The settings screen prints them, so it is obvious which printers count as
/// supported and which are only detected.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativeModels<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jstring {
    let text = capt_devices::DEVICES
        .iter()
        .map(|device| {
            format!(
                "{}|{}|{}",
                device.name,
                device.protocol.label(),
                if device.ready() { "ready" } else { "planned" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    match env.new_string(text) {
        Ok(value) => value.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}
