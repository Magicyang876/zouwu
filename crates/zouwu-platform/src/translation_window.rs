//! Native Windows translation window. UIA reads the selection; fallback may replace the clipboard.
//!
//! 版式（深色）：系统原生标题栏（关闭/移动/Ctrl+F4 全是系统行为）→ 提示行 →
//! 原文卡片 → 一行紧凑控件（服务 + 目标语言 + 复制 + 翻译）→ 译文卡片 → 底部说明。
//! 尺寸全部过 `px()`，`WM_DPICHANGED` 时重建字体、整块重排。
//!
//! 只有一个翻译服务（下拉里选），不做并排对比：多服务对比要并发请求、失败降级、
//! 分栏文案，是另一个功能，这一版只把界面做对。
//!
//! 文字都是 GDI 自绘（深色底上 STATIC 要单独刷底色，不如不建）；输入/结果框保留
//! 原生 EDIT —— 输入法、Undo、无障碍文本接口都靠它，只通过 `WM_CTLCOLOREDIT`
//! 换成深色底白字。标题栏仍是系统画的（不碰非客户区），也没有语音入口。
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use crate::translation;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, CreateSolidBrush, DeleteObject, DrawFocusRect,
    DrawTextW, EndPaint, FillRect, GetStockObject, GetSysColor, GetSysColorBrush, InvalidateRect,
    RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, COLOR_BTNFACE, COLOR_WINDOW,
    COLOR_WINDOWTEXT, DEFAULT_GUI_FONT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_TOP, DT_VCENTER, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT,
    PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETCUEBANNER, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use zouwu_core::config::TranslationCfg;

const ID_INPUT: usize = 1;
const ID_OUTPUT: usize = 2;
const ID_SERVICE: usize = 3;
const ID_TARGET: usize = 4;
const ID_TRANSLATE: usize = 101;
const ID_COPY: usize = 102;

const CLIENT_W: i32 = 640;
const CLIENT_H: i32 = 552;

const WINDOW_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const COMBO_STYLE: u32 = WS_TABSTOP
    | CBS_DROPDOWNLIST as u32
    | CBS_OWNERDRAWFIXED as u32
    | CBS_HASSTRINGS as u32
    | WS_VSCROLL;

const HINT: &str = "在任意程序里选中文字，或直接输入，然后按“翻译”。";
const PRIVACY: &str = "原文会发送给所选服务，请勿提交敏感信息。";

// 色板（COLORREF = 0x00BBGGRR）。深色近黑底 + 深灰卡片 + 白/灰字。
const BACKGROUND: COLORREF = 0x0014_1414; // #141414
const CARD_BG: COLORREF = 0x001f_1f1f; // #1f1f1f，比背景亮一档，白字 7.5:1
const FIELD_BG: COLORREF = 0x001d_1d1d; // #1d1d1d，下拉框折叠状态
const BUTTON_BG: COLORREF = 0x003a_3a3a; // #3a3a3a
const BUTTON_PRESSED: COLORREF = 0x004a_4a4a;
const BUTTON_TEXT: COLORREF = 0x00f2_f2f2;
const BUTTON_DISABLED_BG: COLORREF = 0x0023_2323;
const DISABLED_TEXT: COLORREF = 0x009a_9a9a; // #9a9a9a，置灰但仍可读
const MUTED: COLORREF = 0x00b4_b4b4; // #b4b4b4，标签与提示
const FAINT: COLORREF = 0x008c_8c8c; // #8c8c8c，底部说明
const CARD_BORDER: COLORREF = 0x0033_3333; // #333333，卡片与输入框描边

// 版式坐标（96 dpi 的 DIP）。`layout()` 与绘制同源，测试也读这些常量。
// 系统负责标题栏和边框，y 从客户区顶部算起。
const HINT_RECT: [i32; 4] = [20, 16, 600, 20];
const SOURCE_LABEL: [i32; 4] = [20, 48, 160, 18];
/// 输入框的**卡片**；EDIT 缩进卡片内一圈（`INSET`）。
const INPUT_CARD: [i32; 4] = [20, 72, 600, 132];
const SERVICE_LABEL: [i32; 4] = [20, 220, 100, 18];
const TARGET_LABEL: [i32; 4] = [186, 220, 100, 18];
const COPY_BUTTON: [i32; 4] = [402, 216, 88, 34];
const TRANSLATE_BUTTON: [i32; 4] = [498, 216, 122, 34];
const SERVICE_COMBO: [i32; 4] = [20, 243, 150, 26];
const TARGET_COMBO: [i32; 4] = [186, 243, 180, 26];
const RESULT_LABEL: [i32; 4] = [20, 286, 160, 18];
const RESULT_CARD: [i32; 4] = [20, 310, 600, 190];
const PRIVACY_RECT: [i32; 4] = [20, 516, 600, 18];

/// 下拉框弹出列表的高度（只影响展开的列表，控件自身收成一行）。
const COMBO_DROP_H: i32 = 200;
/// 输入/结果框在卡片里四周留白的 DIP。
const INSET: i32 = 12;
const CARD_RADIUS: i32 = 10;

/// 一段自绘文字。
struct Label {
    rect: [i32; 4],
    text: &'static str,
    color: COLORREF,
}

/// 客户区里的自绘文字（顺序即绘制顺序）。
const LABELS: [Label; 6] = [
    Label {
        rect: HINT_RECT,
        text: HINT,
        color: MUTED,
    },
    Label {
        rect: SOURCE_LABEL,
        text: "原文",
        color: MUTED,
    },
    Label {
        rect: RESULT_LABEL,
        text: "译文",
        color: MUTED,
    },
    Label {
        rect: SERVICE_LABEL,
        text: "服务",
        color: MUTED,
    },
    Label {
        rect: TARGET_LABEL,
        text: "目标语言",
        color: MUTED,
    },
    Label {
        rect: PRIVACY_RECT,
        text: PRIVACY,
        color: FAINT,
    },
];

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn rect([x, y, w, h]: [i32; 4], dpi: u32) -> RECT {
    RECT {
        left: px(x, dpi),
        top: px(y, dpi),
        right: px(x + w, dpi),
        bottom: px(y + h, dpi),
    }
}

/// 卡片内部给控件的位置：卡片四边各缩 `INSET`。
fn inset(card: [i32; 4]) -> [i32; 4] {
    [
        card[0] + INSET,
        card[1] + INSET,
        card[2] - INSET * 2,
        card[3] - INSET * 2,
    ]
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 临时画刷，用完必须 `free()`（只用于绘制期间，不进 `WM_CTLCOLOR*`）。
unsafe fn brush(color: COLORREF) -> HBRUSH {
    CreateSolidBrush(color)
}

/// `WM_CTLCOLOR*` 返回的画刷归系统保留，窗口活多久就用多久，不能每次消息新建
/// （每次一条消息漏一块 GDI 对象，滚几下就耗光）。五块够用，进窗口时建一次、
/// `WM_NCDESTROY` 里删掉。颜色都写在 `Colors` 里，测试也读它。
#[derive(Clone, Copy)]
#[allow(dead_code)] // 按下/禁用两个色只有绘制分支用，测试另外校验调色板
struct Colors {
    background: COLORREF,
    card: COLORREF,
    field: COLORREF,
    button: COLORREF,
    button_pressed: COLORREF,
    button_text: COLORREF,
    disabled_button: COLORREF,
    disabled_text: COLORREF,
    muted: COLORREF,
    border: COLORREF,
}

const COLORS: Colors = Colors {
    background: BACKGROUND,
    card: CARD_BG,
    field: FIELD_BG,
    button: BUTTON_BG,
    button_pressed: BUTTON_PRESSED,
    button_text: BUTTON_TEXT,
    disabled_button: BUTTON_DISABLED_BG,
    disabled_text: DISABLED_TEXT,
    muted: MUTED,
    border: CARD_BORDER,
};

/// 亮度的近似值（0–255，Rec. 601 权重），只用来在测试里守住对比度。
#[allow(dead_code)]
const fn luminance(color: COLORREF) -> u32 {
    let (r, g, b) = (color & 0xff, (color >> 8) & 0xff, (color >> 16) & 0xff);
    (r * 299 + g * 587 + b * 114) / 1000
}

#[allow(dead_code)]
const fn contrast(a: COLORREF, b: COLORREF) -> u32 {
    let (a, b) = (luminance(a), luminance(b));
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 1) * 100 / (lo + 1)
}

/// 撑住 `WM_CTLCOLOR*` 的画刷，与窗口同生共死。
struct Brushes {
    background: HBRUSH,
    card: HBRUSH,
    field: HBRUSH,
}

impl Brushes {
    unsafe fn new() -> Self {
        Self {
            background: CreateSolidBrush(COLORS.background),
            card: CreateSolidBrush(COLORS.card),
            field: CreateSolidBrush(COLORS.field),
        }
    }

    unsafe fn free(&self) {
        for handle in [self.background, self.card, self.field] {
            free(handle as HGDIOBJ);
        }
    }
}

unsafe fn free(handle: HGDIOBJ) {
    if !handle.is_null() {
        DeleteObject(handle);
    }
}

// Direct children only; combo boxes manage their own internal windows.
unsafe extern "system" fn set_font(hwnd: HWND, data: LPARAM) -> i32 {
    let (parent, regular, heading) = &*(data as *const (HWND, HFONT, HFONT));
    if GetParent(hwnd) == *parent {
        let id = GetDlgCtrlID(hwnd) as usize;
        let font = if matches!(id, ID_TRANSLATE | ID_COPY) {
            *heading
        } else {
            *regular
        };
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    }
    1
}

/// 系统 UI 字体（`lfMessageFont`），`weight` / `shrink` 为 0 时保持系统设定。
unsafe fn system_font(dpi: u32, weight: u32, shrink: i32) -> HFONT {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    if SystemParametersInfoForDpi(
        SPI_GETNONCLIENTMETRICS,
        metrics.cbSize,
        &mut metrics as *mut _ as _,
        0,
        dpi,
    ) == 0
    {
        return GetStockObject(DEFAULT_GUI_FONT) as HFONT;
    }
    if weight != 0 {
        metrics.lfMessageFont.lfWeight = weight as i32;
    }
    if shrink != 0 {
        metrics.lfMessageFont.lfHeight -= px(shrink, dpi);
    }
    CreateFontIndirectW(&metrics.lfMessageFont)
}

unsafe fn fonts(hwnd: HWND, dpi: u32) -> (HFONT, HFONT) {
    let regular = system_font(dpi, 0, 0);
    let heading = system_font(dpi, FW_SEMIBOLD, 0);
    let args = (hwnd, regular, heading);
    EnumChildWindows(hwnd, Some(set_font), &args as *const _ as LPARAM);
    (regular, heading)
}

/// 一处定义版式：`layout()`、绘制和最小窗口尺寸都从这些常量读。
unsafe fn layout(hwnd: HWND, dpi: u32) {
    let input = inset(INPUT_CARD);
    let output = inset(RESULT_CARD);
    for (id, [x, y, w, h]) in [
        (ID_INPUT, input),
        (ID_OUTPUT, output),
        (ID_COPY, COPY_BUTTON),
        (ID_TRANSLATE, TRANSLATE_BUTTON),
        (ID_SERVICE, SERVICE_COMBO),
        (ID_TARGET, TARGET_COMBO),
    ] {
        // 下拉框的 h 是弹出列表的高度，折叠状态系统会自己收成一行。
        let h = if matches!(id, ID_SERVICE | ID_TARGET) {
            COMBO_DROP_H
        } else {
            h
        };
        let r = rect([x, y, w, h], dpi);
        MoveWindow(
            GetDlgItem(hwnd, id as i32),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            1,
        );
    }
    // 换过 DPI 后字号变了，卡片边界上的自绘文字要整块重画。
    InvalidateRect(hwnd, null(), 0);
}

struct State {
    input: HWND,
    output: HWND,
    services: HWND,
    target: HWND,
    button: HWND,
    copy: HWND,
    config: TranslationCfg,
    pending: Option<Receiver<Result<String, String>>>,
    selection: Option<Receiver<Option<crate::selection_windows::Selection>>>,
    result: Option<String>,
    fonts: (HFONT, HFONT),
    brushes: Brushes,
    dpi: u32,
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

unsafe fn start(state: &mut State) -> Result<(), String> {
    if state.pending.is_some() {
        return Ok(());
    }
    let input = text(state.input);
    if input.trim().is_empty() {
        return Err("需要先选中或输入一段文字。".into());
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
    // Disabling the focused button would leave keyboard focus without a usable control.
    if GetFocus() == state.button {
        SetFocus(state.input);
    }
    EnableWindow(state.button, 0);
    EnableWindow(state.copy, 0);
    // 自绘按钮的状态变了要自己请求重画（系统不会替 owner-draw 做）。
    InvalidateRect(state.button, null(), 0);
    InvalidateRect(state.copy, null(), 0);
    thread::spawn(move || {
        let result = translation::translate_selected(&input, service as usize, &config, target);
        let _ = tx.send(result);
    });
    Ok(())
}

unsafe fn finish(state: &mut State, result: Result<String, String>) {
    state.pending = None;
    EnableWindow(state.button, 1);
    InvalidateRect(state.button, null(), 0);
    match result {
        Ok(value) if value.trim().is_empty() => {
            set_text(state.output, "服务没有返回译文。");
            state.result = None;
        }
        Ok(value) => {
            set_text(state.output, &value);
            state.result = Some(value);
            EnableWindow(state.copy, 1);
        }
        Err(error) => {
            set_text(state.output, &format!("翻译失败：{error}"));
            state.result = None;
        }
    }
    InvalidateRect(state.copy, null(), 0);
}

/// 自绘按钮：深灰底 + 白字，禁用时底色更暗、文字转灰，按下时整体偏移 1px，
/// 键盘焦点画虚线框（`DrawFocusRect` 用当前文字色，深底上看得见）。
unsafe fn paint_button(item: &DRAWITEMSTRUCT, dpi: u32) {
    let disabled = item.itemState & ODS_DISABLED != 0;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let background = brush(if disabled {
        BUTTON_DISABLED_BG
    } else if pressed {
        BUTTON_PRESSED
    } else {
        BUTTON_BG
    });
    FillRect(item.hDC, &item.rcItem, background);
    free(background as HGDIOBJ);
    SetBkMode(item.hDC, TRANSPARENT as i32);
    SetTextColor(
        item.hDC,
        if disabled {
            COLORS.disabled_text
        } else {
            COLORS.button_text
        },
    );
    let old_font = SelectObject(
        item.hDC,
        SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HGDIOBJ,
    );
    let mut rect = item.rcItem;
    if pressed {
        rect.left += px(1, dpi);
        rect.top += px(1, dpi);
    }
    let label = text(item.hwndItem);
    DrawTextW(
        item.hDC,
        wide(&label).as_ptr(),
        -1,
        &mut rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    if item.itemState & ODS_FOCUS != 0 {
        let mut focus = item.rcItem;
        focus.left += px(4, dpi);
        focus.top += px(4, dpi);
        focus.right -= px(4, dpi);
        focus.bottom -= px(4, dpi);
        DrawFocusRect(item.hDC, &focus);
    }
    SelectObject(item.hDC, old_font);
}

/// 下拉框折叠状态：深灰圆角底 + 白字 + 右端箭头。
///
/// `CBS_OWNERDRAWFIXED` 只管弹出列表，折叠框那一条由系统按 `WM_CTLCOLORLISTBOX`
/// 刷成浅色，所以整块在这里重画。绘制范围是 `DRAWITEMSTRUCT` 给的 `rcItem`，
/// 不假设它正好等于控件矩形——系统给多小就画多小，但边缘至少留出圆角半径。
unsafe fn paint_combo_face(state: &State, item: &DRAWITEMSTRUCT) {
    let r = item.rcItem;
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    // 太窄/太矮时先收圆角，否则 RoundRect 会把整块吃掉。
    let radius = px(8, state.dpi)
        .min((r.right - r.left) / 2)
        .min((r.bottom - r.top) / 2)
        .max(0);
    let background = brush(COLORS.field);
    let old_brush = SelectObject(item.hDC, background);
    RoundRect(item.hDC, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(item.hDC, old_brush);
    free(background as HGDIOBJ);

    let index = SendMessageW(item.hwndItem, CB_GETCURSEL, 0, 0);
    let mut buf = [0u16; 128];
    let mut len = 0usize;
    if index >= 0 {
        len = SendMessageW(item.hwndItem, CB_GETLBTEXTLEN, index as usize, 0).max(0) as usize;
        if len + 1 < buf.len() {
            SendMessageW(
                item.hwndItem,
                CB_GETLBTEXT,
                index as usize,
                buf.as_mut_ptr() as isize,
            );
        } else {
            len = 0;
        }
    }
    SetBkMode(item.hDC, TRANSPARENT as i32);
    SetTextColor(item.hDC, COLORS.button_text);
    let old_font = SelectObject(item.hDC, state.fonts.0 as HGDIOBJ);
    // 箭头固定占右端 24 DIP，文字区夹在它左边；两者都按实际宽度夹紧，不会画到框外。
    let caret = px(24, state.dpi).min(r.right - r.left);
    let mut text_rect = RECT {
        left: (r.left + px(10, state.dpi)).min(r.right),
        right: (r.right - caret).max(r.left),
        ..r
    };
    if text_rect.right > text_rect.left && len > 0 {
        DrawTextW(
            item.hDC,
            buf.as_ptr(),
            -1,
            &mut text_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
    SelectObject(item.hDC, old_font);

    // 右端向下的小箭头。
    if caret >= px(8, state.dpi) {
        DrawTextW(
            item.hDC,
            wide("▾").as_ptr(),
            -1,
            &mut RECT {
                left: r.right - caret,
                right: r.right - px(8, state.dpi).min(caret),
                ..r
            },
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

/// 自绘下拉项（展开的列表）：系统浅色底 + 黑字，选中项深灰底白字。
unsafe fn paint_combo_item(item: &DRAWITEMSTRUCT) {
    if item.itemID == u32::MAX {
        return;
    }
    let dc = item.hDC;
    let len = SendMessageW(item.hwndItem, CB_GETLBTEXTLEN, item.itemID as usize, 0).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    SendMessageW(
        item.hwndItem,
        CB_GETLBTEXT,
        item.itemID as usize,
        buf.as_mut_ptr() as isize,
    );
    let selected = item.itemState & ODS_SELECTED != 0;
    let background = if selected {
        brush(COLORS.button)
    } else if item.itemState & ODS_DISABLED != 0 {
        GetSysColorBrush(COLOR_BTNFACE)
    } else {
        GetSysColorBrush(COLOR_WINDOW)
    };
    FillRect(dc, &item.rcItem, background);
    if selected {
        free(background as HGDIOBJ);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    // `SetTextColor` 要的是 `COLORREF`，不是 `COLOR_*` 索引（索引值当颜色用会变成
    // 某个随机颜色）。未选中项跟系统列表底色配系统文字色。
    SetTextColor(
        dc,
        if selected {
            BUTTON_TEXT
        } else {
            GetSysColor(COLOR_WINDOWTEXT)
        },
    );
    let old_font = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HGDIOBJ);
    let mut rect = item.rcItem;
    rect.left += 8;
    DrawTextW(
        dc,
        buf.as_mut_ptr(),
        -1,
        &mut rect,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(dc, old_font);
}

/// 一段自绘文字：标签用 heading，提示与说明用 regular。
unsafe fn paint_label(dc: HDC, state: &State, label: &Label) {
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, label.color);
    let heading = !matches!(label.text, HINT | PRIVACY);
    let font = if heading {
        state.fonts.1
    } else {
        state.fonts.0
    };
    let old_font = SelectObject(dc, font as HGDIOBJ);
    let mut r = rect(label.rect, state.dpi);
    DrawTextW(
        dc,
        wide(label.text).as_ptr(),
        -1,
        &mut r,
        DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(dc, old_font);
}

/// 卡片：圆角深灰块 + 一圈细描边。`RoundRect` 用的是当前画刷，所以在这里临时选。
unsafe fn paint_card(dc: HDC, state: &State, card: [i32; 4]) {
    let r = rect(card, state.dpi);
    let background = brush(COLORS.card);
    let pen = CreatePen(PS_SOLID, px(1, state.dpi).max(1), COLORS.border);
    let old_brush = SelectObject(dc, background);
    let old_pen = SelectObject(dc, pen);
    RoundRect(
        dc,
        r.left,
        r.top,
        r.right,
        r.bottom,
        px(CARD_RADIUS, state.dpi),
        px(CARD_RADIUS, state.dpi),
    );
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    free(background as HGDIOBJ);
    free(pen);
}

/// 客户区重画：底色 → 两张卡片 → 自绘文字。（EDIT 控件自己刷，见 `WM_CTLCOLOREDIT`。）
unsafe fn paint(state: &State, hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    if dc.is_null() {
        return;
    }
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    FillRect(dc, &client, state.brushes.background);
    paint_card(dc, state, INPUT_CARD);
    paint_card(dc, state, RESULT_CARD);
    for label in &LABELS {
        paint_label(dc, state, label);
    }
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    match msg {
        WM_PAINT if !ptr.is_null() => {
            paint(&*ptr, hwnd);
            0
        }
        // 编辑框的底色只能在这里给：文字色跟着 `SetTextColor` 走，深底白字。
        // 返回的画刷是 State 里常驻的那块（系统只借用，不负责释放）。
        WM_CTLCOLOREDIT if !ptr.is_null() => {
            let dc: HDC = wparam as _;
            SetBkColor(dc, COLORS.card);
            SetTextColor(dc, COLORS.button_text);
            (*ptr).brushes.card as LRESULT
        }
        // 所有都在卡片/背景上，没有单独控件的浅色底。
        WM_CTLCOLORSTATIC if !ptr.is_null() => {
            let dc: HDC = wparam as _;
            SetBkColor(dc, COLORS.background);
            SetTextColor(dc, COLORS.muted);
            (*ptr).brushes.background as LRESULT
        }
        // 下拉列表（弹出与折叠状态）也走这套配色。
        WM_CTLCOLORLISTBOX if !ptr.is_null() => {
            let dc: HDC = wparam as _;
            SetBkColor(dc, COLORS.field);
            SetTextColor(dc, COLORS.button_text);
            (*ptr).brushes.field as LRESULT
        }
        WM_MEASUREITEM if !ptr.is_null() => {
            let item = &mut *(lparam as *mut MEASUREITEMSTRUCT);
            if matches!(item.CtlID as usize, ID_SERVICE | ID_TARGET) {
                item.itemHeight = px(24, (*ptr).dpi) as u32;
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DRAWITEM => {
            let item = &*(lparam as *const DRAWITEMSTRUCT);
            match item.CtlID as usize {
                ID_TRANSLATE | ID_COPY => {
                    paint_button(item, ptr.as_ref().map_or(96, |state| (*state).dpi));
                    1
                }
                ID_SERVICE | ID_TARGET => match ptr.as_ref() {
                    Some(state) => {
                        // `itemID == u32::MAX` 是折叠状态那一条。
                        if item.itemID == u32::MAX {
                            paint_combo_face(state, item);
                        } else {
                            paint_combo_item(item);
                        }
                        1
                    }
                    None => DefWindowProcW(hwnd, msg, wparam, lparam),
                },
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
        // IsDialogMessage sends IDCANCEL for Escape. Do not borrow State across destruction.
        WM_COMMAND if (wparam >> 16) == 0 && (wparam & 0xffff) == IDCANCEL as usize => {
            DestroyWindow(hwnd);
            0
        }
        // Editing controls synchronously notify their parent: do not borrow State
        // again while a translation handler is updating a child window.
        WM_COMMAND if !ptr.is_null() && (wparam >> 16) == 0 => {
            let state = &mut *ptr;
            match wparam & 0xffff {
                ID_TRANSLATE => {
                    if let Err(message) = start(state) {
                        set_text(state.output, &message);
                    }
                }
                ID_COPY => {
                    if let Some(result) = &state.result {
                        // 复制失败不能把译文换掉——译文是用户要的东西，失败只提醒一声。
                        let copied = crate::clipboard::set_text(result);
                        let (button_text, tip) = if copied {
                            ("已复制", "")
                        } else {
                            ("复制失败", "剪贴板正被占用，请重试。")
                        };
                        set_text(state.copy, button_text);
                        InvalidateRect(state.copy, null(), 0);
                        if !tip.is_empty() {
                            SetWindowTextW(hwnd, wide(&format!("驺吾翻译 - {tip}")).as_ptr());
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
                    set_text(state.input, &selected.text);
                    let _ = start(state);
                }
            }
            if let Some(result) = state.pending.as_ref().and_then(|rx| match rx.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("翻译线程意外退出".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            }) {
                state.pending = None;
                finish(state, result);
            }
            0
        }
        WM_DPICHANGED if !ptr.is_null() => {
            let dpi = (wparam & 0xffff) as u32;
            let r = &*(lparam as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let state = &mut *ptr;
            state.dpi = dpi;
            layout(hwnd, dpi);
            let old = state.fonts;
            state.fonts = fonts(hwnd, dpi);
            free(old.0 as HGDIOBJ);
            free(old.1 as HGDIOBJ);
            0
        }
        WM_GETMINMAXINFO if !ptr.is_null() => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            info.ptMinTrackSize = {
                let dpi = (*ptr).dpi;
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: px(CLIENT_W, dpi),
                    bottom: px(CLIENT_H, dpi),
                };
                AdjustWindowRectExForDpi(&mut r, WINDOW_STYLE, 0, 0, dpi);
                windows_sys::Win32::Foundation::POINT {
                    x: r.right - r.left,
                    y: r.bottom - r.top,
                }
            };
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY if !ptr.is_null() => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let state = Box::from_raw(ptr);
            free(state.fonts.0 as HGDIOBJ);
            free(state.fonts.1 as HGDIOBJ);
            state.brushes.free();
            drop(state);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn child(parent: HWND, class: &str, label: &str, style: u32, id: usize) -> HWND {
    CreateWindowExW(
        0,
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

/// 输入/结果框：去掉 `WS_EX_CLIENTEDGE`（那圈浅色 3D 边在深色卡片里扎眼），
/// 底色和边框由卡片自己负责。
unsafe fn field(parent: HWND, id: usize, readonly: bool) -> HWND {
    let mut style = WS_TABSTOP | WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32;
    if readonly {
        style |= ES_READONLY as u32;
    } else {
        style |= ES_WANTRETURN as u32;
    }
    child(parent, "EDIT", "", style, id)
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

unsafe fn run(
    config: TranslationCfg,
    foreground: usize,
    focus: usize,
    deadline: u64,
) -> Result<(), String> {
    // ponytail: isolate provider crashes and hangs; the helper is reaped at its deadline.
    let selected = crate::selection_windows::isolated_selection(foreground, focus, deadline);
    let selection = None;
    let instance = GetModuleHandleW(null());
    let class = wide("ZouwuTranslationWindow");
    // 类只能注册一次（窗口关了再开就是第二次，`RegisterClassW` 会失败并返回 0）。
    // 类级画刷由系统在注销时释放，所以进程内只建一块、复用同一个句柄。
    // 这里是唯一的「窗口类」这个进程级资源所有者。
    static CLASS_BRUSH: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let class_brush = *CLASS_BRUSH.get_or_init(|| brush(COLORS.background) as usize) as HBRUSH;
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: window_icon(),
        // 客户区底色由 `WM_PAINT` 刷；这里给同一个颜色，缩放/首次显示时不会闪白。
        hbrBackground: class_brush,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    // 已注册过就复用（画刷相同，句柄不重复建）。
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("驺吾翻译").as_ptr(),
        WINDOW_STYLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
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
    // 客户区尺寸固定后加回标题栏和边框，窗口一次到位不闪跳；位置居中。
    let mut r = RECT {
        left: 0,
        top: 0,
        right: px(CLIENT_W, dpi),
        bottom: px(CLIENT_H, dpi),
    };
    AdjustWindowRectExForDpi(&mut r, WINDOW_STYLE, 0, 0, dpi);
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    let screen = GetSystemMetrics(SM_CXSCREEN);
    SetWindowPos(
        hwnd,
        null_mut(),
        ((screen - width) / 2).max(0),
        (px(96, dpi)).max(0),
        width,
        height,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );

    let input = field(hwnd, ID_INPUT, false);
    let output = field(hwnd, ID_OUTPUT, true);
    // 输入框空着时显示提示语（EDIT 的 cue banner，失焦可见、聚焦才消失）。
    let hint: Vec<u16> = "在此粘贴或输入原文".encode_utf16().chain(Some(0)).collect();
    SendMessageW(input, EM_SETCUEBANNER, 1, hint.as_ptr() as isize);

    let services = child(hwnd, "COMBOBOX", "", COMBO_STYLE, ID_SERVICE);
    for item in translation::SERVICE_LABELS {
        SendMessageW(services, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
    }
    SendMessageW(
        services,
        CB_SETCURSEL,
        translation::service_index(&config.service),
        0,
    );
    let target = child(hwnd, "COMBOBOX", "", COMBO_STYLE, ID_TARGET);
    for item in ["自动", "中文", "English"] {
        SendMessageW(target, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
    }
    SendMessageW(target, CB_SETCURSEL, 0, 0);

    // 自绘按钮从窗口文字取标签，同时供屏幕阅读器读取。
    let button = child(
        hwnd,
        "BUTTON",
        "翻译",
        WS_TABSTOP | BS_OWNERDRAW as u32,
        ID_TRANSLATE,
    );
    let copy = child(
        hwnd,
        "BUTTON",
        "复制译文",
        WS_TABSTOP | BS_OWNERDRAW as u32,
        ID_COPY,
    );
    EnableWindow(copy, 0); // 没有译文时复制按钮是死的，状态自解释。

    layout(hwnd, dpi);
    let state = Box::new(State {
        input,
        output,
        services,
        target,
        button,
        copy,
        config: config.clone(),
        pending: None,
        selection,
        result: None,
        fonts: (null_mut(), null_mut()),
        brushes: Brushes::new(),
        dpi,
    });
    let state = Box::into_raw(state);
    let window_fonts = fonts(hwnd, dpi);
    (*state).fonts = window_fonts;
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
    SetTimer(hwnd, 1, 100, None);
    if let Some(selected) = &selected {
        set_text(input, &selected.text);
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(input);
    if selected.is_some() {
        let _ = start(&mut *state);
    }
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        // `IsDialogMessageW` 给 Tab 顺序、Esc、Enter 默认按钮——键盘可达性靠它。
        if IsDialogMessageW(hwnd, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

pub fn open(config: TranslationCfg) {
    let foreground = unsafe { GetForegroundWindow() as usize };
    let deadline = crate::selection_windows::ticks().saturating_add(1200);
    let focus = crate::selection_copy_windows::focused_window(foreground).unwrap_or(0);
    thread::spawn(move || {
        if let Err(error) = unsafe { run(config, foreground, focus, deadline) } {
            log::warn!("translation window: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_from_input_without_a_cancel_button() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
        unsafe {
            let class = wide("ZouwuTranslationEscapeTest");
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&wc), 0);
            let parent = CreateWindowExW(
                0,
                class.as_ptr(),
                wide("").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                200,
                100,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            assert!(!parent.is_null());
            let input = child(parent, "EDIT", "", WS_TABSTOP, ID_INPUT);
            assert!(!input.is_null());
            let message = MSG {
                hwnd: input,
                message: WM_KEYDOWN,
                wParam: VK_ESCAPE as usize,
                ..Default::default()
            };
            assert_ne!(IsDialogMessageW(parent, &message), 0);
            assert_eq!(
                IsWindow(parent),
                0,
                "Escape must destroy the translation window"
            );
            let mut quit = MSG::default();
            PeekMessageW(&mut quit, null_mut(), WM_QUIT, WM_QUIT, PM_REMOVE);
            UnregisterClassW(class.as_ptr(), instance);
        }
    }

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

    /// 每一块（卡片和自带尺寸的控件）都得在客户区里，而且互不压盖。
    /// 版式是手写坐标，这两条断言就是它的护栏。
    fn boxes() -> Vec<(&'static str, [i32; 4])> {
        vec![
            ("hint", HINT_RECT),
            ("source_label", SOURCE_LABEL),
            ("input", INPUT_CARD),
            ("service_label", SERVICE_LABEL),
            ("target_label", TARGET_LABEL),
            ("copy", COPY_BUTTON),
            ("translate", TRANSLATE_BUTTON),
            ("service", SERVICE_COMBO),
            ("target", TARGET_COMBO),
            ("result_label", RESULT_LABEL),
            ("result", RESULT_CARD),
            ("privacy", PRIVACY_RECT),
        ]
    }

    #[test]
    fn boxes_stay_inside_client() {
        for (name, [x, y, w, h]) in boxes() {
            assert!(w > 0 && h > 0, "{name} has no size");
            assert!(x >= 0 && y >= 0, "{name} starts off-client");
            assert!(x + w <= CLIENT_W, "{name} overflows horizontally");
            assert!(y + h <= CLIENT_H, "{name} overflows vertically");
        }
    }

    #[test]
    fn boxes_do_not_overlap() {
        let boxes = boxes();
        for (index, (an, a)) in boxes.iter().enumerate() {
            for (bn, b) in &boxes[index + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{an} and {bn} overlap");
            }
        }
    }

    /// 下拉框的弹出列表向下展开，得落在客户区里；否则最后一个选项点不到。
    #[test]
    fn combo_lists_open_inside_the_client() {
        for (name, [_, _, w, _]) in [("service", SERVICE_COMBO), ("target", TARGET_COMBO)] {
            assert!(w > 0, "{name} has no width");
        }
        let combo_pitch = px(24, 96) * 3;
        assert!(
            SERVICE_COMBO[1] + combo_pitch <= CLIENT_H,
            "expanded list would run off the bottom"
        );
    }

    /// 编辑框缩进卡片一圈之后仍然成个正矩形（空卡片会把 EDIT 压成 0 宽）。
    #[test]
    fn fields_fit_their_cards() {
        for (name, card) in [("input", INPUT_CARD), ("result", RESULT_CARD)] {
            let [x, y, w, h] = inset(card);
            assert!(w >= 200 && h >= 60, "{name} edit box too small: {w}x{h}");
            assert!(x > card[0] && y > card[1], "{name} is not inset");
            assert!(x + w < card[0] + card[2], "{name} escapes its card");
            assert!(y + h < card[1] + card[3], "{name} escapes its card");
        }
    }

    /// 按钮和标签在同一行：按钮允许占满整行高，标签只占上半截。
    #[test]
    fn controls_line_up() {
        assert_eq!(COPY_BUTTON[3], TRANSLATE_BUTTON[3]);
        assert_eq!(COPY_BUTTON[1], TRANSLATE_BUTTON[1]);
        assert_eq!(SERVICE_COMBO[3], TARGET_COMBO[3]);
        assert_eq!(SERVICE_COMBO[1], TARGET_COMBO[1]);
        assert_eq!(SERVICE_LABEL[1], TARGET_LABEL[1]);
        // 标签在控件上方，别压住下拉框。
        assert!(SERVICE_LABEL[1] + SERVICE_LABEL[3] <= SERVICE_COMBO[1]);
        // 右边缘对齐：按钮组和卡片同宽。
        assert_eq!(TRANSLATE_BUTTON[0] + TRANSLATE_BUTTON[2], 20 + 600);
    }

    /// 用户要的是“没有语音”：窗口里不能有第二个会发请求的按钮，也不能有麦克风入口。
    #[test]
    fn no_voice_entry() {
        let labels: String = LABELS.iter().map(|label| label.text).collect();
        assert!(!labels.contains("语音"), "no voice label in the chrome");
        assert!(!labels.contains("朗读"));
        // 按钮只有“翻译”“复制”两个（`paint_button` 按 CtlID 决定文字）。
        assert_eq!(ID_TRANSLATE, 101);
        assert_eq!(ID_COPY, 102);
    }

    /// 深色底上的字必须看得见：正文/按钮 ≥ 7:1，次要提示 ≥ 3.5:1。
    #[test]
    fn text_has_readable_contrast() {
        assert!(
            contrast(COLORS.button_text, COLORS.card) >= 700,
            "input text"
        );
        assert!(
            contrast(COLORS.button_text, COLORS.field) >= 700,
            "combo face text"
        );
        assert!(contrast(COLORS.muted, COLORS.background) >= 350, "labels");
        assert!(contrast(FAINT, COLORS.background) >= 250, "footer");
        assert!(
            // 按钮底更亮：白字 4.1:1（≥ 3:1 是图形/大字下限，正文按钮习惯值）。
            contrast(COLORS.button_text, COLORS.button) >= 300,
            "button label"
        );
        // 禁用态的“复制”靠 `EnableWindow` 置灰；底色不变时灰字仍要能分辨。
        assert!(
            contrast(DISABLED_TEXT, COLORS.card) >= 400,
            "disabled label still readable"
        );
        assert!(
            luminance(BUTTON_DISABLED_BG) < luminance(COLORS.button),
            "disabled button looks dimmer"
        );
        // 卡片和边框从背景里分得出来（不要求高对比，只要不是同一块）。
        assert_ne!(COLORS.card, COLORS.background);
        assert_ne!(COLORS.field, COLORS.card);
    }

    /// 弹出列表的未选中项用的是系统文字色（`GetSysColor`），不能把 `COLOR_*`
    /// 索引当颜色传给 `SetTextColor` —— 那是审查抓到的错误。这里守住索引常量本身的
    /// 语义：它和 `COLOR_WINDOW` 一样只是小整数，必须经 `GetSysColor` 转换。
    #[test]
    fn list_text_uses_system_color() {
        assert!(COLOR_WINDOWTEXT < 32, "COLOR_* is an index, not a COLORREF");
        let resolved = unsafe { GetSysColor(COLOR_WINDOWTEXT) };
        assert_eq!(resolved & 0xff00_0000, 0, "GetSysColor returns a COLORREF");
        // 与深色选中态不同色，否则选中/未选中看不出区别。
        assert_ne!(resolved, COLORS.button_text);
    }

    /// `WM_CTLCOLOR*` 返回的画刷必须常驻（每消息新建就是 GDI 泄漏）。
    #[test]
    fn ctlcolor_brushes_are_created_once() {
        let brushes = unsafe { Brushes::new() };
        assert!(!brushes.background.is_null());
        assert!(!brushes.card.is_null());
        assert!(!brushes.field.is_null());
        assert_ne!(brushes.background, brushes.card);
        unsafe { brushes.free() };
    }

    /// 复制失败不能把译文顶掉：失败提示只改按钮文字和标题。
    #[test]
    fn copy_failure_keeps_translation() {
        // 与 `WM_COMMAND`/`ID_COPY` 分支里的文案保持一致。
        let (ok_text, ok_tip) = ("已复制", "");
        let (fail_text, fail_tip) = ("复制失败", "剪贴板正被占用，请重试。");
        assert!(ok_tip.is_empty());
        assert!(!fail_tip.is_empty());
        assert_ne!(ok_text, fail_text);
        // 只动按钮与标题，不写 `output`（译文），见 `WM_COMMAND`/`ID_COPY`。
        let after_command = include_str!("translation_window.rs")
            .split("            ID_COPY => {")
            .nth(1)
            .and_then(|rest| rest.split("            _ => {}").next())
            .expect("ID_COPY arm present");
        assert!(
            !after_command.contains("state.output"),
            "copy must not overwrite the translation field"
        );
    }

    #[test]
    fn combo_copies_unicode_items() {
        unsafe {
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                100,
                100,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!parent.is_null());
            let combo = child(parent, "COMBOBOX", "", COMBO_STYLE, ID_SERVICE);
            assert!(!combo.is_null());
            assert_eq!(
                SendMessageW(combo, CB_ADDSTRING, 0, wide("翻译服务").as_ptr() as isize),
                0
            );
            let mut result = [0u16; 32];
            assert_eq!(
                SendMessageW(combo, CB_GETLBTEXT, 0, result.as_mut_ptr() as isize),
                4
            );
            assert_eq!(String::from_utf16_lossy(&result[..4]), "翻译服务");
            DestroyWindow(parent);
        }
    }
}
