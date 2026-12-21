use windows::Win32::{
    Foundation::*,
    System::Com::*,
    UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::Result;

#[derive(Clone, Copy)]
pub struct Target {
    window: usize,
    control: usize,
    process: u32,
    thread: u32,
}

impl Target {
    pub fn capture(panel: HWND) -> Option<Self> {
        let window = unsafe { GetForegroundWindow() };
        if window == panel || window.is_invalid() {
            return None;
        }
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        if thread == 0 || process == std::process::id() {
            return None;
        }
        Some(Self {
            window: window.0 as usize,
            process,
            thread,
            control: focused(thread).0 as usize,
        })
    }

    fn window(self) -> HWND {
        HWND(self.window as *mut _)
    }

    pub fn same_focus(self) -> bool {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(self.window(), Some(&mut process)) };
        (unsafe { GetForegroundWindow() == self.window() })
            && thread == self.thread
            && process == self.process
            && (self.control == 0 || self.control == focused(thread).0 as usize)
    }

    pub fn restore(self) -> bool {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(self.window(), Some(&mut process)) };
        thread == self.thread
            && process == self.process
            && (unsafe { SetForegroundWindow(self.window()) }.as_bool() || self.same_focus())
    }
}

fn focused(thread: u32) -> HWND {
    let mut data = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(thread, &mut data) }.is_ok() {
        data.hwndFocus
    } else {
        HWND::default()
    }
}

pub fn selection(target: Target) -> String {
    fn read(target: Target) -> Result<String> {
        unsafe {
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let focused = ui.GetFocusedElement()?;
            if focused.CurrentIsPassword()?.as_bool() {
                return Ok(String::new());
            }
            let pattern: IUIAutomationTextPattern =
                focused.GetCurrentPatternAs(UIA_TextPatternId)?;
            let ranges = pattern.GetSelection()?;
            if ranges.Length()? != 1 {
                return Ok(String::new());
            }
            let text = ranges.GetElement(0)?.GetText(4001)?;
            if text.len() > 4000 || !target.same_focus() {
                return Ok(String::new());
            }
            Ok(text.to_string())
        }
    }
    if !target.same_focus() {
        return String::new();
    }
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return String::new();
    }
    let result = read(target).unwrap_or_default();
    unsafe {
        CoUninitialize();
    }
    result
}

pub fn insert(target: Target, text: &str) -> bool {
    if !target.same_focus()
        || [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0)
    {
        return false;
    }
    let mut events = Vec::new();
    for unit in text
        .replace("\r\n", "\n")
        .replace('\n', "\r")
        .encode_utf16()
    {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            events.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
        }
    }
    unsafe { SendInput(&events, size_of::<INPUT>() as i32) as usize == events.len() }
}
