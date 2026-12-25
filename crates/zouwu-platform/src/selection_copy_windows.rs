//! Clipboard fallback for editors that do not expose a UIA text selection.
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};

#[link(name = "user32")]
extern "system" {
    fn GetClipboardOwner() -> HWND;
}

fn window_process(window: usize) -> Option<u32> {
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(window as HWND, &mut process) };
    (thread != 0 && process != 0).then_some(process)
}

pub(crate) fn focused_window(foreground: usize) -> Option<usize> {
    if foreground == 0 || unsafe { GetForegroundWindow() as usize } != foreground {
        return None;
    }
    let thread = unsafe { GetWindowThreadProcessId(foreground as HWND, std::ptr::null_mut()) };
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if thread == 0
        || unsafe { GetGUIThreadInfo(thread, &mut info) } == 0
        || info.hwndFocus.is_null()
    {
        return None;
    }
    (unsafe { GetForegroundWindow() as usize } == foreground).then_some(info.hwndFocus as usize)
}

fn same_process(expected: Option<u32>, actual: Option<u32>) -> bool {
    matches!((expected, actual), (Some(a), Some(b)) if a != 0 && a == b)
}

fn clipboard_owner_process() -> Option<u32> {
    let owner = unsafe { GetClipboardOwner() } as usize;
    (owner != 0).then(|| window_process(owner)).flatten()
}

fn trusted_owners(process: Option<u32>, before: Option<u32>, after: Option<u32>) -> bool {
    same_process(process, before) && same_process(process, after)
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                ..Default::default()
            },
        },
    }
}

fn focus_matches(expected: usize, actual: Option<usize>) -> bool {
    expected != 0 && actual == Some(expected)
}

fn allowed(foreground: usize, focus: usize, deadline: u64) -> bool {
    crate::selection_windows::ticks() < deadline
        && focus_matches(focus, focused_window(foreground))
        && crate::selection_windows::ticks() < deadline
}

pub(crate) fn send_copy(foreground: usize, focus: usize, deadline: u64) -> bool {
    unsafe {
        if !allowed(foreground, focus, deadline)
            || [VK_MENU, VK_CONTROL, VK_SHIFT]
                .iter()
                .any(|vk| GetAsyncKeyState(*vk as i32) < 0)
        {
            return false;
        }
        // One SendInput batch keeps down/up together; this process is not killed on timeout.
        let inputs = [
            key(VK_CONTROL, false),
            key(b'C' as u16, false),
            key(b'C' as u16, true),
            key(VK_CONTROL, true),
        ];
        if !allowed(foreground, focus, deadline) {
            return false;
        }
        if SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        ) != inputs.len() as u32
        {
            let releases = [key(b'C' as u16, true), key(VK_CONTROL, true)];
            SendInput(
                releases.len() as u32,
                releases.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
            return false;
        }
        true
    }
}

fn request_copy(mut output: impl std::io::Write, mut input: impl std::io::Read) -> Option<bool> {
    output.write_all(b"C").ok()?;
    // The parent cannot reply until it sees the request, so flush before waiting.
    output.flush().ok()?;
    let mut reply = [0u8; 1];
    input.read_exact(&mut reply).ok()?;
    Some(reply == [1])
}

pub(crate) fn copy_selection(
    foreground: usize,
    focus: usize,
    deadline: u64,
    revalidate: impl FnOnce() -> bool,
) -> Option<crate::selection_windows::Selection> {
    unsafe {
        let modifier_deadline = Instant::now() + Duration::from_millis(600);
        while [VK_MENU, VK_CONTROL, VK_SHIFT]
            .iter()
            .any(|vk| GetAsyncKeyState(*vk as i32) < 0)
        {
            if Instant::now() >= modifier_deadline || !allowed(foreground, focus, deadline) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let process = window_process(focus);
        let before = crate::clipboard::sequence()?;
        if !allowed(foreground, focus, deadline)
            || !revalidate()
            || !allowed(foreground, focus, deadline)
        {
            return None;
        }
        // The parent is the only process allowed to inject keys: killing this helper
        // can never interrupt an input batch or its emergency key-up cleanup.
        if !request_copy(std::io::stdout().lock(), std::io::stdin().lock())? {
            return None;
        }
        let copy_deadline = Instant::now() + Duration::from_millis(400);
        loop {
            let now = crate::clipboard::sequence()?;
            if Instant::now() >= copy_deadline || !allowed(foreground, focus, deadline) {
                return None;
            }
            if now != before {
                // ponytail: PID attribution cannot detect another writer in the
                // same process; unknown or mismatched owners are logged by the parent.
                let owner_before = clipboard_owner_process();
                let text = crate::clipboard::get_text();
                let owner_after = clipboard_owner_process();
                return (crate::clipboard::sequence() == Some(now)
                    && allowed(foreground, focus, deadline)
                    && Instant::now() < copy_deadline)
                    .then_some(text)
                    .flatten()
                    .filter(|s| !s.trim().is_empty())
                    .map(|text| crate::selection_windows::Selection {
                        text,
                        trusted: trusted_owners(process, owner_before, owner_after),
                    });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_is_flushed_before_waiting_for_reply() {
        use std::cell::RefCell;
        use std::io::{self, Read, Write};
        use std::rc::Rc;

        struct Reply(Rc<RefCell<Vec<u8>>>);
        impl Read for Reply {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                assert_eq!(&*self.0.borrow(), b"C");
                bytes[0] = 1;
                Ok(1)
            }
        }
        struct Sink(Rc<RefCell<Vec<u8>>>);
        impl Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.borrow_mut().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let received = Rc::new(RefCell::new(Vec::new()));
        let output = io::BufWriter::new(Sink(received.clone()));
        assert_eq!(request_copy(output, Reply(received)), Some(true));
    }

    #[test]
    fn key_events_include_release_flag() {
        let down = key(VK_CONTROL, false);
        let up = key(VK_CONTROL, true);
        unsafe {
            assert_eq!(down.Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(down.Anonymous.ki.dwFlags, 0);
            assert_eq!(up.Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
        }
        assert!(!allowed(0, 0, u64::MAX));
        assert!(!focus_matches(0, Some(0)));
        assert!(!focus_matches(4, None));
        assert!(!focus_matches(4, Some(5)));
        assert!(focus_matches(4, Some(4)));
        assert!(!same_process(None, Some(4)));
        assert!(!same_process(Some(4), None));
        assert!(!same_process(Some(0), Some(0)));
        assert!(!same_process(Some(4), Some(5)));
        assert!(same_process(Some(4), Some(4)));
        assert!(trusted_owners(Some(4), Some(4), Some(4)));
        assert!(!trusted_owners(Some(4), Some(5), Some(5)));
        assert!(!trusted_owners(Some(4), None, Some(4)));
        assert!(!trusted_owners(Some(4), Some(4), None));
        assert!(!trusted_owners(Some(4), Some(4), Some(5)));
        assert!(!trusted_owners(None, Some(4), Some(4)));
    }
}
