use crate::Client;
use std::{
    ffi::{CStr, CString, c_char},
    sync::OnceLock,
};
use tokio::runtime::Runtime;

static CORE: OnceLock<(Runtime, Client)> = OnceLock::new();

fn text(raw: *const c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    // Every native caller passes a NUL-terminated buffer valid for this call.
    let bytes = unsafe { CStr::from_ptr(raw) };
    if bytes.count_bytes() > 32 * 1024 {
        return None;
    }
    bytes.to_str().ok().map(str::to_owned)
}

fn output(value: Option<String>) -> *mut c_char {
    value
        .and_then(|s| CString::new(s).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
extern "C" fn remote_start(platform: *const c_char) {
    CORE.get_or_init(|| {
        let platform = match text(platform).as_deref() {
            Some("macOS") => "macOS",
            Some("Windows") => "Windows",
            Some("Android") => "Android",
            _ => "iOS",
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .unwrap();
        let client = {
            let _enter = runtime.enter();
            Client::start(platform)
        };
        (runtime, client)
    });
}

#[unsafe(no_mangle)]
extern "C" fn remote_command(raw: *const c_char) {
    if let Some((_, client)) = CORE.get()
        && let Some(s) = text(raw)
        && let Ok(cmd) = serde_json::from_str(&s)
    {
        client.command(cmd);
    }
}

#[unsafe(no_mangle)]
extern "C" fn remote_poll() -> *mut c_char {
    output(
        CORE.get()
            .and_then(|(_, c)| c.poll())
            .map(|v| v.to_string()),
    )
}

#[unsafe(no_mangle)]
extern "C" fn remote_free(value: *mut c_char) {
    if !value.is_null() {
        // Ownership was transferred by output(), and is returned exactly once.
        drop(unsafe { CString::from_raw(value) });
    }
}

#[unsafe(no_mangle)]
extern "C" fn remote_frame(bytes: *const u8, len: usize) {
    if !bytes.is_null()
        && (4..=crate::MAX_JPEG).contains(&len)
        && let Some((_, c)) = CORE.get()
    {
        // Native capture owns this buffer until we have copied it.
        c.frame(unsafe { std::slice::from_raw_parts(bytes, len) });
    }
}

#[unsafe(no_mangle)]
extern "C" fn remote_export_login() -> *mut c_char {
    output(CORE.get().and_then(|(_, c)| {
        let out = c.ui.0.lock().unwrap();
        if out.snapshot["phase"] != "idle" || out.snapshot["platform"] != "iOS" {
            return None;
        }
        out.exporting.as_ref()?.encode()
    }))
}

#[unsafe(no_mangle)]
extern "C" fn remote_import_login(raw: *const c_char) {
    if let Some((_, c)) = CORE.get() {
        c.import_login(text(raw).unwrap_or_default());
    }
}
