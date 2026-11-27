//! The printing core of the mobile capsule.
//!
//! This library is the same encoder that sends pages to the LBP-810 on the
//! desktop: it takes a raster, turns it into the printer's own CAPT 1 stream and
//! writes it to the print server. Kept in Rust so both the Windows program and
//! the phone use one implementation instead of two drifting copies.

mod capt;
mod detect;

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jfloatArray, jint, jstring};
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

/// Whether a CAPT printer answers through the router.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativePresent<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    host: JString<'local>,
    port: jint,
) -> jboolean {
    let host: String = match env.get_string(&host) {
        Ok(value) => value.into(),
        Err(_) => return 0,
    };
    if capt::present(&host, port.clamp(1, 65535) as u16) {
        1
    } else {
        0
    }
}

/// What the printer says about itself: model, firmware, block size. Empty when
/// it does not answer.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativeInfo<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    host: JString<'local>,
    port: jint,
) -> jstring {
    let host: String = match env.get_string(&host) {
        Ok(value) => value.into(),
        Err(_) => return answer(&mut env, ""),
    };
    match capt::printer_info(&host, port.clamp(1, 65535) as u16) {
        Ok(text) => answer(&mut env, &text),
        Err(_) => answer(&mut env, ""),
    }
}

/// Find the sheet in a greyscale photo: eight floats `x0,y0,…,x3,y3` in picture
/// fractions, clockwise from the top-left corner; an empty array when nothing
/// was found.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativeDetectCorners<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    width: jint,
    height: jint,
    gray: JByteArray<'local>,
) -> jfloatArray {
    let pixels = match env.convert_byte_array(&gray) {
        Ok(value) => value,
        Err(_) => return empty_floats(&mut env),
    };
    let Some(corners) =
        detect::detect_document(width.max(1) as u32, height.max(1) as u32, &pixels)
    else {
        return empty_floats(&mut env);
    };
    match env.new_float_array(8) {
        Ok(array) => {
            let _ = env.set_float_array_region(&array, 0, &corners);
            array.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

fn empty_floats(env: &mut JNIEnv<'_>) -> jfloatArray {
    match env.new_float_array(0) {
        Ok(array) => array.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Send one rendered page to the printer. Empty answer means the sheet went
/// out; anything else is a message for the person instead.
#[no_mangle]
pub extern "system" fn Java_ru_necromant_print_Core_nativePrint<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    host: JString<'local>,
    port: jint,
    gray: JByteArray<'local>,
    width: jint,
    height: jint,
    quality: JString<'local>,
) -> jstring {
    let host: String = match env.get_string(&host) {
        Ok(value) => value.into(),
        Err(_) => return answer(&mut env, "адрес принтера не читается"),
    };
    let quality: String = match env.get_string(&quality) {
        Ok(value) => value.into(),
        Err(_) => "text".to_string(),
    };
    let pixels = match env.convert_byte_array(&gray) {
        Ok(value) => value,
        Err(_) => return answer(&mut env, "страница не отрисована"),
    };
    let port = port.clamp(1, 65535) as u16;
    let result = capt::print_page(
        &host,
        port,
        &pixels,
        width.max(1) as u32,
        height.max(1) as u32,
        capt::Quality::from_name(&quality),
    );
    match result {
        Ok(()) => answer(&mut env, ""),
        Err(text) => answer(&mut env, &text),
    }
}

fn answer(env: &mut JNIEnv<'_>, text: &str) -> jstring {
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
