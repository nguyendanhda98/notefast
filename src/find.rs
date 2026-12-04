//! The Find / Replace window (modeless) and the text search behind it.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::*;

const ID_FIND: i32 = 301;
const ID_PREV: i32 = 302;
const ID_REPLACE: i32 = 303;
const ID_ALL: i32 = 304;
const ID_CASE: i32 = 305;
const ID_WHAT: i32 = 306;
const ID_WITH: i32 = 307;

struct State {
    hwnd: HWND,
    parent: HWND,
    what: HWND,
    with: HWND,
    with_label: HWND,
    case: HWND,
    replace_btn: HWND,
    all_btn: HWND,
    note: HWND,
    replace_mode: bool,
    font: HFONT,
    brush: HBRUSH,
    dpi: i32,
}

static mut ST: *mut State = null_mut();

fn st() -> Option<&'static mut State> {
    unsafe { ST.as_mut() }
}

pub fn contains(hwnd: HWND) -> bool {
    match st() {
        Some(s) if !s.hwnd.is_null() => hwnd == s.hwnd || unsafe { IsChild(s.hwnd, hwnd) != 0 },
        _ => false,
    }
}

fn is_open() -> bool {
    st().map(|s| unsafe { IsWindowVisible(s.hwnd) != 0 }).unwrap_or(false)
}

fn text_of(h: HWND) -> Vec<u16> {
    unsafe {
        let n = GetWindowTextLengthW(h) as usize;
        let mut b = vec![0u16; n + 1];
        let got = GetWindowTextW(h, b.as_mut_ptr(), n as i32 + 1) as usize;
        b.truncate(got);
        b
    }
}

fn fold(c: u16) -> u16 {
    if c < 128 {
        (c as u8).to_ascii_lowercase() as u16
    } else {
        char::from_u32(c as u32)
            .and_then(|ch| ch.to_lowercase().next())
            .map(|l| l as u32 as u16)
            .unwrap_or(c)
    }
}

fn matches_at(hay: &[u16], at: usize, needle: &[u16], case: bool) -> bool {
    at + needle.len() <= hay.len()
        && hay[at..at + needle.len()].iter().zip(needle).all(|(a, b)| if case { a == b } else { fold(*a) == fold(*b) })
}

/// First match at or after `from` (forward), or the last match starting before `from`
/// (backward); wraps around once.
fn search(hay: &[u16], needle: &[u16], from: usize, forward: bool, case: bool) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let last = hay.len() - needle.len();
    if forward {
        (from.min(last + 1)..=last).chain(0..from.min(last + 1)).find(|&i| matches_at(hay, i, needle, case))
    } else {
        let f = from.min(last + 1);
        (0..f).rev().chain((f..=last).rev()).find(|&i| matches_at(hay, i, needle, case))
    }
}

fn selection(edit: HWND) -> (usize, usize) {
    let (mut a, mut b) = (0u32, 0u32);
    unsafe { SendMessageW(edit, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize) };
    (a as usize, b as usize)
}

fn select(edit: HWND, a: usize, b: usize) {
    unsafe {
        SendMessageW(edit, EM_SETSEL, a, b as isize);
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    }
    crate::app::refresh_status();
}

fn set_note(s: &State, text: &str) {
    let w = wide(text);
    unsafe { SetWindowTextW(s.note, w.as_ptr()) };
}

fn needle_and_case() -> Option<(Vec<u16>, bool)> {
    let s = st()?;
    let n = text_of(s.what);
    let case = unsafe { SendMessageW(s.case, BM_GETCHECK, 0, 0) } == BST_CHECKED as isize;
    (!n.is_empty()).then_some((n, case))
}

pub fn has_needle() -> bool {
    needle_and_case().is_some()
}

/// Selects the next (or previous) match in `edit`. Returns whether one was found.
pub fn find_next(edit: HWND, forward: bool) -> bool {
    let Some((needle, case)) = needle_and_case() else { return false };
    let hay = text_of(edit);
    let (a, b) = selection(edit);
    let from = if forward { b } else { a };
    let found = search(&hay, &needle, from, forward, case);
    if let Some(s) = st() {
        set_note(s, if found.is_some() { "" } else { "No matches" });
    }
    match found {
        Some(i) => {
            select(edit, i, i + needle.len());
            true
        }
        None => false,
    }
}

fn replace_one(edit: HWND) {
    let (Some((needle, case)), Some(s)) = (needle_and_case(), st()) else { return };
    let with = text_of(s.with);
    let (a, b) = selection(edit);
    let hay = text_of(edit);
    if b > a && b <= hay.len() && b - a == needle.len() && matches_at(&hay, a, &needle, case) {
        let mut w = with;
        w.push(0);
        unsafe { SendMessageW(edit, EM_REPLACESEL, 1, w.as_ptr() as isize) };
    }
    find_next(edit, true);
}

fn replace_all(edit: HWND) {
    let (Some((needle, case)), Some(s)) = (needle_and_case(), st()) else { return };
    let with = text_of(s.with);
    let hay = text_of(edit);
    let mut out = Vec::with_capacity(hay.len());
    let (mut i, mut n) = (0, 0);
    while i < hay.len() {
        if matches_at(&hay, i, &needle, case) {
            out.extend_from_slice(&with);
            i += needle.len();
            n += 1;
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    if n > 0 {
        out.push(0);
        unsafe {
            SendMessageW(edit, EM_SETSEL, 0, -1);
            SendMessageW(edit, EM_REPLACESEL, 1, out.as_ptr() as isize);
        }
    }
    set_note(s, &format!("Replaced {n}"));
}

fn scaled(s: &State, v: i32) -> i32 {
    v * s.dpi / 96
}

unsafe fn apply_theme(s: &mut State) {
    let dark = is_dark();
    let p = pal(dark);
    if !s.brush.is_null() {
        DeleteObject(s.brush);
    }
    s.brush = CreateSolidBrush(p.header);
    let (explorer, cfd) = if dark { ("DarkMode_Explorer", "DarkMode_CFD") } else { ("Explorer", "CFD") };
    let (e, c) = (wide(explorer), wide(cfd));
    let mut child = GetWindow(s.hwnd, GW_CHILD);
    while !child.is_null() {
        let mut cls = [0u16; 16];
        GetClassNameW(child, cls.as_mut_ptr(), 16);
        let theme = if from_wide(&cls) == "Edit" { &c } else { &e };
        SetWindowTheme(child, theme.as_ptr(), null());
        child = GetWindow(child, GW_HWNDNEXT);
    }
    let v = dark as i32;
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(s.hwnd, 20, &v as *const i32 as *const _, 4);
    InvalidateRect(s.hwnd, null(), 1);
}

unsafe fn relayout(s: &mut State) {
    let show = if s.replace_mode { SW_SHOW } else { SW_HIDE };
    for h in [s.with, s.with_label, s.replace_btn, s.all_btn] {
        ShowWindow(h, show);
    }
    let (cw, ch) = (scaled(s, 430), scaled(s, if s.replace_mode { 148 } else { 82 }));
    let mut r = RECT { left: 0, top: 0, right: cw, bottom: ch };
    AdjustWindowRectExForDpi(&mut r, WS_POPUP | WS_CAPTION | WS_SYSMENU, 0, WS_EX_TOOLWINDOW, s.dpi as u32);
    SetWindowPos(s.hwnd, null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    let title = wide(if s.replace_mode { "Replace" } else { "Find" });
    SetWindowTextW(s.hwnd, title.as_ptr());
    let sc = |v| scaled(s, v);
    MoveWindow(s.what, sc(96), sc(12), sc(190), sc(26), 1);
    MoveWindow(s.with, sc(96), sc(44), sc(190), sc(26), 1);
    let case_y = if s.replace_mode { 82 } else { 48 };
    MoveWindow(s.case, sc(12), sc(case_y), sc(130), sc(22), 1);
    MoveWindow(s.note, sc(150), sc(case_y + 2), sc(136), sc(20), 1);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(s) = st() else { return DefWindowProcW(hwnd, msg, wparam, lparam) };
    match msg {
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            let edit = crate::app::active_edit();
            match id {
                ID_FIND => {
                    find_next(edit, true);
                }
                ID_PREV => {
                    find_next(edit, false);
                }
                ID_REPLACE => replace_one(edit),
                ID_ALL => replace_all(edit),
                _ => {}
            }
            0
        }
        WM_ERASEBKGND => {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            FillRect(wparam as HDC, &r, s.brush);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let p = pal(is_dark());
            SetTextColor(wparam as HDC, p.fg);
            SetBkColor(wparam as HDC, p.header);
            s.brush as LRESULT
        }
        WM_CTLCOLOREDIT => {
            let p = pal(is_dark());
            SetTextColor(wparam as HDC, p.fg);
            SetBkColor(wparam as HDC, p.editor);
            static mut EB: HBRUSH = null_mut();
            if !EB.is_null() {
                DeleteObject(EB);
            }
            EB = CreateSolidBrush(p.editor);
            EB as LRESULT
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            let _ = SetForegroundWindow(s.parent);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn make(s: &State, class: &str, text: &str, style: u32, id: i32) -> HWND {
    let (c, t) = (wide(class), wide(text));
    let h = CreateWindowExW(0, c.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | style, 0, 0, 10, 10, s.hwnd, id as isize as HMENU, GetModuleHandleW(null()), null());
    SendMessageW(h, WM_SETFONT, s.font as usize, 1);
    h
}

/// Opens (or reuses) the window. `prefill` goes into the "find" box when given.
pub fn show(parent: HWND, replace: bool, prefill: Option<String>) {
    unsafe {
        if ST.is_null() {
            let hinst = GetModuleHandleW(null());
            let class = wide("noterust.find");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc);
            wc.hInstance = hinst;
            wc.lpszClassName = class.as_ptr();
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            RegisterClassW(&wc);
            let dpi = GetDpiForWindow(parent).max(96) as i32;
            let face = wide("Segoe UI");
            let font = CreateFontW(-(13 * dpi / 96), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
            let mut s = Box::new(State {
                hwnd: null_mut(),
                parent,
                what: null_mut(),
                with: null_mut(),
                with_label: null_mut(),
                case: null_mut(),
                replace_btn: null_mut(),
                all_btn: null_mut(),
                note: null_mut(),
                replace_mode: replace,
                font,
                brush: null_mut(),
                dpi,
            });
            ST = &mut *s;
            let title = wide("Find");
            s.hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), title.as_ptr(), WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN, 0, 0, 10, 10, parent, null_mut(), hinst, null());
            make(&s, "STATIC", "Find what:", 0, 0);
            s.what = make(&s, "EDIT", "", WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32, ID_WHAT);
            s.with_label = make(&s, "STATIC", "Replace with:", 0, 0);
            s.with = make(&s, "EDIT", "", WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32, ID_WITH);
            s.case = make(&s, "BUTTON", "Match case", WS_TABSTOP | BS_AUTOCHECKBOX as u32, ID_CASE);
            s.note = make(&s, "STATIC", "", 0, 0);
            let sc = |v: i32| v * dpi / 96;
            // Labels and buttons have fixed places; relayout() moves the rest.
            let labels: Vec<HWND> = {
                let mut v = Vec::new();
                let mut c = GetWindow(s.hwnd, GW_CHILD);
                while !c.is_null() {
                    v.push(c);
                    c = GetWindow(c, GW_HWNDNEXT);
                }
                v
            };
            for h in labels {
                if h == s.with_label {
                    MoveWindow(h, sc(12), sc(48), sc(84), sc(20), 1);
                } else if GetDlgCtrlID(h) == 0 && h != s.note {
                    MoveWindow(h, sc(12), sc(16), sc(84), sc(20), 1);
                }
            }
            let bx = sc(300);
            let mk = |s: &State, text: &str, id: i32, y: i32, def: bool| {
                let style = WS_TABSTOP | if def { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON } as u32;
                let h = make(s, "BUTTON", text, style, id);
                MoveWindow(h, bx, sc(y), sc(118), sc(28), 1);
                h
            };
            mk(&s, "Find next", ID_FIND, 10, true);
            mk(&s, "Find previous", ID_PREV, 42, false);
            let rb = mk(&s, "Replace", ID_REPLACE, 74, false);
            let ab = mk(&s, "Replace all", ID_ALL, 106, false);
            s.replace_btn = rb;
            s.all_btn = ab;
            std::mem::forget(s);
        }
        let s = st().unwrap();
        s.replace_mode = replace;
        s.dpi = GetDpiForWindow(parent).max(96) as i32;
        apply_theme(s);
        relayout(s);
        let mut pr: RECT = std::mem::zeroed();
        GetWindowRect(parent, &mut pr);
        let mut me: RECT = std::mem::zeroed();
        GetWindowRect(s.hwnd, &mut me);
        if IsWindowVisible(s.hwnd) == 0 {
            SetWindowPos(s.hwnd, null_mut(), pr.right - (me.right - me.left) - scaled(s, 24), pr.top + scaled(s, 90), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if let Some(t) = prefill {
            let w = wide(&t);
            SetWindowTextW(s.what, w.as_ptr());
        }
        set_note(s, "");
        ShowWindow(s.hwnd, SW_SHOW);
        SetFocus(s.what);
        SendMessageW(s.what, EM_SETSEL, 0, -1);
    }
}

/// Enter, Esc and Tab inside the window. Returns true when the message was used.
pub fn pre_translate(msg: &MSG) -> bool {
    if !contains(msg.hwnd) || !is_open() {
        return false;
    }
    let s = st().unwrap();
    unsafe {
        if msg.message == WM_KEYDOWN {
            if msg.wParam == VK_ESCAPE as usize {
                SendMessageW(s.hwnd, WM_CLOSE, 0, 0);
                return true;
            }
            if msg.wParam == VK_RETURN as usize {
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                if GetFocus() == s.with && s.replace_mode {
                    SendMessageW(s.hwnd, WM_COMMAND, ID_REPLACE as usize, 0);
                } else {
                    SendMessageW(s.hwnd, WM_COMMAND, if shift { ID_PREV } else { ID_FIND } as usize, 0);
                }
                return true;
            }
        }
        IsDialogMessageW(s.hwnd, msg as *const MSG as *mut MSG) != 0
    }
}

/// Called when the theme or DPI changes.
pub fn refresh() {
    if let Some(s) = st() {
        unsafe { apply_theme(s) };
    }
}
