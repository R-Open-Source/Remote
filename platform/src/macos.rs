use super::{Action, Event, MAX_EDGE};
use anyhow::{Result, anyhow, bail, ensure};
use std::{ffi::c_void, ptr};

unsafe extern "C" {
    fn remote_mac_start(control: bool, max_edge: u32, failure: *mut i32) -> *mut c_void;
    fn remote_mac_stop(handle: *mut c_void);
    fn remote_mac_capture(handle: *mut c_void, data: *mut *const u8, len: *mut usize) -> bool;
    fn remote_mac_pointer(handle: *mut c_void, action: i32, x: f64, y: f64, button: u8) -> bool;
    fn remote_mac_scroll(handle: *mut c_void, dx: i32, dy: i32) -> bool;
    fn remote_mac_key(
        handle: *mut c_void,
        code: u16,
        down: bool,
        text: *const u16,
        len: usize,
    ) -> bool;
}

pub(super) struct Backend(*mut c_void);

impl Backend {
    pub(super) fn new(control: bool) -> Result<Self> {
        let mut failure = 0;
        let handle = unsafe { remote_mac_start(control, MAX_EDGE, &mut failure) };
        if handle.is_null() {
            bail!(match failure {
                1 => "屏幕共享需要 macOS 12.3 或更新版本",
                2 =>
                    "请在系统设置 → 隐私与安全性 → 屏幕与系统录音中允许 Remote，重新打开应用后再共享",
                3 => "请在系统设置 → 隐私与安全性 → 辅助功能中允许 Remote，或重新发起仅观看共享",
                _ => "无法启动主屏共享，请检查屏幕录制权限和主屏状态",
            });
        }
        Ok(Self(handle))
    }

    pub(super) fn capture(&mut self) -> Result<Vec<u8>> {
        let mut data = ptr::null();
        let mut len = 0;
        ensure!(
            unsafe { remote_mac_capture(self.0, &mut data, &mut len) },
            "主屏状态已改变或系统已停止共享，请重新连接"
        );
        if len == 0 {
            return Ok(Vec::new());
        }
        ensure!(!data.is_null(), "画面编码失败");
        // capture.m owns this immutable NSData until the next capture or stop.
        Ok(unsafe { std::slice::from_raw_parts(data, len) }.to_vec())
    }

    pub(super) fn inject(&mut self, event: &Event) -> Result<()> {
        let ok = match event {
            Event::Pointer {
                action,
                x,
                y,
                button,
            } => {
                let kind = match action {
                    Action::Move => 0,
                    Action::Down => 1,
                    Action::Up => 2,
                };
                unsafe { remote_mac_pointer(self.0, kind, *x, *y, *button) }
            }
            Event::Scroll { dx, dy } => unsafe {
                remote_mac_scroll(self.0, dx.round() as i32, dy.round() as i32)
            },
            Event::Key { code, down } => unsafe {
                remote_mac_key(self.0, key_code(code)?, *down, ptr::null(), 0)
            },
            Event::Text { text } => {
                // Never overwrite the host clipboard. Keep UTF-16 surrogate pairs intact.
                for ch in text.chars() {
                    let mut units = [0; 2];
                    let s = ch.encode_utf16(&mut units);
                    for down in [true, false] {
                        ensure!(
                            unsafe { remote_mac_key(self.0, 0, down, s.as_ptr(), s.len()) },
                            "无法发送文本"
                        );
                    }
                }
                true
            }
        };
        ensure!(ok, "无法发送输入，请检查辅助功能权限");
        Ok(())
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        unsafe { remote_mac_stop(self.0) };
    }
}

fn key_code(code: &str) -> Result<u16> {
    // DOM KeyboardEvent.code -> HIToolbox/Events.h physical virtual-key index.
    #[rustfmt::skip]
    const CODES: [&str; 128] = [
        "KeyA", "KeyS", "KeyD", "KeyF", "KeyH", "KeyG", "KeyZ", "KeyX",
        "KeyC", "KeyV", "IntlBackslash", "KeyB", "KeyQ", "KeyW", "KeyE", "KeyR",
        "KeyY", "KeyT", "Digit1", "Digit2", "Digit3", "Digit4", "Digit6", "Digit5",
        "Equal", "Digit9", "Digit7", "Minus", "Digit8", "Digit0", "BracketRight", "KeyO",
        "KeyU", "BracketLeft", "KeyI", "KeyP", "Enter", "KeyL", "KeyJ", "Quote",
        "KeyK", "Semicolon", "Backslash", "Comma", "Slash", "KeyN", "KeyM", "Period",
        "Tab", "Space", "Backquote", "Backspace", "", "Escape", "MetaRight", "MetaLeft",
        "ShiftLeft", "CapsLock", "AltLeft", "ControlLeft", "ShiftRight", "AltRight", "ControlRight", "Fn",
        "F17", "NumpadDecimal", "", "NumpadMultiply", "", "NumpadAdd", "", "NumLock",
        "", "", "", "NumpadDivide", "NumpadEnter", "", "NumpadSubtract", "F18",
        "F19", "NumpadEqual", "Numpad0", "Numpad1", "Numpad2", "Numpad3", "Numpad4", "Numpad5",
        "Numpad6", "Numpad7", "F20", "Numpad8", "Numpad9", "IntlYen", "IntlRo", "NumpadComma",
        "F5", "F6", "F7", "F3", "F8", "F9", "Lang2", "F11",
        "Lang1", "F13", "F16", "F14", "", "F10", "ContextMenu", "F12",
        "", "F15", "Insert", "Home", "PageUp", "Delete", "F4", "End",
        "F2", "PageDown", "F1", "ArrowLeft", "ArrowRight", "ArrowDown", "ArrowUp", "",
    ];
    CODES
        .iter()
        .position(|&k| !k.is_empty() && k == code)
        .map(|index| index as u16)
        .ok_or_else(|| anyhow!("不支持的 macOS 物理按键"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_key_positions() {
        for (name, expected) in [
            ("KeyA", 0),
            ("KeyZ", 6),
            ("Enter", 36),
            ("ControlLeft", 59),
            ("MetaRight", 54),
            ("F12", 111),
            ("ArrowUp", 126),
        ] {
            assert_eq!(key_code(name).unwrap(), expected);
        }
        assert!(key_code("").is_err());
        assert!(key_code("Unidentified").is_err());
    }
}
