//! Native Windows translation window. UI Automation reads the selection without touching the clipboard.

use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use crate::translation::{self, Service};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, DrawFocusRect, DrawTextW, FillRect, GetStockObject,
    GetSysColor, GetSysColorBrush, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    COLOR_BTNFACE, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
    DEFAULT_GUI_FONT, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HFONT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use zouwu_core::config::TranslationCfg;

const ID_TRANSLATE: usize = 101;
const ID_COPY: usize = 102;
const ID_SOURCE_LABEL: usize = 104;
const ID_RESULT_LABEL: usize = 105;

const WINDOW_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

// Direct children only; combo boxes manage their own internal windows.
unsafe extern "system" fn set_font(hwnd: HWND, data: LPARAM) -> i32 {
    let (parent, regular, heading) = &*(data as *const (HWND, HFONT, HFONT));
    if GetParent(hwnd) == *parent {
        let id = GetDlgCtrlID(hwnd) as usize;
        let font = if matches!(id, ID_SOURCE_LABEL | ID_RESULT_LABEL) {
            *heading
        } else {
            *regular
        };
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    }
    1
}

unsafe fn fonts(hwnd: HWND, dpi: u32) -> (HFONT, HFONT) {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    let ok = SystemParametersInfoForDpi(
        SPI_GETNONCLIENTMETRICS,
        metrics.cbSize,
        &mut metrics as *mut _ as _,
        0,
        dpi,
    ) != 0;
    let regular = if ok {
        CreateFontIndirectW(&metrics.lfMessageFont)
    } else {
        null_mut()
    };
    metrics.lfMessageFont.lfWeight = 600;
    let heading = if ok {
        CreateFontIndirectW(&metrics.lfMessageFont)
    } else {
        null_mut()
    };
    let fallback = GetStockObject(DEFAULT_GUI_FONT) as HFONT;
    let args = (
        hwnd,
        if regular.is_null() { fallback } else { regular },
        if heading.is_null() { fallback } else { heading },
    );
    EnumChildWindows(hwnd, Some(set_font), &args as *const _ as LPARAM);
    (regular, heading)
}

unsafe fn layout(hwnd: HWND, dpi: u32) {
    for (id, x, y, w, h) in [
        (106, 24, 12, 620, 22),
        (ID_SOURCE_LABEL, 24, 46, 180, 22),
        (1, 24, 73, 624, 132),
        (107, 24, 223, 80, 20),
        (2, 24, 247, 250, 180),
        (108, 292, 223, 80, 20),
        (3, 292, 247, 145, 150),
        (ID_TRANSLATE, 524, 243, 124, 32),
        (ID_RESULT_LABEL, 24, 293, 180, 22),
        (4, 24, 320, 624, 150),
        (109, 24, 491, 480, 22),
        (ID_COPY, 524, 485, 124, 32),
    ] {
        MoveWindow(
            GetDlgItem(hwnd, id as i32),
            px(x, dpi),
            px(y, dpi),
            px(w, dpi),
            px(h, dpi),
            1,
        );
    }
}

unsafe fn delete_fonts(fonts: (HFONT, HFONT)) {
    for font in [fonts.0, fonts.1] {
        if !font.is_null() {
            DeleteObject(font);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct State {
    input: HWND,
    output: HWND,
    services: HWND,
    target: HWND,
    button: HWND,
    config: TranslationCfg,
    pending: Option<Receiver<Result<String, String>>>,
    selection: Option<Receiver<Option<String>>>,
    result: Option<String>,
    fonts: (HFONT, HFONT),
}

unsafe fn text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let written = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..written])
}

unsafe fn set_text(hwnd: HWND, value: &str) {
    SetWindowTextW(hwnd, wide(value).as_ptr());
}

unsafe fn start(state: &mut State) {
    if state.pending.is_some() {
        return;
    }
    let input = text(state.input);
    if input.trim().is_empty() {
        set_text(state.output, "请输入要翻译的文本。");
        return;
    }
    let service = SendMessageW(state.services, CB_GETCURSEL, 0, 0);
    let target = match SendMessageW(state.target, CB_GETCURSEL, 0, 0) {
        1 => Some("zh"),
        2 => Some("en"),
        _ => None,
    };
    let config = state.config.clone();
    let (tx, rx) = mpsc::channel();
    state.pending = Some(rx);
    state.result = None;
    set_text(state.output, "正在翻译……");
    EnableWindow(state.button, 0);
    thread::spawn(move || {
        let result = if service == 1 {
            let key = if config.api_key_env.trim().is_empty() {
                String::new()
            } else {
                std::env::var(&config.api_key_env).unwrap_or_default()
            };
            if !config.api_key_env.trim().is_empty() && key.is_empty() {
                Err(format!(
                    "未找到密钥环境变量 {}；本地无密钥模型可将 api_key_env 留空",
                    config.api_key_env
                ))
            } else {
                translation::translate_to(
                    &input,
                    Service::Model {
                        endpoint: &config.endpoint,
                        model: &config.model,
                        api_key: &key,
                    },
                    target,
                )
            }
        } else {
            translation::translate_to(&input, Service::MyMemory, target)
        };
        let _ = tx.send(result);
    });
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    match msg {
        WM_CTLCOLORSTATIC => {
            let dc = wparam as _;
            SetBkColor(dc, GetSysColor(COLOR_WINDOW));
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        WM_DRAWITEM if wparam == ID_TRANSLATE => {
            let item = &*(lparam as *const DRAWITEMSTRUCT);
            let disabled = item.itemState & ODS_DISABLED != 0;
            FillRect(
                item.hDC,
                &item.rcItem,
                GetSysColorBrush(if disabled {
                    COLOR_BTNFACE
                } else {
                    COLOR_HIGHLIGHT
                }),
            );
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SetTextColor(
                item.hDC,
                GetSysColor(if disabled {
                    COLOR_GRAYTEXT
                } else {
                    COLOR_HIGHLIGHTTEXT
                }),
            );
            let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _;
            let old_font = SelectObject(item.hDC, font);
            let mut rect = item.rcItem;
            if item.itemState & ODS_SELECTED != 0 {
                rect.top += 1;
            }
            DrawTextW(
                item.hDC,
                wide("翻译 (&T)").as_ptr(),
                -1,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            if item.itemState & ODS_FOCUS != 0 {
                let mut focus = item.rcItem;
                focus.left += 3;
                focus.top += 3;
                focus.right -= 3;
                focus.bottom -= 3;
                DrawFocusRect(item.hDC, &focus);
            }
            SelectObject(item.hDC, old_font);
            1
        }
        // Editing controls synchronously notify their parent: do not borrow State
        // again while a translation handler is updating a child window.
        WM_COMMAND if !ptr.is_null() && (wparam >> 16) == 0 => {
            let state = &mut *ptr;
            match wparam & 0xffff {
                ID_TRANSLATE => start(state),
                ID_COPY => {
                    if let Some(result) = &state.result {
                        if !crate::clipboard::set_text(result) {
                            set_text(state.output, "复制失败：剪贴板正被占用。");
                        }
                    }
                }
                _ => {}
            }
            0
        }
        WM_TIMER if !ptr.is_null() => {
            let state = &mut *ptr;
            if let Some(selection) = state.selection.as_ref().and_then(|rx| match rx.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
                Err(mpsc::TryRecvError::Empty) => None,
            }) {
                state.selection = None;
                if let Some(selected) =
                    selection.filter(|_| text(state.input).is_empty() && state.pending.is_none())
                {
                    set_text(state.input, &selected);
                    start(state);
                }
            }
            if let Some(result) = state.pending.as_ref().and_then(|rx| match rx.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("翻译线程意外退出".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            }) {
                state.pending = None;
                EnableWindow(state.button, 1);
                match result {
                    Ok(value) => {
                        set_text(state.output, &value);
                        state.result = Some(value);
                    }
                    Err(error) => {
                        set_text(state.output, &format!("翻译失败：{error}"));
                        state.result = None;
                    }
                }
            }
            0
        }
        WM_DPICHANGED if !ptr.is_null() => {
            let dpi = (wparam & 0xffff) as u32;
            let rect = &*(lparam as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout(hwnd, dpi);
            let state = &mut *ptr;
            let old = state.fonts;
            state.fonts = fonts(hwnd, dpi);
            delete_fonts(old);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY if !ptr.is_null() => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let state = Box::from_raw(ptr);
            delete_fonts(state.fonts);
            drop(state);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn child(parent: HWND, class: &str, label: &str, style: u32, id: usize) -> HWND {
    CreateWindowExW(
        if class == "EDIT" { WS_EX_CLIENTEDGE } else { 0 },
        wide(class).as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        0,
        0,
        0,
        0,
        parent,
        id as _,
        GetModuleHandleW(null()),
        null(),
    )
}

unsafe fn window_icon() -> HICON {
    // The GNU build has no icon resource; retain this class icon for the process lifetime.
    static ICON: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *ICON.get_or_init(|| {
        let ico = crate::install::ICON_BYTES;
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let Some(entry) = ico[6..]
            .chunks_exact(16)
            .take(count)
            .find(|e| e[0] == 32 && e[1] == 32)
        else {
            return 0;
        };
        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        let Some(image) = ico.get(offset..offset.saturating_add(size)) else {
            return 0;
        };
        CreateIconFromResourceEx(image.as_ptr(), image.len() as u32, 1, 0x00030000, 0, 0, 0)
            as usize
    }) as HICON
}

unsafe fn run(config: TranslationCfg) -> Result<(), String> {
    // ponytail: a slow UIA provider may outlive the window; isolate it instead of blocking the GUI.
    let (selection_tx, selection_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = selection_tx.send(crate::selection_windows::selected_text());
    });
    let (selected, selection) =
        match selection_rx.recv_timeout(std::time::Duration::from_millis(300)) {
            Ok(value) => (value, None),
            Err(mpsc::RecvTimeoutError::Timeout) => (None, Some(selection_rx)),
            Err(mpsc::RecvTimeoutError::Disconnected) => (None, None),
        };
    let instance = GetModuleHandleW(null());
    let class = wide("ZouwuTranslationWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: window_icon(),
        hbrBackground: (COLOR_WINDOW + 1) as _,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    RegisterClassW(&wc); // The class can already exist after reopening the window.
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("驺吾翻译").as_ptr(),
        WINDOW_STYLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        690,
        520,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err("创建翻译窗口失败".into());
    }
    let dpi = match GetDpiForWindow(hwnd) {
        0 => 96,
        value => value,
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: px(672, dpi),
        bottom: px(541, dpi),
    };
    AdjustWindowRectExForDpi(&mut rect, WINDOW_STYLE, 0, 0, dpi);
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        rect.right - rect.left,
        rect.bottom - rect.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    child(
        hwnd,
        "STATIC",
        &format!("选中文本后按 {}，或在下方输入内容", config.hotkey),
        0,
        106,
    );
    child(hwnd, "STATIC", "原文", 0, ID_SOURCE_LABEL);
    let input = child(
        hwnd,
        "EDIT",
        "",
        WS_TABSTOP
            | WS_VSCROLL
            | ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | ES_WANTRETURN as u32,
        1,
    );
    child(hwnd, "STATIC", "翻译服务", 0, 107);
    let services = child(
        hwnd,
        "COMBOBOX",
        "",
        WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        2,
    );
    for item in ["免费 MyMemory（英↔中）", "自定义模型"] {
        SendMessageW(services, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
    }
    SendMessageW(
        services,
        CB_SETCURSEL,
        usize::from(config.service.eq_ignore_ascii_case("model")),
        0,
    );
    child(hwnd, "STATIC", "目标语言", 0, 108);
    let target = child(
        hwnd,
        "COMBOBOX",
        "",
        WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        3,
    );
    for item in ["自动", "中文", "English"] {
        SendMessageW(target, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
    }
    SendMessageW(target, CB_SETCURSEL, 0, 0);
    let button = child(
        hwnd,
        "BUTTON",
        "翻译 (&T)",
        WS_TABSTOP | BS_OWNERDRAW as u32,
        ID_TRANSLATE,
    );
    child(
        hwnd,
        "BUTTON",
        "复制译文",
        WS_TABSTOP | BS_PUSHBUTTON as u32,
        ID_COPY,
    );
    child(hwnd, "STATIC", "译文", 0, ID_RESULT_LABEL);
    let output = child(
        hwnd,
        "EDIT",
        "",
        WS_TABSTOP | WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_READONLY as u32,
        4,
    );
    child(
        hwnd,
        "STATIC",
        "内容会发送给所选服务，请勿提交敏感信息。",
        0,
        109,
    );
    layout(hwnd, dpi);
    let window_fonts = fonts(hwnd, dpi);
    let state = Box::new(State {
        input,
        output,
        services,
        target,
        button,
        config,
        pending: None,
        selection,
        result: None,
        fonts: window_fonts,
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    SetTimer(hwnd, 1, 100, None);
    if let Some(selected) = &selected {
        set_text(input, selected);
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(input);
    if selected.is_some() {
        start(&mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State));
    }
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if IsDialogMessageW(hwnd, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

pub fn open(config: TranslationCfg) {
    thread::spawn(move || {
        if let Err(error) = unsafe { run(config) } {
            log::warn!("translation window: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::px;

    #[test]
    fn embedded_icon_loads() {
        assert!(!unsafe { super::window_icon() }.is_null());
    }

    #[test]
    fn layout_scales_with_dpi() {
        assert_eq!(px(24, 96), 24);
        assert_eq!(px(24, 120), 30);
        assert_eq!(px(24, 144), 36);
    }
}
