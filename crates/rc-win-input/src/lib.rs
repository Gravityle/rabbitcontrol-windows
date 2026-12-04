//! Windows `SendInput` injector and Win32 UTF-8 clipboard backend.

use std::ptr;

use rc_input::{InputEvent, InputInjector, MouseButton};
use rc_session::ClipboardBackend;
use rc_types::{Error, Result};
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
};

const CF_UNICODETEXT: u32 = 13;
const WHEEL_DELTA: i32 = 120;
const XBUTTON1: u32 = 0x0001;
const XBUTTON2: u32 = 0x0002;

fn io_err(msg: String) -> Error {
    Error::Io(std::io::Error::other(msg))
}

/// Win32 `SendInput`-backed [`InputInjector`].
#[derive(Debug, Default)]
pub struct WinInputInjector {
    screen_w: u32,
    screen_h: u32,
}

impl WinInputInjector {
    /// Creates a new `SendInput` injector.
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self { screen_w, screen_h }
    }
}

impl InputInjector for WinInputInjector {
    fn inject(&mut self, events: &[InputEvent]) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut inputs = Vec::with_capacity(events.len());
        for ev in events {
            match *ev {
                InputEvent::MouseMove { x, y } => {
                    inputs.push(INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: i32::from(x),
                                dy: i32::from(y),
                                mouseData: 0,
                                dwFlags: MOUSEEVENTF_MOVE
                                    | MOUSEEVENTF_ABSOLUTE
                                    | MOUSEEVENTF_VIRTUALDESK,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                InputEvent::MouseButton { button, pressed } => {
                    let (flags, data) = match (button, pressed) {
                        (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                        (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                        (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                        (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
                        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                        (MouseButton::X1, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
                        (MouseButton::X1, false) => (MOUSEEVENTF_XUP, XBUTTON1),
                        (MouseButton::X2, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
                        (MouseButton::X2, false) => (MOUSEEVENTF_XUP, XBUTTON2),
                    };
                    inputs.push(INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: data,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                InputEvent::MouseWheel { delta, horizontal } => {
                    let flags = if horizontal {
                        MOUSEEVENTF_HWHEEL
                    } else {
                        MOUSEEVENTF_WHEEL
                    };
                    let wheel_amt = i32::from(delta).saturating_mul(WHEEL_DELTA) as u32;
                    inputs.push(INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: wheel_amt,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                InputEvent::MouseWheelPixel { dx, dy } => {
                    if dy != 0 {
                        inputs.push(INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: 0,
                                    dy: 0,
                                    mouseData: i32::from(dy) as u32,
                                    dwFlags: MOUSEEVENTF_WHEEL,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        });
                    }
                    if dx != 0 {
                        inputs.push(INPUT {
                            r#type: INPUT_MOUSE,
                            Anonymous: INPUT_0 {
                                mi: MOUSEINPUT {
                                    dx: 0,
                                    dy: 0,
                                    mouseData: (-i32::from(dx)) as u32,
                                    dwFlags: MOUSEEVENTF_HWHEEL,
                                    time: 0,
                                    dwExtraInfo: 0,
                                },
                            },
                        });
                    }
                }
                InputEvent::Key {
                    scancode,
                    pressed,
                    modifiers: _,
                } => {
                    let mut flags = KEYEVENTF_SCANCODE;
                    if !pressed {
                        flags |= KEYEVENTF_KEYUP;
                    }
                    if (scancode & 0xFF00) == 0xE000 {
                        flags |= KEYEVENTF_EXTENDEDKEY;
                    }
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: scancode & 0x00FF,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                InputEvent::Sync => {}
            }
        }

        if inputs.is_empty() {
            return Ok(());
        }
        // SAFETY: `inputs` is a contiguous slice of initialized `INPUT` structs.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err(io_err(format!(
                "SendInput failed: {}",
                windows::core::Error::from_win32()
            )));
        }
        Ok(())
    }

    fn set_screen_size(&mut self, w: u32, h: u32) {
        self.screen_w = w;
        self.screen_h = h;
    }
}

/// Win32 UTF-16LE (`CF_UNICODETEXT`) clipboard backend implementing `rc_session::ClipboardBackend`.
#[derive(Debug, Default)]
pub struct WinClipboardBackend;

impl ClipboardBackend for WinClipboardBackend {
    fn change_count(&mut self) -> Result<u64> {
        // SAFETY: `GetClipboardSequenceNumber` is thread-safe and returns a monotonic counter.
        Ok(u64::from(unsafe { GetClipboardSequenceNumber() }))
    }

    fn read_text(&mut self) -> Result<Option<String>> {
        // SAFETY: Opens clipboard, reads `CF_UNICODETEXT` if present, and closes clipboard.
        unsafe {
            if OpenClipboard(None).is_err() {
                return Err(io_err("OpenClipboard failed".into()));
            }
            let result = (|| -> Result<Option<String>> {
                let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
                    return Ok(None);
                };
                if handle.0.is_null() {
                    return Ok(None);
                }
                let hglobal = HGLOBAL(handle.0);
                let ptr = GlobalLock(hglobal) as *const u16;
                if ptr.is_null() {
                    return Ok(None);
                }
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                let _ = GlobalUnlock(hglobal);
                Ok(Some(text))
            })();
            let _ = CloseClipboard();
            result
        }
    }

    fn write_text(&mut self, text: &str) -> Result<()> {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * std::mem::size_of::<u16>();

        // SAFETY: Standard Win32 `OpenClipboard` -> `EmptyClipboard` -> `GlobalAlloc` -> `SetClipboardData`.
        unsafe {
            if OpenClipboard(None).is_err() {
                return Err(io_err("OpenClipboard failed".into()));
            }
            let res = (|| -> Result<()> {
                EmptyClipboard()
                    .map_err(|e| io_err(format!("EmptyClipboard failed: {e}")))?;
                let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes)
                    .map_err(|e| io_err(format!("GlobalAlloc failed: {e}")))?;
                let dst = GlobalLock(hmem) as *mut u16;
                if dst.is_null() {
                    return Err(io_err("GlobalLock failed".into()));
                }
                ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                let _ = GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0))
                    .map_err(|e| io_err(format!("SetClipboardData failed: {e}")))?;
                Ok(())
            })();
            let _ = CloseClipboard();
            res
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injector_accepts_empty_and_sync() {
        let mut inj = WinInputInjector::new(1920, 1080);
        inj.set_screen_size(2560, 1440);
        assert!(inj.inject(&[]).is_ok());
        assert!(inj.inject(&[InputEvent::Sync]).is_ok());
    }

    #[test]
    fn clipboard_change_count_readable() {
        let mut cb = WinClipboardBackend;
        let _ = cb.change_count().unwrap();
    }
}
