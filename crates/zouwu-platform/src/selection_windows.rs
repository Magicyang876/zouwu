//! Read UI Automation text selections without changing any clipboard format.
//!
//! The COM slots below follow UIAutomationClient.h. `windows` 0.62's generated
//! imports conflict with the Windows GNU linker in this workspace, so use the
//! system COM ABI directly.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{SysFreeString, SysStringLen};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

type Ptr = *mut c_void;
const CUI_AUTOMATION: GUID = GUID::from_u128(0xff48dba4_60ef_4201_aa87_54103eef594e);
const IID_AUTOMATION: GUID = GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);
const IID_TEXT_PATTERN: GUID = GUID::from_u128(0x32eba289_3583_42c9_9c59_3b6d9a1e9b6a);

struct Com(Ptr);
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(Ptr) -> u32 =
                std::mem::transmute(slot(self.0, 2));
            release(self.0);
        }
    }
}
unsafe fn slot(object: Ptr, index: usize) -> *const c_void {
    *(*(object as *const *const *const c_void)).add(index)
}
unsafe fn object_method(object: &Com, index: usize) -> Option<Com> {
    let f: unsafe extern "system" fn(Ptr, *mut Ptr) -> i32 =
        std::mem::transmute(slot(object.0, index));
    let mut out = null_mut();
    (f(object.0, &mut out) >= 0 && !out.is_null()).then(|| Com(out))
}

unsafe fn not_password(element: &Com) -> bool {
    // CurrentIsPassword is slot 35; fail closed if the provider cannot answer.
    let password: unsafe extern "system" fn(Ptr, *mut i32) -> i32 =
        std::mem::transmute(slot(element.0, 35));
    let mut protected = 1;
    password(element.0, &mut protected) >= 0 && protected == 0
}

unsafe fn same_focused_non_password(automation: &Com, original: &Com) -> bool {
    let Some(current) = object_method(automation, 8) else {
        return false;
    };
    // IUIAutomation::CompareElements is slot 3, not pointer identity.
    let compare: unsafe extern "system" fn(Ptr, Ptr, Ptr, *mut i32) -> i32 =
        std::mem::transmute(slot(automation.0, 3));
    let mut equal = 0;
    compare(automation.0, original.0, current.0, &mut equal) >= 0
        && equal != 0
        && not_password(&current)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub text: String,
    pub trusted: bool,
}

fn selected_text(foreground: usize, focus: usize, deadline: u64) -> Option<Selection> {
    unsafe {
        if CoInitializeEx(null(), COINIT_MULTITHREADED as u32) < 0 {
            return None;
        }
        let result = (|| {
            let mut raw = null_mut();
            if CoCreateInstance(
                &CUI_AUTOMATION,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_AUTOMATION,
                &mut raw,
            ) < 0
                || raw.is_null()
            {
                return None;
            }
            let automation = Com(raw);
            let element = object_method(&automation, 8)?;
            if !not_password(&element) {
                return None;
            }
            let pattern_as: unsafe extern "system" fn(Ptr, i32, *const GUID, *mut Ptr) -> i32 =
                std::mem::transmute(slot(element.0, 14));
            let mut pattern = null_mut();
            if pattern_as(element.0, 10014, &IID_TEXT_PATTERN, &mut pattern) < 0 {
                return None;
            }
            if pattern.is_null() {
                return crate::selection_copy_windows::copy_selection(
                    foreground,
                    focus,
                    deadline,
                    || same_focused_non_password(&automation, &element),
                );
            }
            let pattern = Com(pattern);
            let ranges = object_method(&pattern, 5)?;
            let length: unsafe extern "system" fn(Ptr, *mut i32) -> i32 =
                std::mem::transmute(slot(ranges.0, 3));
            let mut count = 0;
            if length(ranges.0, &mut count) < 0 {
                return None;
            }
            let get_range: unsafe extern "system" fn(Ptr, i32, *mut Ptr) -> i32 =
                std::mem::transmute(slot(ranges.0, 4));
            let mut pieces = Vec::new();
            for i in 0..count.min(64) {
                let mut raw = null_mut();
                if get_range(ranges.0, i, &mut raw) < 0 || raw.is_null() {
                    continue;
                }
                let range = Com(raw);
                let get_text: unsafe extern "system" fn(Ptr, i32, *mut *mut u16) -> i32 =
                    std::mem::transmute(slot(range.0, 12));
                let mut value = null_mut();
                if get_text(range.0, 100_000, &mut value) >= 0 && !value.is_null() {
                    let text = String::from_utf16_lossy(std::slice::from_raw_parts(
                        value,
                        SysStringLen(value) as usize,
                    ));
                    SysFreeString(value);
                    if !text.trim().is_empty() {
                        pieces.push(text);
                    }
                }
            }
            if pieces.is_empty() {
                crate::selection_copy_windows::copy_selection(foreground, focus, deadline, || {
                    same_focused_non_password(&automation, &element)
                })
            } else if same_focused_non_password(&automation, &element) {
                Some(Selection {
                    text: pieces.join("\n"),
                    trusted: true,
                })
            } else {
                None
            }
        })();
        CoUninitialize();
        result
    }
}

// Selection text travels only over stdout, capped independently of pipe capacity.
const MAX_TEXT_BYTES: usize = 256 * 1024;
const HELPER_ARG: &str = "--selection-helper";

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

pub(crate) fn ticks() -> u64 {
    unsafe { GetTickCount64() }
}

fn bounded_text(text: String) -> Option<String> {
    (!text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES).then_some(text)
}

fn read_selection(tag: u8, reader: impl std::io::Read) -> Option<Selection> {
    use std::io::Read;
    let trusted = match tag {
        b'T' => true,
        b'U' => false,
        _ => return None,
    };
    let mut bytes = Vec::new();
    reader
        .take((MAX_TEXT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(Selection {
        text: bounded_text(String::from_utf8(bytes).ok()?)?,
        trusted,
    })
}

/// Called before logging, console attachment, or normal command-line handling.
pub fn helper(args: &[String]) -> Option<bool> {
    if args.first().map(String::as_str) != Some(HELPER_ARG) {
        return None;
    }
    // Never service requests made directly from an interactive command line.
    if std::env::var_os("ZOUWU_SELECTION_PIPE").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return Some(false);
    }
    let result = (|| {
        use std::io::Write;
        if args.len() != 4 {
            return None;
        }
        let foreground = args[1].parse::<usize>().ok()?;
        let focus = args[2].parse::<usize>().ok()?;
        let deadline = args[3].parse::<u64>().ok()?;
        if ticks() >= deadline {
            return None;
        }
        if foreground == 0
            || unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as usize
                    != foreground
            }
        {
            return None;
        }
        if crate::selection_copy_windows::focused_window(foreground) != Some(focus) || focus == 0 {
            return None;
        }
        let text = selected_text(foreground, focus, deadline)?;
        if ticks() >= deadline
            || unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as usize
                    != foreground
            }
        {
            return None;
        }
        if crate::selection_copy_windows::focused_window(foreground) != Some(focus)
            || ticks() >= deadline
        {
            return None;
        }
        let trusted = text.trusted;
        let text = bounded_text(text.text)?;
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(if trusted { b"T" } else { b"U" }).ok()?;
        stdout.write_all(text.as_bytes()).ok()?;
        stdout.flush().ok()?;
        Some(())
    })();
    Some(result.is_some())
}

/// Runs potentially unstable native providers away from the main process.
pub(crate) fn isolated_selection(
    foreground: usize,
    focus: usize,
    deadline: u64,
) -> Option<Selection> {
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    if ticks() >= deadline {
        return None;
    }
    let child = Command::new(std::env::current_exe().ok()?)
        .arg(HELPER_ARG)
        .arg(foreground.to_string())
        .arg(focus.to_string())
        .arg(deadline.to_string())
        .env("ZOUWU_SELECTION_PIPE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .ok()?;
    // Even if the caller panics, do not orphan a provider subprocess.
    struct Reap(std::process::Child);
    impl Drop for Reap {
        fn drop(&mut self) {
            if !matches!(self.0.try_wait(), Ok(Some(_))) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }
    let mut child = Reap(child);
    let Some(mut stdout) = child.0.stdout.take() else {
        let _ = child.0.kill();
        let _ = child.0.wait();
        return None;
    };
    let mut stdin = child.0.stdin.take();
    let (tx, rx) = mpsc::sync_channel(2);
    // ponytail: one request per helper; extra tags are rejected instead of queued.
    std::thread::spawn(move || {
        let mut tag = [0u8; 1];
        let mut requested = false;
        while stdout.read_exact(&mut tag).is_ok() {
            match tag[0] {
                b'C' if !requested => {
                    requested = true;
                    if tx.send(None).is_err() {
                        return;
                    }
                }
                b'T' | b'U' => {
                    let _ = tx.send(Some(read_selection(tag[0], &mut stdout)));
                    return;
                }
                _ => return,
            }
        }
    });
    // A reader drains the bounded pipe while the child runs; waiting first can deadlock.
    let mut result = None;
    let mut requested_copy = false;
    let status = loop {
        while let Ok(message) = rx.try_recv() {
            match message {
                None => {
                    let accepted = !requested_copy
                        && crate::selection_copy_windows::send_copy(foreground, focus, deadline);
                    log::info!("translation copy request: accepted={accepted}");
                    requested_copy = true;
                    if let Some(pipe) = stdin.as_mut() {
                        let _ = pipe.write_all(&[u8::from(accepted)]);
                    }
                }
                Some(text) => result = text,
            }
        }
        match child.0.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if ticks() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                log::warn!("translation selection helper timed out or failed to wait");
                let _ = child.0.kill();
                let _ = child.0.wait();
                break None;
            }
        }
    };
    if !status.is_some_and(|status| status.success()) {
        if let Some(status) = status {
            log::info!("translation selection helper exited: {status}");
        }
        return None;
    }
    if result.is_none() {
        if let Ok(Some(text)) =
            rx.recv_timeout(Duration::from_millis(deadline.saturating_sub(ticks())))
        {
            result = text;
        }
    }
    if result.as_ref().is_some_and(|selection| !selection.trusted) {
        log::info!("translation selection: clipboard owner could not be verified");
    }
    result
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    #[test]
    fn trust_protocol_is_bounded_and_fails_closed() {
        for (tag, trusted) in [(b'T', true), (b'U', false)] {
            assert_eq!(
                read_selection(tag, &b"selected"[..]),
                Some(Selection {
                    text: "selected".into(),
                    trusted
                })
            );
            assert!(read_selection(tag, &b" "[..]).is_none());
            assert!(read_selection(tag, &b"\xff"[..]).is_none());
            assert!(read_selection(tag, &vec![b'a'; MAX_TEXT_BYTES][..]).is_some());
            assert!(read_selection(tag, &vec![b'a'; MAX_TEXT_BYTES + 1][..]).is_none());
        }
        assert!(read_selection(b'?', &b"selected"[..]).is_none());
    }

    #[test]
    fn text_protocol_is_bounded_and_does_not_accept_empty_text() {
        assert!(bounded_text(" ".into()).is_none());
        assert!(bounded_text("a".repeat(MAX_TEXT_BYTES)).is_some());
        assert!(bounded_text("a".repeat(MAX_TEXT_BYTES + 1)).is_none());
        assert_eq!(helper(&["--help".into()]), None);
        assert_eq!(helper(&[HELPER_ARG.into()]), Some(false));
        assert_eq!(
            helper(&[HELPER_ARG.into(), "not-a-window".into(), "0".into()]),
            Some(false)
        );
    }
}
