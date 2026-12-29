//! Windows primary display. GDI handles and the capture buffer belong to the
//! sharing thread. SendInput runs only in the interactive user's desktop.
use super::{Action, Event, scaled};
use anyhow::{Result, bail, ensure};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(super) struct Backend {
    surface: Option<Surface>,
    control: bool,
}

impl Backend {
    pub(super) fn new(control: bool) -> Result<Self> {
        Ok(Self {
            surface: None,
            control,
        })
    }

    pub(super) fn capture(&mut self) -> Result<Vec<u8>> {
        // Reacquire the screen DC and dimensions after display / DPI changes.
        let screen = Screen::acquire()?;
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        ensure!(w > 0 && h > 0, "Windows 主屏幕不可用");
        let size = scaled(w as u32, h as u32);
        if self.surface.as_ref().is_none_or(|s| s.size != size) {
            self.surface = Some(Surface::new(screen.dc, size)?);
        }
        let surface = self.surface.as_mut().unwrap();
        if !surface.copy(screen.dc, w, h)? {
            return Ok(Vec::new());
        }
        drop(screen);
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 75).encode(
            &surface.rgb,
            size.0,
            size.1,
            ExtendedColorType::Rgb8,
        )?;
        Ok(jpeg)
    }

    pub(super) fn inject(&mut self, event: &Event) -> Result<()> {
        ensure!(self.control, "未授权控制");
        match event {
            Event::Pointer {
                action,
                x,
                y,
                button,
            } => {
                let flags = match (*action, *button) {
                    (Action::Move, _) => 0,
                    (Action::Down, 0) => MOUSEEVENTF_LEFTDOWN,
                    (Action::Up, 0) => MOUSEEVENTF_LEFTUP,
                    (Action::Down, 2) => MOUSEEVENTF_RIGHTDOWN,
                    (Action::Up, 2) => MOUSEEVENTF_RIGHTUP,
                    _ => bail!("不支持的鼠标按钮"),
                };
                // Without VIRTUALDESK the normalized range maps to the primary display.
                send(&[mouse(MOUSEINPUT {
                    dx: (x * 65535.0).round() as i32,
                    dy: (y * 65535.0).round() as i32,
                    dwFlags: MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE | flags,
                    ..Default::default()
                })])
            }
            Event::Scroll { dx, dy } => {
                // One common browser wheel step is 100 CSS pixels. Windows
                // accepts fractional steps; its positive vertical axis points up.
                for (pixels, flags) in [(-dy, MOUSEEVENTF_WHEEL), (*dx, MOUSEEVENTF_HWHEEL)] {
                    let delta = (pixels * f64::from(WHEEL_DELTA) / 100.0).round() as i32;
                    if delta != 0 {
                        send(&[mouse(MOUSEINPUT {
                            dwFlags: flags,
                            mouseData: delta as u32,
                            ..Default::default()
                        })])?;
                    }
                }
                Ok(())
            }
            Event::Key { code, down } => {
                let scan = scan_code(code)?;
                let flags = KEYEVENTF_SCANCODE | if scan > 255 { KEYEVENTF_EXTENDEDKEY } else { 0 };
                send(&[keyboard(scan & 255, flags, *down)])
            }
            Event::Text { text } => {
                let mut events = Vec::with_capacity(text.len() * 2);
                for unit in text.encode_utf16() {
                    events.push(keyboard(unit, KEYEVENTF_UNICODE, true));
                    events.push(keyboard(unit, KEYEVENTF_UNICODE, false));
                }
                send(&events)
            }
        }
    }
}

struct Screen {
    dc: HDC,
    previous_dpi: DPI_AWARENESS_CONTEXT,
}

impl Screen {
    fn acquire() -> Result<Self> {
        unsafe {
            let previous_dpi =
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            ensure!(!previous_dpi.is_null(), "无法设置 Windows 屏幕缩放模式");
            let screen = Self {
                dc: GetDC(null_mut()),
                previous_dpi,
            };
            ensure!(!screen.dc.is_null(), "无法访问当前 Windows 桌面");
            Ok(screen)
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_null() {
                ReleaseDC(null_mut(), self.dc);
            }
            SetThreadDpiAwarenessContext(self.previous_dpi);
        }
    }
}

struct Surface {
    size: (u32, u32),
    dc: HDC,
    dib: HBITMAP,
    original: HGDIOBJ,
    pixels: *mut std::ffi::c_void,
    rgb: Vec<u8>,
    first: bool,
}

impl Surface {
    fn new(source: HDC, size: (u32, u32)) -> Result<Self> {
        let (width, height) = size;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down, no row padding at 32 bpp
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut surface = Self {
                size,
                dc: CreateCompatibleDC(source),
                dib: null_mut(),
                original: null_mut(),
                pixels: null_mut(),
                rgb: vec![0; (width * height * 3) as usize],
                first: true,
            };
            ensure!(!surface.dc.is_null(), "创建 Windows 内存设备上下文失败");
            surface.dib = CreateDIBSection(
                source,
                &info,
                DIB_RGB_COLORS,
                &mut surface.pixels,
                null_mut(),
                0,
            );
            ensure!(
                !surface.dib.is_null() && !surface.pixels.is_null(),
                "创建 Windows 画面缓冲区失败"
            );
            surface.original = SelectObject(surface.dc, surface.dib);
            ensure!(!surface.original.is_null(), "绑定 Windows 画面缓冲区失败");
            SetStretchBltMode(surface.dc, HALFTONE);
            SetBrushOrgEx(surface.dc, 0, 0, null_mut());
            Ok(surface)
        }
    }

    fn copy(&mut self, source: HDC, w: i32, h: i32) -> Result<bool> {
        let (width, height) = (self.size.0 as i32, self.size.1 as i32);
        unsafe {
            ensure!(
                StretchBlt(
                    self.dc,
                    0,
                    0,
                    width,
                    height,
                    source,
                    0,
                    0,
                    w,
                    h,
                    SRCCOPY | CAPTUREBLT
                ) != 0,
                "Windows 无法捕获当前桌面"
            );
            self.draw_cursor(w, h);
            ensure!(GdiFlush() != 0, "Windows 画面同步失败");
            // The selected top-down DIB is live, with one BGRX word per pixel.
            // This thread does not submit GDI operations while reading its bits.
            let bytes =
                std::slice::from_raw_parts(self.pixels.cast::<u8>(), (width * height * 4) as usize);
            // The first frame may itself be black. Later static frames (cursor
            // included) need neither another JPEG encode nor another upload.
            Ok(update_rgb(bytes, &mut self.rgb) | std::mem::take(&mut self.first))
        }
    }

    fn draw_cursor(&self, w: i32, h: i32) {
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let mut info = ICONINFO::default();
        unsafe {
            if GetCursorInfo(&mut cursor) == 0
                || cursor.flags & CURSOR_SHOWING == 0
                || GetIconInfo(cursor.hCursor, &mut info) == 0
            {
                return;
            }
            let sx = self.size.0 as f64 / f64::from(w);
            let sy = self.size.1 as f64 / f64::from(h);
            DrawIconEx(
                self.dc,
                ((cursor.ptScreenPos.x as f64 - info.xHotspot as f64) * sx).round() as i32,
                ((cursor.ptScreenPos.y as f64 - info.yHotspot as f64) * sy).round() as i32,
                cursor.hCursor,
                (GetSystemMetrics(SM_CXCURSOR) as f64 * sx).round().max(1.0) as i32,
                (GetSystemMetrics(SM_CYCURSOR) as f64 * sy).round().max(1.0) as i32,
                0,
                null_mut(),
                DI_NORMAL,
            );
            // GetIconInfo returns copies of the bitmaps, but the cursor is shared.
            for bitmap in [info.hbmColor, info.hbmMask] {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
            }
        }
    }
}

fn update_rgb(bgrx: &[u8], rgb: &mut [u8]) -> bool {
    let mut changed = false;
    for (src, dst) in bgrx
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgb.as_chunks_mut::<3>().0)
    {
        let color = [src[2], src[1], src[0]];
        changed |= *dst != color;
        *dst = color;
    }
    changed
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.original.is_null() {
                SelectObject(self.dc, self.original);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
        }
    }
}

fn send(events: &[INPUT]) -> Result<()> {
    if !events.is_empty() {
        let sent = unsafe {
            SendInput(
                events.len() as u32,
                events.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        ensure!(
            sent as usize == events.len(),
            "Windows 拒绝输入，请检查目标窗口权限"
        );
    }
    Ok(())
}

fn mouse(mi: MOUSEINPUT) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi },
    }
}

fn keyboard(scan: u16, flags: u32, down: bool) -> INPUT {
    let ki = KEYBDINPUT {
        wScan: scan,
        dwFlags: flags | if down { 0 } else { KEYEVENTF_KEYUP },
        ..Default::default()
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

// DOM code describes a physical position. Use Windows set-1 make codes so
// the remote desktop's active layout/IME handles shortcuts and characters.
fn scan_code(code: &str) -> Result<u16> {
    #[rustfmt::skip]
    const KEYS: &[&str] = &[
        "", "Escape", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6",
        "Digit7", "Digit8", "Digit9", "Digit0", "Minus", "Equal", "Backspace", "Tab",
        "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI",
        "KeyO", "KeyP", "BracketLeft", "BracketRight", "Enter", "ControlLeft", "KeyA", "KeyS",
        "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon",
        "Quote", "Backquote", "ShiftLeft", "Backslash", "KeyZ", "KeyX", "KeyC", "KeyV",
        "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash", "ShiftRight", "NumpadMultiply",
        "AltLeft", "Space", "CapsLock", "F1", "F2", "F3", "F4", "F5",
        "F6", "F7", "F8", "F9", "F10", "NumLock", "ScrollLock", "Numpad7",
        "Numpad8", "Numpad9", "NumpadSubtract", "Numpad4", "Numpad5", "Numpad6", "NumpadAdd", "Numpad1",
        "Numpad2", "Numpad3", "Numpad0", "NumpadDecimal", "", "", "IntlBackslash", "F11",
        "F12",
    ];
    Ok(match code {
        "NumpadEnter" => 0xe01c,
        "ControlRight" => 0xe01d,
        "NumpadDivide" => 0xe035,
        "PrintScreen" => 0xe037,
        "AltRight" => 0xe038,
        "Home" => 0xe047,
        "ArrowUp" => 0xe048,
        "PageUp" => 0xe049,
        "ArrowLeft" => 0xe04b,
        "ArrowRight" => 0xe04d,
        "End" => 0xe04f,
        "ArrowDown" => 0xe050,
        "PageDown" => 0xe051,
        "Insert" => 0xe052,
        "Delete" => 0xe053,
        "MetaLeft" => 0xe05b,
        "MetaRight" => 0xe05c,
        "ContextMenu" => 0xe05d,
        _ => KEYS
            .iter()
            .position(|&k| !k.is_empty() && k == code)
            .ok_or_else(|| anyhow::anyhow!("不支持的 Windows 物理按键"))? as u16,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_bgrx_and_ignore_padding_changes() {
        let mut rgb = [0; 6];
        assert!(update_rgb(&[1, 2, 3, 255, 4, 5, 6, 0], &mut rgb));
        assert_eq!(rgb, [3, 2, 1, 6, 5, 4]);
        assert!(!update_rgb(&[1, 2, 3, 0, 4, 5, 6, 123], &mut rgb));
        assert!(update_rgb(&[1, 2, 3, 0, 4, 5, 7, 123], &mut rgb));
    }

    #[test]
    fn physical_positions_distinguish_extended_keys() {
        assert_eq!(scan_code("KeyA").unwrap(), 0x1e);
        assert_eq!(scan_code("ControlLeft").unwrap(), 0x1d);
        assert_eq!(scan_code("ControlRight").unwrap(), 0xe01d);
        assert_eq!(scan_code("F12").unwrap(), 0x58);
        assert_eq!(scan_code("ArrowUp").unwrap(), 0xe048);
        assert_eq!(scan_code("Numpad8").unwrap(), 0x48);
        assert!(scan_code("").is_err());
        assert!(scan_code("Unidentified").is_err());
    }
}
