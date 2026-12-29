//! A short-lived main-display capture and input session. Create only after
//! local approval, then keep on one worker thread until the session ends.
#![cfg(any(target_os = "macos", windows))]

use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::Value;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Backend;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Backend;

const MAX_EDGE: u32 = 1600;

#[cfg(any(windows, test))]
fn scaled(width: u32, height: u32) -> (u32, u32) {
    let max = width.max(height).max(MAX_EDGE);
    let fit = |n: u32| ((u64::from(n) * u64::from(MAX_EDGE) / u64::from(max)) as u32).max(1);
    (fit(width), fit(height))
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Move,
    Down,
    Up,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Event {
    Pointer {
        action: Action,
        x: f64,
        y: f64,
        #[serde(default)]
        button: u8,
    },
    Scroll {
        #[serde(default)]
        dx: f64,
        dy: f64,
    },
    Key {
        code: String,
        down: bool,
    },
    Text {
        text: String,
    },
}

#[derive(Default)]
struct Input {
    control: bool,
    keys: Vec<String>,
    buttons: Vec<u8>,
    position: (f64, f64),
}

impl Input {
    fn apply(&mut self, value: &Value, mut send: impl FnMut(&Event) -> Result<()>) -> Result<()> {
        ensure!(self.control, "本次共享仅允许观看");
        if value.get("kind").and_then(Value::as_str) == Some("release") {
            return self.release(send);
        }
        let event = Event::deserialize(value)?;
        match event {
            Event::Pointer {
                action,
                x,
                y,
                button,
            } => {
                ensure!(
                    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
                    "指针坐标超出主屏"
                );
                ensure!(matches!(button, 0 | 2), "不支持此鼠标按键");
                let held = self.buttons.contains(&button);
                if action == Action::Move {
                    // Do not trust the pointermove button field to select drag.
                    let button = self.buttons.last().copied().unwrap_or(u8::MAX);
                    send(&Event::Pointer {
                        action,
                        x,
                        y,
                        button,
                    })?;
                } else if action == Action::Down && !held {
                    send(&event)?;
                    self.buttons.push(button);
                } else if action == Action::Up && held {
                    send(&event)?;
                    self.buttons.retain(|b| *b != button);
                } else {
                    return Ok(());
                }
                self.position = (x, y);
            }
            Event::Key { ref code, down } => {
                ensure!(
                    code.len() <= 32 && !code.is_empty() && code.is_ascii(),
                    "无效键码"
                );
                let held = self.keys.contains(code);
                if down {
                    send(&event)?;
                    if !held {
                        self.keys.push(code.clone());
                    }
                } else if held {
                    send(&event)?;
                    self.keys.retain(|k| k != code);
                }
            }
            Event::Scroll { dx, dy } => {
                ensure!(dx.abs() <= 8192.0 && dy.abs() <= 8192.0, "无效滚动距离");
                send(&event)?;
            }
            Event::Text { ref text } => {
                ensure!(
                    text.len() <= 4096 && !text.contains('\0'),
                    "文本过长或含空字符"
                );
                send(&event)?;
            }
        }
        Ok(())
    }

    fn release(&mut self, mut send: impl FnMut(&Event) -> Result<()>) -> Result<()> {
        // Always attempt every release, even if one of them fails.
        let mut result = Ok(());
        while let Some(button) = self.buttons.pop() {
            result = result.and(send(&Event::Pointer {
                action: Action::Up,
                x: self.position.0,
                y: self.position.1,
                button,
            }));
        }
        while let Some(code) = self.keys.pop() {
            result = result.and(send(&Event::Key { code, down: false }));
        }
        result
    }
}

pub struct Desktop {
    backend: Backend,
    input: Input,
}

impl Desktop {
    pub fn new(control: bool) -> Result<Self> {
        Ok(Self {
            backend: Backend::new(control)?,
            input: Input {
                control,
                ..Default::default()
            },
        })
    }

    /// An empty vector means no new display frame is available yet.
    pub fn capture(&mut self) -> Result<Vec<u8>> {
        self.backend.capture()
    }

    pub fn input(&mut self, event: &Value) -> Result<()> {
        self.input.apply(event, |e| self.backend.inject(e))
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.input.release(|e| self.backend.inject(e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cap_resolution_without_upscaling() {
        assert_eq!(scaled(3840, 2160), (1600, 900));
        assert_eq!(scaled(1200, 1920), (1000, 1600));
        assert_eq!(scaled(640, 480), (640, 480));
    }

    #[test]
    fn reject_unapproved_or_invalid_input_before_injection() {
        let mut input = Input::default();
        let deny = |_: &Event| -> Result<()> { panic!("must not send input") };
        assert!(
            input
                .apply(&json!({"kind":"text","text":"a"}), deny)
                .is_err()
        );
        input.control = true;
        for value in [
            json!({"kind":"pointer","action":"down","x":1.1,"y":0}),
            json!({"kind":"pointer","action":"up","x":0.5,"y":0.5,"button":3}),
            json!({"kind":"key","down":true,"code":""}),
            json!({"kind":"text","text":"a".repeat(4097)}),
            json!({"kind":"scroll","dy":1e6}),
            json!({"kind":"shell"}),
        ] {
            assert!(input.apply(&value, deny).is_err());
        }
    }

    #[test]
    fn release_once_in_reverse_order_at_latest_position() {
        let mut input = Input {
            control: true,
            ..Default::default()
        };
        for value in [
            json!({"kind":"key","code":"ShiftLeft","down":true}),
            json!({"kind":"key","code":"KeyA","down":true}),
            json!({"kind":"key","code":"KeyA","down":true}),
            json!({"kind":"pointer","action":"down","button":2,"x":0.1,"y":0.2}),
        ] {
            input.apply(&value, |_| Ok(())).unwrap();
        }
        input
            .apply(
                &json!({"kind":"pointer","action":"move","x":0.7,"y":0.8}),
                |event| {
                    assert!(matches!(event, Event::Pointer { button: 2, .. }));
                    Ok(())
                },
            )
            .unwrap();
        let mut released = Vec::new();
        input
            .apply(&json!({"kind":"release"}), |e| {
                match e {
                    Event::Pointer {
                        action: Action::Up,
                        x,
                        y,
                        button,
                    } => {
                        assert_eq!((*x, *y, *button), (0.7, 0.8, 2));
                        released.push("mouse".to_string());
                    }
                    Event::Key { code, down: false } => released.push(code.clone()),
                    _ => panic!("bad release"),
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(released, ["mouse", "KeyA", "ShiftLeft"]);
        input.release(|_| panic!("duplicate release")).unwrap();
    }
}
