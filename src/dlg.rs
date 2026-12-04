//! The one dialog card used everywhere: title, text lines, optional text box, buttons.
//! `show` runs its own modal loop; `replace` swaps the content while it is open
//! (used by the update progress dialog).

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::*;

struct Dlg {
    hwnd: HWND,
    parent: HWND,
    title: String,
    lines: Vec<String>,
    buttons: Vec<String>,
    hover: Option<usize>,
    pressed: Option<usize>,
    result: Option<usize>,
    dpi: i32,
    dark: bool,
    input: HWND,
    btn_rects: Vec<RECT>,
}

static mut CUR: *mut Dlg = null_mut();

fn s(d: &Dlg, v: i32) -> i32 {
    v * d.dpi / 96
}

unsafe fn font(px: i32, bold: bool, dpi: i32) -> HFONT {
    let face = wide("Segoe UI");
    CreateFontW(
        -(px * dpi / 96),
        0,
        0,
        0,
        if bold { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        0,
        face.as_ptr(),
    )
}

unsafe fn text_height(hdc: HDC, text: &str, width: i32) -> i32 {
    let w = wide(text);
    let mut r = RECT { left: 0, top: 0, right: width, bottom: 0 };
    DrawTextW(hdc, w.as_ptr(), -1, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
    r.bottom
}

struct Layout {
    w: i32,
    h: i32,
    title_y: i32,
    lines_y: Vec<(i32, i32)>, // (y, height)
    input_y: i32,
    footer_y: i32,
}

unsafe fn layout(d: &Dlg) -> Layout {
    let hdc = GetDC(d.hwnd);
    let w = s(d, 400);
    let pad = s(d, 24);
    let inner = w - 2 * pad;
    let ft = font(20, true, d.dpi);
    let fb = font(14, false, d.dpi);
    let old = SelectObject(hdc, ft);
    let th = text_height(hdc, &d.title, inner);
    SelectObject(hdc, fb);
    let mut y = pad + th + s(d, 8);
    let mut lines_y = Vec::new();
    for l in &d.lines {
        let h = text_height(hdc, l, inner);
        lines_y.push((y, h));
        y += h + s(d, 8);
    }
    let input_y = y;
    if !d.input.is_null() {
        y += s(d, 32) + s(d, 8);
    }
    let footer_y = y - s(d, 8) + pad;
    SelectObject(hdc, old);
    DeleteObject(ft);
    DeleteObject(fb);
    ReleaseDC(d.hwnd, hdc);
    Layout { w, h: footer_y + s(d, 64), title_y: pad, lines_y, input_y, footer_y }
}

unsafe fn relayout(d: &mut Dlg) {
    let l = layout(d);
    let mut pr: RECT = std::mem::zeroed();
    GetWindowRect(d.parent, &mut pr);
    let x = pr.left + ((pr.right - pr.left) - l.w) / 2;
    let y = pr.top + ((pr.bottom - pr.top) - l.h) / 2;
    SetWindowPos(d.hwnd, null_mut(), x, y, l.w, l.h, SWP_NOZORDER | SWP_NOACTIVATE);
    if !d.input.is_null() {
        let pad = s(d, 24);
        MoveWindow(d.input, pad, l.input_y, l.w - 2 * pad, s(d, 32), 1);
    }
    // Buttons, centred in the footer.
    let n = d.buttons.len() as i32;
    let bw = s(d, if n > 2 { 104 } else { 120 });
    let gap = s(d, 8);
    let total = n * bw + (n - 1).max(0) * gap;
    let mut x = (l.w - total) / 2;
    d.btn_rects.clear();
    for _ in 0..n {
        d.btn_rects.push(RECT { left: x, top: l.footer_y + s(d, 16), right: x + bw, bottom: l.footer_y + s(d, 48) });
        x += bw + gap;
    }
    InvalidateRect(d.hwnd, null(), 0);
}

unsafe fn paint(d: &Dlg) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc0 = BeginPaint(d.hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(d.hwnd, &mut rc);
    let (w, h) = (rc.right, rc.bottom);
    let hdc = CreateCompatibleDC(hdc0);
    let bmp = CreateCompatibleBitmap(hdc0, w, h);
    let old_bmp = SelectObject(hdc, bmp);
    let p = pal(d.dark);
    let l = layout(d);
    let pad = s(d, 24);
    let inner = w - 2 * pad;

    let fill = |r: &RECT, c: u32| {
        let b = CreateSolidBrush(c);
        FillRect(hdc, r, b);
        DeleteObject(b);
    };
    fill(&rc, p.card);
    fill(&RECT { left: 0, top: l.footer_y, right: w, bottom: h }, p.card_footer);

    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, p.fg);
    let ft = font(20, true, d.dpi);
    let fb = font(14, false, d.dpi);
    let old = SelectObject(hdc, ft);
    let t = wide(&d.title);
    let mut r = RECT { left: pad, top: l.title_y, right: pad + inner, bottom: l.title_y + s(d, 40) };
    DrawTextW(hdc, t.as_ptr(), -1, &mut r, DT_WORDBREAK | DT_NOPREFIX);
    SelectObject(hdc, fb);
    for (line, (y, lh)) in d.lines.iter().zip(&l.lines_y) {
        let t = wide(line);
        let mut r = RECT { left: pad, top: *y, right: pad + inner, bottom: y + lh };
        DrawTextW(hdc, t.as_ptr(), -1, &mut r, DT_WORDBREAK | DT_NOPREFIX);
    }
    for (i, (label, r)) in d.buttons.iter().zip(&d.btn_rects).enumerate() {
        let primary = i == 0;
        let hot = d.hover == Some(i);
        let (bg, fg) = if primary { (p.accent, p.accent_fg) } else { (p.button, p.fg) };
        let pen = CreatePen(PS_SOLID, 1, if primary { bg } else { p.divider });
        let brush = CreateSolidBrush(bg);
        let (op, ob) = (SelectObject(hdc, pen), SelectObject(hdc, brush));
        RoundRect(hdc, r.left, r.top, r.right, r.bottom, s(d, 8), s(d, 8));
        SelectObject(hdc, op);
        SelectObject(hdc, ob);
        DeleteObject(pen);
        DeleteObject(brush);
        if hot {
            // A thin overlay for hover: draw the border in the foreground colour.
            let pen = CreatePen(PS_SOLID, 1, p.dim);
            let nb = GetStockObject(NULL_BRUSH);
            let (op, ob) = (SelectObject(hdc, pen), SelectObject(hdc, nb));
            RoundRect(hdc, r.left, r.top, r.right, r.bottom, s(d, 8), s(d, 8));
            SelectObject(hdc, op);
            SelectObject(hdc, ob);
            DeleteObject(pen);
        }
        SetTextColor(hdc, fg);
        let t = wide(label);
        let mut tr = *r;
        DrawTextW(hdc, t.as_ptr(), -1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
    // 1 px border around the card.
    let pen = CreatePen(PS_SOLID, 1, p.divider);
    let nb = GetStockObject(NULL_BRUSH);
    let (op, ob) = (SelectObject(hdc, pen), SelectObject(hdc, nb));
    Rectangle(hdc, 0, 0, w, h);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    DeleteObject(pen);

    SelectObject(hdc, old);
    DeleteObject(ft);
    DeleteObject(fb);
    BitBlt(hdc0, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
    SelectObject(hdc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(hdc);
    EndPaint(d.hwnd, &ps);
}

fn hit(d: &Dlg, lparam: LPARAM) -> Option<usize> {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32);
    d.btn_rects.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let d = CUR;
    if d.is_null() || (*d).hwnd != hwnd && !(*d).hwnd.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let d = &mut *d;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(d);
            0
        }
        WM_MOUSEMOVE => {
            let h = hit(d, lparam);
            if h != d.hover {
                d.hover = h;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            d.pressed = hit(d, lparam);
            SetCapture(hwnd);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let h = hit(d, lparam);
            if h.is_some() && h == d.pressed {
                d.result = h;
            }
            d.pressed = None;
            0
        }
        WM_CLOSE => {
            // Alt+F4 and friends act like Esc; the progress card has no way out.
            if !d.buttons.is_empty() {
                d.result = Some(d.buttons.len() - 1);
            }
            0
        }
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            1
        }
        WM_CTLCOLOREDIT => {
            let p = pal(d.dark);
            SetTextColor(wparam as HDC, p.fg);
            SetBkColor(wparam as HDC, p.button);
            static mut BRUSH: HBRUSH = null_mut();
            if !BRUSH.is_null() {
                DeleteObject(BRUSH);
            }
            BRUSH = CreateSolidBrush(p.button);
            BRUSH as LRESULT
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Replaces the content of the open dialog (no-op when none is open).
pub fn replace(title: &str, lines: Vec<String>, buttons: &[&str]) {
    unsafe {
        if CUR.is_null() {
            return;
        }
        let d = &mut *CUR;
        d.title = title.into();
        d.lines = lines;
        d.buttons = buttons.iter().map(|b| b.to_string()).collect();
        d.hover = None;
        relayout(d);
    }
}

/// Shows the card over `parent` and waits. Returns the button index (the last button for Esc,
/// or the first for the close case with no buttons) and the text box content.
pub fn show(parent: HWND, title: &str, lines: Vec<String>, buttons: &[&str], input: Option<&str>) -> (usize, String) {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class = wide("noterust.dialog");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        if GetClassInfoW(hinst, class.as_ptr(), &mut wc) == 0 {
            wc.lpfnWndProc = Some(proc);
            wc.hInstance = hinst;
            wc.lpszClassName = class.as_ptr();
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            RegisterClassW(&wc);
        }
        let mut d = Dlg {
            hwnd: null_mut(),
            parent,
            title: title.into(),
            lines,
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            hover: None,
            pressed: None,
            result: None,
            dpi: GetDpiForWindow(parent).max(96) as i32,
            dark: is_dark(),
            input: null_mut(),
            btn_rects: Vec::new(),
        };
        let prev = CUR;
        CUR = &mut d;
        EnableWindow(parent, 0);
        d.hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            null(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            10,
            10,
            parent,
            null_mut(),
            hinst,
            null(),
        );
        let round = 2i32; // DWMWCP_ROUND
        DwmSetWindowAttribute(d.hwnd, 33, &round as *const i32 as *const _, 4);
        if let Some(initial) = input {
            let edit = wide("EDIT");
            let text = wide(initial);
            d.input = CreateWindowExW(
                0,
                edit.as_ptr(),
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                10,
                10,
                d.hwnd,
                null_mut(),
                hinst,
                null(),
            );
            let f = font(14, false, d.dpi);
            SendMessageW(d.input, WM_SETFONT, f as usize, 1);
        }
        relayout(&mut d);
        ShowWindow(d.hwnd, SW_SHOW);
        SetForegroundWindow(d.hwnd);
        SetFocus(if d.input.is_null() { d.hwnd } else { d.input });
        if !d.input.is_null() {
            SendMessageW(d.input, EM_SETSEL, 0, -1);
        }

        let mut msg: MSG = std::mem::zeroed();
        while d.result.is_none() {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                PostQuitMessage(msg.wParam as i32);
                d.result = Some(usize::MAX);
                break;
            }
            if msg.message == WM_KEYDOWN && (msg.hwnd == d.hwnd || msg.hwnd == d.input) {
                if msg.wParam == VK_RETURN as usize && !d.buttons.is_empty() {
                    d.result = Some(0);
                    continue;
                }
                if msg.wParam == VK_ESCAPE as usize {
                    d.result = Some(d.buttons.len().saturating_sub(1));
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let mut text = String::new();
        if !d.input.is_null() {
            let n = GetWindowTextLengthW(d.input) as usize;
            let mut buf = vec![0u16; n + 1];
            GetWindowTextW(d.input, buf.as_mut_ptr(), n as i32 + 1);
            text = from_wide(&buf);
        }
        EnableWindow(parent, 1);
        DestroyWindow(d.hwnd);
        CUR = prev;
        SetForegroundWindow(parent);
        (d.result.unwrap_or(0), text)
    }
}

pub fn is_open() -> bool {
    unsafe { !CUR.is_null() }
}
