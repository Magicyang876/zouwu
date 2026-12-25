//! 剪贴板：把识别出来的链接塞进去。
//!
//! 只用最老实的 Win32 API。有三处坑必须处理，否则"复制"会静默失败：
//!
//! 1. `OpenClipboard` 可能被别的程序占着 —— 必须重试几次，而不是失败一次就放弃；
//! 2. 内存必须是 `GlobalAlloc(GMEM_MOVEABLE)` 分配的，且 **`SetClipboardData`
//!    成功之后所有权转给系统**，此时再 `GlobalFree` 会把剪贴板内容一起弄坏；
//! 3. 文本必须是 UTF-16 且带结尾的 `\0`，否则粘贴出来是乱码或截断。

#![cfg(target_os = "windows")]

use std::ffi::c_void;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(owner: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    /// 每次剪贴板内容变化，这个计数就 +1。
    ///
    /// 这是**廉价的**变化检测：不用打开剪贴板、不用碰其它进程的锁，
    /// 一次调用约 0.1 µs。历史功能就是靠它做到"空闲不花代价"的。
    fn GetClipboardSequenceNumber() -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(mem: *mut c_void) -> *mut c_void;
    fn GlobalSize(mem: *mut c_void) -> usize;
    fn GlobalUnlock(mem: *mut c_void) -> i32;
    fn GlobalFree(mem: *mut c_void) -> *mut c_void;
}

/// 把文本放进剪贴板。返回是否成功（失败时调用方该告诉用户，而不是假装成功）。
pub fn set_text(text: &str) -> bool {
    set_text_inner(text, false)
}

/// Mark passwords as excluded from Windows clipboard history and cloud sync.
pub fn set_secret(text: &str) -> bool {
    set_text_inner(text, true)
}

fn set_text_inner(text: &str, secret: bool) -> bool {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let bytes = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if !open_with_retry() {
            return false;
        }
        // 从这一刻起必须保证走到 CloseClipboard，所以下面用闭包式结构收口。
        let ok = (|| {
            if EmptyClipboard() == 0 {
                return false;
            }
            if secret {
                // Windows documents these formats as history/cloud exclusion markers.
                for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
                    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                    let format = RegisterClipboardFormatW(name.as_ptr());
                    if format == 0 {
                        return false;
                    }
                    let marker = GlobalAlloc(GMEM_MOVEABLE, 4);
                    if marker.is_null() {
                        return false;
                    }
                    let ptr = GlobalLock(marker) as *mut u32;
                    if ptr.is_null() {
                        GlobalFree(marker);
                        return false;
                    }
                    *ptr = 0;
                    GlobalUnlock(marker);
                    if SetClipboardData(format, marker).is_null() {
                        GlobalFree(marker);
                        return false;
                    }
                }
            }
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if mem.is_null() {
                return false;
            }
            let dst = GlobalLock(mem);
            if dst.is_null() {
                GlobalFree(mem);
                return false;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, dst as *mut u8, bytes);
            GlobalUnlock(mem);
            // 成功后系统接管这块内存；失败则还归我们，得自己释放。
            if SetClipboardData(CF_UNICODETEXT, mem).is_null() {
                GlobalFree(mem);
                return false;
            }
            true
        })();
        CloseClipboard();
        ok
    }
}

/// 剪贴板里有文本就取出来（打包成"复制失败时的兜底展示"用）。
pub fn get_text() -> Option<String> {
    get_text_inner(false)
}

pub fn get_history_text() -> Option<String> {
    get_text_inner(true)
}

fn get_text_inner(skip_private: bool) -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        if !open_with_retry() {
            return None;
        }
        let out = (|| {
            if skip_private {
                let name: Vec<u16> = "CanIncludeInClipboardHistory"
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let format = RegisterClipboardFormatW(name.as_ptr());
                if format != 0 && IsClipboardFormatAvailable(format) != 0 {
                    let marker = GetClipboardData(format);
                    if marker.is_null() || GlobalSize(marker) < std::mem::size_of::<u32>() {
                        return None;
                    }
                    let ptr = GlobalLock(marker) as *const u32;
                    if ptr.is_null() {
                        return None;
                    }
                    let excluded = *ptr == 0;
                    GlobalUnlock(marker);
                    if excluded {
                        return None;
                    }
                }
            }
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let bytes = GlobalSize(handle);
            if bytes < std::mem::size_of::<u16>() || bytes > isize::MAX as usize {
                return None;
            }
            let src = GlobalLock(handle);
            if src.is_null() {
                return None;
            }
            // Ignore a trailing partial UTF-16 unit; never read beyond the allocation.
            let units =
                std::slice::from_raw_parts(src as *const u16, bytes / std::mem::size_of::<u16>());
            let text = decode_terminated_utf16(units);
            GlobalUnlock(handle);
            text
        })();
        CloseClipboard();
        out
    }
}

fn decode_terminated_utf16(units: &[u16]) -> Option<String> {
    let end = units.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&units[..end]))
}

/// 剪贴板是全局独占资源：别的程序正开着的时候 `OpenClipboard` 会失败。
/// 实测打开一个 Office 文档时窗口期能到几十毫秒，所以退让几次再放弃。
fn open_with_retry() -> bool {
    for attempt in 0..8 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        if attempt < 7 {
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
    false
}

/// 剪贴板的变化序号。返回 `None` 表示这次没问出来（极少数会话下会发生）。
pub fn sequence() -> Option<u32> {
    // 注意：`GetClipboardSequenceNumber` 返回 0 也是合法值（系统刚启动时），
    // 所以不能用"非 0"判断有效性；这里 `Option` 只是让调用方少一层特判。
    unsafe { Some(GetClipboardSequenceNumber()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminated_utf16_is_bounded() {
        assert_eq!(
            decode_terminated_utf16(&[0x41, 0x4e2d, 0, 0x42]),
            Some("A中".into())
        );
        assert_eq!(decode_terminated_utf16(&[0]), Some(String::new()));
        assert_eq!(decode_terminated_utf16(&[]), None);
        assert_eq!(decode_terminated_utf16(&[0x41, 0x42]), None);
        assert_eq!(decode_terminated_utf16(&[0xd800, 0]), Some("�".into()));
    }

    /// 会覆盖剪贴板的非文本格式；仅在隔离的桌面会话中手动运行。
    #[test]
    #[ignore = "modifies the system clipboard; run only in an isolated session"]
    fn round_trip_restores_the_previous_content() {
        let saved = get_text();
        let probe = "zouwu-clipboard-probe\n第二行 · with unicode ✓";
        if !set_text(probe) {
            // 剪贴板被占用（比如远程会话里没有剪贴板）→ 跳过断言，但别假装通过。
            eprintln!("clipboard unavailable; skipping");
            return;
        }
        assert_eq!(get_text().as_deref(), Some(probe));
        if let Some(text) = saved {
            assert!(set_text(&text), "restoring the original text must work");
        }
    }
}
