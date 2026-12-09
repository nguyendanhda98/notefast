//! The main window: custom title bar with tabs, menu row, one edit control per tab, status bar.

use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::file::{self, Enc, Issue, Loaded};
use crate::util::*;
use crate::{dlg, find, install, update};

const CLASS: &str = "notefast.main";
const TITLE_H: i32 = 42;
const MENU_H: i32 = 34;
const STATUS_H: i32 = 34;
const TAB_H: i32 = 30;
const FONTS: [&str; 5] = ["Consolas", "Cascadia Mono", "Courier New", "Segoe UI", "Arial"];

const WM_UPDATE: u32 = WM_APP + 1;
const WM_OPEN_PATHS: u32 = WM_APP + 2;
const TIMER_STATUS: usize = 1;
const TIMER_CHARS: usize = 2;
const EDIT_ID: usize = 50;

// Command ids.
const NEW_TAB: usize = 101;
const NEW_WINDOW: usize = 102;
const OPEN: usize = 103;
const SAVE: usize = 104;
const SAVE_AS: usize = 105;
const SAVE_ALL: usize = 106;
const CLOSE_TAB: usize = 107;
const CLOSE_WINDOW: usize = 108;
const EXIT: usize = 109;
const UNDO: usize = 120;
const CUT: usize = 121;
const COPY: usize = 122;
const PASTE: usize = 123;
const DELETE: usize = 124;
const FIND: usize = 125;
const FIND_NEXT: usize = 126;
const FIND_PREV: usize = 127;
const REPLACE: usize = 128;
const GOTO: usize = 129;
const SELECT_ALL: usize = 130;
const ZOOM_IN: usize = 140;
const ZOOM_OUT: usize = 141;
const ZOOM_RESET: usize = 142;
const STATUS_BAR: usize = 143;
const WRAP: usize = 144;
const NEXT_TAB: usize = 145;
const PREV_TAB: usize = 146;
const THEME_BASE: usize = 160; // + 0 system, 1 light, 2 dark
const DEFAULT_APP: usize = 165;
const CHECK_UPDATE: usize = 166;
const ABOUT: usize = 167;
const OPEN_MODE_BASE: usize = 170; // + 0 tab, 1 window
const RECENT_BASE: usize = 1000;
const FONT_BASE: usize = 1100;

/// (ctrl, shift, alt, virtual key, command)
const KEYS: &[(bool, bool, bool, u32, usize)] = &[
    (true, false, false, b'N' as u32, NEW_TAB),
    (true, true, false, b'N' as u32, NEW_WINDOW),
    (true, false, false, b'O' as u32, OPEN),
    (true, false, false, b'S' as u32, SAVE),
    (true, true, false, b'S' as u32, SAVE_AS),
    (true, false, true, b'S' as u32, SAVE_ALL),
    (true, false, false, b'W' as u32, CLOSE_TAB),
    (true, true, false, b'W' as u32, CLOSE_WINDOW),
    (true, false, false, b'F' as u32, FIND),
    (false, false, false, VK_F3 as u32, FIND_NEXT),
    (false, true, false, VK_F3 as u32, FIND_PREV),
    (true, false, false, b'H' as u32, REPLACE),
    (true, false, false, b'G' as u32, GOTO),
    (true, false, false, b'A' as u32, SELECT_ALL),
    (true, false, false, VK_OEM_PLUS as u32, ZOOM_IN),
    (true, true, false, VK_OEM_PLUS as u32, ZOOM_IN),
    (true, false, false, VK_ADD as u32, ZOOM_IN),
    (true, false, false, VK_OEM_MINUS as u32, ZOOM_OUT),
    (true, false, false, VK_SUBTRACT as u32, ZOOM_OUT),
    (true, false, false, b'0' as u32, ZOOM_RESET),
    (true, false, false, VK_NUMPAD0 as u32, ZOOM_RESET),
    (true, false, false, VK_TAB as u32, NEXT_TAB),
    (true, true, false, VK_TAB as u32, PREV_TAB),
];

struct Doc {
    edit: HWND,
    path: Option<PathBuf>,
    dirty: bool,
    crlf: bool,
    enc: Enc,
    read_only: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    None,
    Caption,
    Min,
    Max,
    Close,
    Tab(usize),
    TabClose(usize),
    Plus,
    Menu(usize),
    Gear,
}

enum UpdMsg {
    Checked(Result<update::Check, String>),
    Installed(Result<(), String>, String),
}

struct App {
    hwnd: HWND,
    dpi: i32,
    dark: bool,
    docs: Vec<Doc>,
    active: usize,
    status_bar: bool,
    wrap: bool,
    zoom: u32,
    font_name: String,
    recent: Vec<PathBuf>,
    hover: Hit,
    tracking: bool,
    tracking_nc: bool,
    // Cached display values.
    pos: (usize, usize),
    chars: usize,
    /// Width in pixels of the longest line (only tracked without word wrap).
    longest_px: i32,
    // Fonts and brushes.
    ui: HFONT,
    ui_bold: HFONT,
    small: HFONT,
    icons: HFONT,
    icons_small: HFONT,
    edit_font: HFONT,
    edit_brush: HBRUSH,
    icon: HICON,
    icon_face: String,
    // Update flow.
    upd_release: Option<update::Release>,
    upd_installed: bool,
    closing: bool,
}

static mut APP: *mut App = null_mut();
static mut OLD_EDIT_PROC: WNDPROC = None;
static RESTART: AtomicBool = AtomicBool::new(false);

fn app() -> &'static mut App {
    unsafe { &mut *APP }
}
fn try_app() -> Option<&'static mut App> {
    unsafe { APP.as_mut() }
}

/// Asks for the status bar to be recomputed soon (after the selection moved).
pub fn refresh_status() {
    if let Some(a) = try_app() {
        unsafe { SetTimer(a.hwnd, TIMER_STATUS, 30, None) };
    }
}

pub fn active_edit() -> HWND {
    try_app().and_then(|a| a.docs.get(a.active)).map(|d| d.edit).unwrap_or(null_mut())
}

fn lo(l: LPARAM) -> i32 {
    (l & 0xFFFF) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    ((l >> 16) & 0xFFFF) as i16 as i32
}

fn file_name(p: &Option<PathBuf>) -> String {
    p.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into())
}

fn get_text(edit: HWND) -> Vec<u16> {
    unsafe {
        let n = GetWindowTextLengthW(edit) as usize;
        let mut b = vec![0u16; n + 1];
        let got = GetWindowTextW(edit, b.as_mut_ptr(), n as i32 + 1) as usize;
        b.truncate(got);
        b
    }
}

fn selection(edit: HWND) -> (usize, usize) {
    let (mut a, mut b) = (0u32, 0u32);
    unsafe { SendMessageW(edit, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize) };
    (a as usize, b as usize)
}

// ---------------------------------------------------------------- single instance

/// Hands files to the running window. False when there is none (yet).
pub fn forward(paths: &[PathBuf]) -> bool {
    unsafe {
        let class = wide(CLASS);
        let hwnd = FindWindowW(class.as_ptr(), null());
        if hwnd.is_null() {
            return false;
        }
        let text: Vec<u16> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n")
            .encode_utf16()
            .collect();
        let cds = COPYDATASTRUCT { dwData: 0x4E54, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *mut _ };
        AllowSetForegroundWindow(u32::MAX);
        SendMessageW(hwnd, WM_COPYDATA, 0, &cds as *const _ as isize) == 1
    }
}

// ---------------------------------------------------------------- geometry

impl App {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    fn client(&self) -> RECT {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(self.hwnd, &mut r) };
        r
    }

    fn edit_rect(&self) -> RECT {
        let c = self.client();
        let top = self.s(TITLE_H + MENU_H);
        let bottom = c.bottom - if self.status_bar { self.s(STATUS_H) } else { 0 };
        RECT { left: 0, top, right: c.right, bottom: bottom.max(top) }
    }

    fn tab_w(&self) -> i32 {
        let w = self.client().right;
        let avail = w - self.s(48 + 38 + 138 + 4);
        (avail / self.docs.len().max(1) as i32 - self.s(1)).clamp(self.s(48), self.s(238))
    }

    fn tab_rect(&self, i: usize) -> RECT {
        let w = self.tab_w();
        let x = self.s(48) + i as i32 * (w + self.s(1));
        RECT { left: x, top: self.s(12), right: x + w, bottom: self.s(TITLE_H) }
    }

    fn tab_close_rect(&self, i: usize) -> RECT {
        let t = self.tab_rect(i);
        let sz = self.s(24);
        let y = t.top + (t.bottom - t.top - sz) / 2;
        RECT { left: t.right - self.s(8) - sz, top: y, right: t.right - self.s(8), bottom: y + sz }
    }

    fn plus_rect(&self) -> RECT {
        let last = self.tab_rect(self.docs.len().saturating_sub(1));
        let x = last.right + self.s(8);
        RECT { left: x, top: self.s(12), right: x + self.s(TAB_H), bottom: self.s(12 + TAB_H) }
    }

    fn caption_rect(&self, which: Hit) -> RECT {
        let w = self.client().right;
        let bw = self.s(46);
        let ix = match which {
            Hit::Min => 3,
            Hit::Max => 2,
            _ => 1,
        };
        RECT { left: w - bw * ix, top: 0, right: w - bw * (ix - 1), bottom: self.s(TITLE_H) }
    }

    fn menu_rect(&self, i: usize) -> RECT {
        let widths = [50, 50, 54];
        let mut x = self.s(11);
        for k in 0..i {
            x += self.s(widths[k] + 4);
        }
        let top = self.s(TITLE_H) + self.s(3);
        RECT { left: x, top, right: x + self.s(widths[i]), bottom: top + self.s(28) }
    }

    fn gear_rect(&self) -> RECT {
        let w = self.client().right;
        let top = self.s(TITLE_H) + self.s(3);
        RECT { left: w - self.s(11 + 36), top, right: w - self.s(11), bottom: top + self.s(28) }
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        for h in [Hit::Min, Hit::Max, Hit::Close] {
            if inside(&self.caption_rect(h)) {
                return h;
            }
        }
        for i in 0..self.docs.len() {
            let d = &self.docs[i];
            let marker = d.dirty || i == self.active || self.hover == Hit::Tab(i) || self.hover == Hit::TabClose(i);
            if marker && inside(&self.tab_close_rect(i)) {
                return Hit::TabClose(i);
            }
            if inside(&self.tab_rect(i)) {
                return Hit::Tab(i);
            }
        }
        if inside(&self.plus_rect()) {
            return Hit::Plus;
        }
        for i in 0..3 {
            if inside(&self.menu_rect(i)) {
                return Hit::Menu(i);
            }
        }
        if inside(&self.gear_rect()) {
            return Hit::Gear;
        }
        if y < self.s(TITLE_H) {
            Hit::Caption
        } else {
            Hit::None
        }
    }
}

// ---------------------------------------------------------------- fonts, theme

unsafe fn make_font(face: &str, px: i32, weight: i32, dpi: i32) -> HFONT {
    make_font_q(face, px, weight, dpi, CLEARTYPE_QUALITY as u32)
}

unsafe fn make_font_q(face: &str, px: i32, weight: i32, dpi: i32, quality: u32) -> HFONT {
    let f = wide(face);
    CreateFontW(-(px * dpi / 96), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, quality, 0, f.as_ptr())
}

unsafe fn icon_face_name() -> String {
    // "Segoe Fluent Icons" exists on Windows 11; Windows 10 has the older MDL2 set.
    let hdc = GetDC(null_mut());
    let f = make_font("Segoe Fluent Icons", 12, 400, 96);
    let old = SelectObject(hdc, f);
    let mut buf = [0u16; 64];
    GetTextFaceW(hdc, 64, buf.as_mut_ptr());
    SelectObject(hdc, old);
    DeleteObject(f);
    ReleaseDC(null_mut(), hdc);
    if from_wide(&buf) == "Segoe Fluent Icons" {
        "Segoe Fluent Icons".into()
    } else {
        "Segoe MDL2 Assets".into()
    }
}

impl App {
    unsafe fn make_fonts(&mut self) {
        for f in [self.ui, self.ui_bold, self.small, self.icons, self.icons_small] {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        let d = self.dpi;
        self.ui = make_font("Segoe UI", 13, 400, d);
        self.ui_bold = make_font("Segoe UI", 13, 600, d);
        self.small = make_font("Segoe UI", 12, 400, d);
        self.icons = make_font_q(&self.icon_face, 14, 400, d, ANTIALIASED_QUALITY as u32);
        self.icons_small = make_font_q(&self.icon_face, 10, 400, d, ANTIALIASED_QUALITY as u32);
        self.make_edit_font();
    }

    unsafe fn make_edit_font(&mut self) {
        if !self.edit_font.is_null() {
            DeleteObject(self.edit_font);
        }
        let px = 15 * self.zoom as i32 / 100;
        let f = wide(&self.font_name);
        self.edit_font = CreateFontW(-(px * self.dpi / 96).max(4), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, 0, f.as_ptr());
        for d in &self.docs {
            SendMessageW(d.edit, WM_SETFONT, self.edit_font as usize, 1);
        }
    }

    unsafe fn apply_theme(&mut self) {
        self.dark = is_dark();
        let p = pal(self.dark);
        if !self.edit_brush.is_null() {
            DeleteObject(self.edit_brush);
        }
        self.edit_brush = CreateSolidBrush(p.editor);
        let v = self.dark as i32;
        DwmSetWindowAttribute(self.hwnd, 20, &v as *const i32 as *const _, 4);
        set_menu_mode();
        for d in &self.docs {
            theme_edit(d.edit, self.dark);
            InvalidateRect(d.edit, null(), 1);
        }
        find::refresh();
        InvalidateRect(self.hwnd, null(), 1);
    }
}

unsafe fn theme_edit(edit: HWND, dark: bool) {
    let n = wide(if dark { "DarkMode_Explorer" } else { "Explorer" });
    SetWindowTheme(edit, n.as_ptr(), null());
}

/// Makes popup menus follow the app theme (undocumented uxtheme ordinals 135 and 136).
unsafe fn set_menu_mode() {
    let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    let set = GetProcAddress(lib, 135 as *const u8);
    let flush = GetProcAddress(lib, 136 as *const u8);
    let mode = match THEME_PREF.load(Ordering::Relaxed) {
        1 => 3, // force light
        2 => 2, // force dark
        _ => 1, // allow dark: follow the system
    };
    if let Some(f) = set {
        let f: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
        f(mode);
    }
    if let Some(f) = flush {
        let f: unsafe extern "system" fn() = std::mem::transmute(f);
        f();
    }
}

// ---------------------------------------------------------------- painting

struct Pen {
    hdc: HDC,
}

impl Pen {
    fn fill(&self, r: &RECT, c: u32) {
        unsafe {
            let b = CreateSolidBrush(c);
            FillRect(self.hdc, r, b);
            DeleteObject(b);
        }
    }

    fn round(&self, r: &RECT, c: u32, radius: i32) {
        unsafe {
            let pen = CreatePen(PS_SOLID, 1, c);
            let br = CreateSolidBrush(c);
            let (op, ob) = (SelectObject(self.hdc, pen), SelectObject(self.hdc, br));
            RoundRect(self.hdc, r.left, r.top, r.right, r.bottom, radius, radius);
            SelectObject(self.hdc, op);
            SelectObject(self.hdc, ob);
            DeleteObject(pen);
            DeleteObject(br);
        }
    }

    fn text(&self, s: &str, r: &RECT, font: HFONT, color: u32, flags: u32) {
        unsafe {
            let w: Vec<u16> = s.encode_utf16().collect();
            let old = SelectObject(self.hdc, font);
            SetTextColor(self.hdc, color);
            let mut rr = *r;
            DrawTextW(self.hdc, w.as_ptr(), w.len() as i32, &mut rr, flags | DT_NOPREFIX | DT_SINGLELINE);
            SelectObject(self.hdc, old);
        }
    }

    fn glyph(&self, g: char, r: &RECT, font: HFONT, color: u32) {
        let mut b = [0u8; 4];
        self.text(g.encode_utf8(&mut b), r, font, color, DT_CENTER | DT_VCENTER);
    }
}

impl App {
    unsafe fn strip(&self, hdc0: HDC, y: i32, h: i32, f: impl Fn(&Pen)) {
        let w = self.client().right;
        let hdc = CreateCompatibleDC(hdc0);
        let bmp = CreateCompatibleBitmap(hdc0, w, h);
        let old = SelectObject(hdc, bmp);
        SetViewportOrgEx(hdc, 0, -y, null_mut());
        SetBkMode(hdc, TRANSPARENT as i32);
        f(&Pen { hdc });
        SetViewportOrgEx(hdc, 0, 0, null_mut());
        BitBlt(hdc0, 0, y, w, h, hdc, 0, 0, SRCCOPY);
        SelectObject(hdc, old);
        DeleteObject(bmp);
        DeleteDC(hdc);
    }

    unsafe fn paint(&self) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(self.hwnd, &mut ps);
        let dirty = ps.rcPaint;
        let (t_h, m_h, s_h) = (self.s(TITLE_H), self.s(MENU_H), self.s(STATUS_H));
        if dirty.top < t_h {
            self.strip(hdc, 0, t_h, |p| self.draw_title(p));
        }
        if dirty.bottom > t_h && dirty.top < t_h + m_h {
            self.strip(hdc, t_h, m_h, |p| self.draw_menu(p));
        }
        let c = self.client();
        if self.status_bar && dirty.bottom > c.bottom - s_h {
            self.strip(hdc, c.bottom - s_h, s_h, |p| self.draw_status(p));
        }
        EndPaint(self.hwnd, &ps);
    }

    fn draw_title(&self, p: &Pen) {
        let pl = pal(self.dark);
        let w = self.client().right;
        p.fill(&RECT { left: 0, top: 0, right: w, bottom: self.s(TITLE_H) }, pl.title);
        unsafe {
            // Logo, centred in the 48 px area.
            let sz = self.s(16);
            DrawIconEx(p.hdc, (self.s(48) - sz) / 2, self.s(12) + (self.s(TAB_H) - sz) / 2, self.icon, sz, sz, 0, null_mut(), DI_NORMAL);
        }
        for (i, d) in self.docs.iter().enumerate() {
            let r = self.tab_rect(i);
            let active = i == self.active;
            let hot = self.hover == Hit::Tab(i) || self.hover == Hit::TabClose(i);
            if active {
                // Taller than the strip so only the top corners look rounded.
                p.round(&RECT { bottom: r.bottom + self.s(10), ..r }, pl.header, self.s(8));
            } else if hot {
                p.round(&RECT { bottom: r.bottom + self.s(10), ..r }, pl.tab_hover, self.s(8));
            }
            let marker = d.dirty || active || hot;
            let right = r.right - self.s(8) - if marker { self.s(32) } else { 0 };
            p.text(&file_name(&d.path), &RECT { left: r.left + self.s(8), right, ..r }, if active { self.ui_bold } else { self.ui }, pl.fg, DT_VCENTER | DT_END_ELLIPSIS);
            if marker {
                let c = self.tab_close_rect(i);
                if self.hover == Hit::TabClose(i) {
                    p.round(&c, pl.btn_hover, self.s(6));
                }
                if d.dirty && self.hover != Hit::TabClose(i) {
                    p.glyph('\u{25CF}', &c, self.ui, pl.fg);
                } else {
                    p.glyph('\u{E711}', &c, self.icons_small, pl.fg);
                }
            }
        }
        let plus = self.plus_rect();
        if self.hover == Hit::Plus {
            p.round(&plus, pl.btn_hover, self.s(6));
        }
        p.glyph('\u{E710}', &plus, self.icons_small, pl.fg);

        let maximized = unsafe { IsZoomed(self.hwnd) != 0 };
        for (h, g) in [(Hit::Min, '\u{E921}'), (Hit::Max, if maximized { '\u{E923}' } else { '\u{E922}' }), (Hit::Close, '\u{E8BB}')] {
            let r = self.caption_rect(h);
            let mut fg = pl.fg;
            if self.hover == h {
                if h == Hit::Close {
                    p.fill(&r, rgb(0xc42b1c));
                    fg = rgb(0xffffff);
                } else {
                    p.fill(&r, pl.btn_hover);
                }
            }
            p.glyph(g, &r, self.icons_small, fg);
        }
    }

    fn draw_menu(&self, p: &Pen) {
        let pl = pal(self.dark);
        let w = self.client().right;
        let top = self.s(TITLE_H);
        p.fill(&RECT { left: 0, top, right: w, bottom: top + self.s(MENU_H) }, pl.header);
        for (i, label) in ["File", "Edit", "View"].iter().enumerate() {
            let r = self.menu_rect(i);
            if self.hover == Hit::Menu(i) {
                p.round(&r, pl.btn_hover, self.s(6));
            }
            p.text(label, &r, self.ui, pl.fg, DT_CENTER | DT_VCENTER);
        }
        let g = self.gear_rect();
        if self.hover == Hit::Gear {
            p.round(&g, pl.btn_hover, self.s(6));
        }
        p.glyph('\u{E713}', &g, self.icons, pl.fg);
    }

    fn draw_status(&self, p: &Pen) {
        let pl = pal(self.dark);
        let c = self.client();
        let y = c.bottom - self.s(STATUS_H);
        p.fill(&RECT { left: 0, top: y, right: c.right, bottom: c.bottom }, pl.header);
        let d = &self.docs[self.active];
        let eol = if d.crlf { "Windows (CRLF)" } else { "Unix (LF)" };
        let kind = if d.read_only { "Plain text - read-only" } else { "Plain text" };
        let flex = (c.right - self.s(96 + 208 + 70 + 167 + 146)).max(0);
        // (text, width, left padding, divider before)
        let cells: [(String, i32, i32, bool); 6] = [
            (format!("Ln {}, Col {}", self.pos.0, self.pos.1), 96, 22, false),
            (format!("{} characters", self.chars), 208, 9, true),
            (kind.into(), 0, 9, true),
            (format!("{}%", self.zoom), 70, 13, true),
            (eol.into(), 167, 11, true),
            (d.enc.label().into(), 146, 12, true),
        ];
        let mut x = 0;
        for (i, (text, w, pad, line)) in cells.iter().enumerate() {
            let cw = if i == 2 { flex } else { self.s(*w) };
            let cy = y + self.s(7);
            if *line {
                p.fill(&RECT { left: x, top: cy, right: x + 1, bottom: cy + self.s(20) }, pl.divider);
            }
            let r = RECT { left: x + self.s(*pad), top: cy, right: x + cw, bottom: cy + self.s(20) };
            p.text(text, &r, self.small, pl.fg, DT_VCENTER | DT_END_ELLIPSIS);
            x += cw;
        }
    }
}

// ---------------------------------------------------------------- documents

impl App {
    fn layout(&self) {
        let r = self.edit_rect();
        for (i, d) in self.docs.iter().enumerate() {
            unsafe {
                if i == self.active {
                    MoveWindow(d.edit, r.left, r.top, r.right - r.left, r.bottom - r.top, 1);
                    ShowWindow(d.edit, SW_SHOW);
                } else {
                    ShowWindow(d.edit, SW_HIDE);
                }
            }
        }
        self.fix_scrollbars();
    }

    /// The edit control shows greyed-out scroll bars even when nothing scrolls; hide them then.
    /// Decided from the text itself, since a hidden bar stops reporting its range.
    fn fix_scrollbars(&self) {
        let Some(d) = self.docs.get(self.active) else { return };
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            SendMessageW(d.edit, EM_GETRECT, 0, &mut rc as *mut RECT as isize);
            let hdc = GetDC(d.edit);
            let old = SelectObject(hdc, self.edit_font);
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(hdc, &mut tm);
            SelectObject(hdc, old);
            ReleaseDC(d.edit, hdc);
            let line_h = tm.tmHeight.max(1);
            let lines = SendMessageW(d.edit, EM_GETLINECOUNT, 0, 0) as i32;
            let need_v = lines > (rc.bottom - rc.top) / line_h;
            ShowScrollBar(d.edit, SB_VERT, need_v as i32);
            if !self.wrap {
                ShowScrollBar(d.edit, SB_HORZ, (self.longest_px > rc.right - rc.left) as i32);
            }
        }
    }

    fn create_edit(&self, text: &[u16]) -> Option<HWND> {
        unsafe {
            let mut style = WS_CHILD | WS_CLIPSIBLINGS | WS_VSCROLL | ES_MULTILINE as u32 | ES_NOHIDESEL as u32 | ES_AUTOVSCROLL as u32;
            if !self.wrap {
                style |= WS_HSCROLL | ES_AUTOHSCROLL as u32;
            }
            let class = wide("EDIT");
            // Created at its final size: wrapping a big text in a 0-wide control is very slow.
            let r = self.edit_rect();
            let edit = CreateWindowExW(0, class.as_ptr(), null(), style, r.left, r.top, r.right - r.left, r.bottom - r.top, self.hwnd, EDIT_ID as HMENU, GetModuleHandleW(null()), null());
            if edit.is_null() {
                return None;
            }
            SendMessageW(edit, EM_SETLIMITTEXT, 0, 0);
            if self.wrap {
                SendMessageW(edit, EM_SETWORDBREAKPROC, 0, word_break as *const () as usize as isize);
            }
            SendMessageW(edit, WM_SETFONT, self.edit_font as usize, 0);
            let m = self.s(14) as isize;
            SendMessageW(edit, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, m | (m << 16));
            theme_edit(edit, self.dark);
            let old = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as usize as isize);
            if OLD_EDIT_PROC.is_none() {
                OLD_EDIT_PROC = std::mem::transmute::<isize, WNDPROC>(old);
            }
            let mut t = text.to_vec();
            t.push(0);
            SetWindowTextW(edit, t.as_ptr());
            // A silent truncation followed by Save would destroy the file.
            if GetWindowTextLengthW(edit) as usize != text.len() {
                DestroyWindow(edit);
                return None;
            }
            SendMessageW(edit, EM_SETMODIFY, 0, 0);
            SendMessageW(edit, EM_EMPTYUNDOBUFFER, 0, 0);
            Some(edit)
        }
    }

    fn add_doc(&mut self, loaded: Loaded, path: Option<PathBuf>) -> bool {
        let Some(edit) = self.create_edit(&loaded.text) else {
            dlg::show(self.hwnd, "Can't open file", vec!["The file is too large to load completely.".into()], &["Close"], None);
            return false;
        };
        if loaded.read_only {
            unsafe { SendMessageW(edit, EM_SETREADONLY, 1, 0) };
        }
        let doc = Doc { edit, path, dirty: false, crlf: loaded.crlf, enc: loaded.enc, read_only: loaded.read_only };
        // An untouched empty "Untitled" tab is replaced, like Notepad does.
        let replace = self.docs.len() == 1 && self.docs[0].path.is_none() && !self.docs[0].dirty && doc.path.is_some();
        if replace {
            unsafe { DestroyWindow(self.docs[0].edit) };
            self.docs[0] = doc;
            self.active = 0;
        } else {
            self.docs.push(doc);
            self.active = self.docs.len() - 1;
        }
        self.after_switch();
        true
    }

    fn new_tab(&mut self) {
        self.add_doc(Loaded::empty(), None);
    }

    fn after_switch(&mut self) {
        self.layout();
        self.update_title();
        self.update_pos();
        self.update_chars();
        unsafe {
            SetFocus(self.docs[self.active].edit);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn select_tab(&mut self, ix: usize) {
        if ix < self.docs.len() && ix != self.active {
            self.active = ix;
            self.after_switch();
        } else if ix < self.docs.len() {
            unsafe { SetFocus(self.docs[ix].edit) };
        }
    }

    fn cycle_tab(&mut self, delta: isize) {
        let n = self.docs.len() as isize;
        self.select_tab((self.active as isize + delta).rem_euclid(n) as usize);
    }

    fn update_title(&self) {
        let d = &self.docs[self.active];
        let t = wide(&format!("{}{} - notefast", if d.dirty { "*" } else { "" }, file_name(&d.path)));
        unsafe { SetWindowTextW(self.hwnd, t.as_ptr()) };
    }

    /// Line and column of the caret, counting real lines (not wrapped ones).
    fn update_pos(&mut self) {
        let edit = self.docs[self.active].edit;
        let end = selection(edit).1;
        let mut buf = vec![0u16; end + 1];
        let got = unsafe { GetWindowTextW(edit, buf.as_mut_ptr(), end as i32 + 1) } as usize;
        let prefix = &buf[..got];
        let line = prefix.iter().filter(|&&c| c == 10).count() + 1;
        let col = prefix.iter().rev().take_while(|&&c| c != 10).count() + 1;
        if self.pos != (line, col) {
            self.pos = (line, col);
            self.invalidate_status();
        }
    }

    fn update_chars(&mut self) {
        let edit = self.docs[self.active].edit;
        let t = get_text(edit);
        let n = t.iter().filter(|&&c| c != 13).count();
        self.longest_px = 0;
        if !self.wrap {
            let longest = t.split(|&c| c == 10).max_by_key(|l| l.len()).unwrap_or(&[]);
            let line = &longest[..longest.len().min(5000)];
            unsafe {
                let hdc = GetDC(edit);
                let old = SelectObject(hdc, self.edit_font);
                let mut sz: SIZE = std::mem::zeroed();
                GetTextExtentPoint32W(hdc, line.as_ptr(), line.len() as i32, &mut sz);
                SelectObject(hdc, old);
                ReleaseDC(edit, hdc);
                self.longest_px = sz.cx + self.s(28);
            }
        }
        if n != self.chars {
            self.chars = n;
            self.invalidate_status();
        }
    }

    fn invalidate_status(&self) {
        if self.status_bar {
            let c = self.client();
            let r = RECT { left: 0, top: c.bottom - self.s(STATUS_H), right: c.right, bottom: c.bottom };
            unsafe { InvalidateRect(self.hwnd, &r, 0) };
        }
    }

    fn invalidate_title(&self) {
        let r = RECT { left: 0, top: 0, right: self.client().right, bottom: self.s(TITLE_H) };
        unsafe { InvalidateRect(self.hwnd, &r, 0) };
    }

    fn find_doc(&self, edit: HWND) -> Option<usize> {
        self.docs.iter().position(|d| d.edit == edit)
    }

    // ---- opening

    fn open_path(&mut self, path: PathBuf) {
        if let Some(ix) = self.docs.iter().position(|d| d.path.as_ref() == Some(&path)) {
            self.select_tab(ix);
            return;
        }
        let loaded = match std::fs::read(&path) {
            Ok(bytes) => {
                let (mut loaded, issue) = file::decode(&bytes);
                if let Some(issue) = issue {
                    let why = match issue {
                        Issue::Binary => "This looks like a binary file, not text.",
                        Issue::NotUtf8 => "This file isn't valid UTF-8 text.",
                    };
                    let (choice, _) = dlg::show(
                        self.hwnd,
                        "Open this file?",
                        vec![file_name(&Some(path.clone())), why.into(), "It can be opened read-only; saving over it is disabled so it can't be damaged.".into()],
                        &["Open read-only", "Cancel"],
                        None,
                    );
                    if choice != 0 {
                        return;
                    }
                    loaded.read_only = true;
                    // The edit control stops at a NUL, so show it as a replacement character.
                    for c in loaded.text.iter_mut().filter(|c| **c == 0) {
                        *c = 0xFFFD;
                    }
                }
                loaded
            }
            // A file that doesn't exist yet becomes a new document with that name.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded::empty(),
            Err(e) => {
                dlg::show(self.hwnd, "Can't open file", vec![path.to_string_lossy().into_owned(), e.to_string()], &["Close"], None);
                return;
            }
        };
        if self.add_doc(loaded, Some(path.clone())) {
            self.remember(path);
        }
    }

    /// Opens files where the "Open files in" setting says: here as tabs, or one window each.
    fn open_files(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            if OPEN_MODE.load(Ordering::Relaxed) == 1 {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--new").arg(&p).spawn();
                }
            } else {
                self.open_path(p);
            }
        }
    }

    fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
        save_recent(&self.recent);
    }

    fn open_dialog(&mut self) {
        unsafe {
            let mut buf = vec![0u16; 65536];
            let filter: Vec<u16> = "Text Documents (*.txt)\0*.txt\0All files (*.*)\0*.*\0\0".encode_utf16().collect();
            let mut ofn: OPENFILENAMEW = std::mem::zeroed();
            ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            ofn.hwndOwner = self.hwnd;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.lpstrFile = buf.as_mut_ptr();
            ofn.nMaxFile = buf.len() as u32;
            ofn.Flags = OFN_ALLOWMULTISELECT | OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            if GetOpenFileNameW(&mut ofn) == 0 {
                return;
            }
            let mut parts = buf.split(|&c| c == 0).filter(|p| !p.is_empty());
            let first = String::from_utf16_lossy(parts.next().unwrap_or(&[]));
            let rest: Vec<String> = parts.map(String::from_utf16_lossy).collect();
            if rest.is_empty() {
                self.open_files(vec![PathBuf::from(first)]);
            } else {
                self.open_files(rest.into_iter().map(|n| Path::new(&first).join(n)).collect());
            }
        }
    }

    // ---- saving

    fn write(&mut self, ix: usize, path: PathBuf) -> bool {
        let d = &self.docs[ix];
        let text = get_text(d.edit);
        let bytes = file::encode(&text, d.crlf, d.enc);
        if let Err(e) = std::fs::write(&path, bytes) {
            dlg::show(self.hwnd, "Can't save file", vec![path.to_string_lossy().into_owned(), e.to_string()], &["Close"], None);
            return false;
        }
        let d = &mut self.docs[ix];
        d.path = Some(path.clone());
        d.dirty = false;
        d.read_only = false;
        unsafe {
            SendMessageW(d.edit, EM_SETREADONLY, 0, 0);
            SendMessageW(d.edit, EM_SETMODIFY, 0, 0);
        }
        self.remember(path);
        self.update_title();
        self.invalidate_title();
        self.invalidate_status();
        true
    }

    fn save_as_path(&self, ix: usize) -> Option<PathBuf> {
        unsafe {
            let mut buf = vec![0u16; 4096];
            if let Some(p) = &self.docs[ix].path {
                let w: Vec<u16> = p.to_string_lossy().encode_utf16().collect();
                let n = w.len().min(4095);
                buf[..n].copy_from_slice(&w[..n]);
            }
            let filter: Vec<u16> = "Text Documents (*.txt)\0*.txt\0All files (*.*)\0*.*\0\0".encode_utf16().collect();
            let ext = wide("txt");
            let mut ofn: OPENFILENAMEW = std::mem::zeroed();
            ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            ofn.hwndOwner = self.hwnd;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.lpstrFile = buf.as_mut_ptr();
            ofn.nMaxFile = buf.len() as u32;
            ofn.lpstrDefExt = ext.as_ptr();
            ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
            (GetSaveFileNameW(&mut ofn) != 0).then(|| PathBuf::from(from_wide(&buf)))
        }
    }

    /// Saves one document, asking for a path when it has none. False if cancelled or failed.
    fn save_doc(&mut self, ix: usize, force_dialog: bool) -> bool {
        let d = &self.docs[ix];
        if let (Some(p), false) = (d.path.clone(), force_dialog || d.read_only) {
            return self.write(ix, p);
        }
        match self.save_as_path(ix) {
            Some(p) => self.write(ix, p),
            None => false,
        }
    }

    fn save_all(&mut self) {
        for ix in 0..self.docs.len() {
            if self.docs[ix].dirty {
                self.save_doc(ix, false);
            }
        }
    }

    // ---- closing

    /// Asks about unsaved changes in one document. True when it may go away.
    fn confirm_doc(&mut self, ix: usize) -> bool {
        if !self.docs[ix].dirty {
            return true;
        }
        if ix != self.active {
            self.select_tab(ix);
        }
        let name = file_name(&self.docs[ix].path);
        let (choice, _) = dlg::show(self.hwnd, "notefast", vec![format!("Do you want to save changes to {name}?")], &["Save", "Don't save", "Cancel"], None);
        match choice {
            0 => self.save_doc(ix, false),
            1 => true,
            _ => false,
        }
    }

    fn close_tab(&mut self, ix: usize) {
        if ix >= self.docs.len() || !self.confirm_doc(ix) {
            return;
        }
        if self.docs.len() == 1 {
            self.closing = true;
            unsafe { DestroyWindow(self.hwnd) };
            return;
        }
        let d = self.docs.remove(ix);
        unsafe { DestroyWindow(d.edit) };
        if self.active > ix || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1).min(self.docs.len() - 1);
        }
        self.after_switch();
    }

    fn close_window(&mut self) {
        if !self.closing {
            for ix in 0..self.docs.len() {
                if !self.confirm_doc(ix) {
                    RESTART.store(false, Ordering::Relaxed);
                    return;
                }
            }
        }
        self.closing = true;
        unsafe { DestroyWindow(self.hwnd) };
    }

    // ---- view

    fn set_zoom(&mut self, z: u32) {
        self.zoom = z.clamp(10, 500);
        unsafe { self.make_edit_font() };
        self.update_chars();
        self.fix_scrollbars();
        self.invalidate_status();
    }

    fn set_wrap(&mut self, wrap: bool) {
        self.wrap = wrap;
        for ix in 0..self.docs.len() {
            let old = self.docs[ix].edit;
            let text = get_text(old);
            let (a, b) = selection(old);
            let modified = unsafe { SendMessageW(old, EM_GETMODIFY, 0, 0) };
            let ro = self.docs[ix].read_only;
            let Some(new) = self.create_edit(&text) else { continue };
            unsafe {
                SendMessageW(new, EM_SETSEL, a, b as isize);
                SendMessageW(new, EM_SETMODIFY, modified as usize, 0);
                if ro {
                    SendMessageW(new, EM_SETREADONLY, 1, 0);
                }
                DestroyWindow(old);
            }
            self.docs[ix].edit = new;
        }
        self.layout();
        self.update_chars();
        self.fix_scrollbars();
        unsafe { SetFocus(self.docs[self.active].edit) };
    }

    fn toggle_status(&mut self) {
        self.status_bar = !self.status_bar;
        self.layout();
        unsafe { InvalidateRect(self.hwnd, null(), 1) };
    }

    // ---- find / go to

    fn open_find(&mut self, replace: bool) {
        let edit = self.docs[self.active].edit;
        let (a, b) = selection(edit);
        let prefill = (b > a && b - a < 200).then(|| {
            let t = get_text(edit);
            String::from_utf16_lossy(&t[a..b.min(t.len())])
        });
        find::show(self.hwnd, replace, prefill.filter(|s| !s.contains('\n') && !s.contains('\r')));
    }

    fn find_step(&mut self, forward: bool) {
        if find::has_needle() {
            find::find_next(self.docs[self.active].edit, forward);
        } else {
            self.open_find(false);
        }
    }

    fn goto_line(&mut self) {
        let (choice, text) = dlg::show(self.hwnd, "Go to line", vec![], &["Go to", "Cancel"], Some(""));
        let line: usize = text.trim().parse().unwrap_or(0);
        let edit = self.docs[self.active].edit;
        unsafe { SetFocus(edit) };
        if choice != 0 || line == 0 {
            return;
        }
        let t = get_text(edit);
        let mut pos = 0;
        let mut seen = 1;
        for (i, &c) in t.iter().enumerate() {
            if seen == line {
                break;
            }
            if c == 10 {
                seen += 1;
                pos = i + 1;
            }
        }
        unsafe {
            SendMessageW(edit, EM_SETSEL, pos, pos as isize);
            SendMessageW(edit, EM_SCROLLCARET, 0, 0);
        }
        self.update_pos();
    }

    // ---- settings, about, updates

    fn set_theme(&mut self, v: u8) {
        THEME_PREF.store(v, Ordering::Relaxed);
        save_settings();
        unsafe { self.apply_theme() };
    }

    fn show_about(&mut self) {
        let (c, _) = dlg::show(
            self.hwnd,
            "notefast",
            vec![format!("Version {}", update::VERSION), format!("Author: {AUTHOR}"), format!("Repository: {}", repo_url()), format!("License: {LICENSE}")],
            &["Open repository", "Close"],
            None,
        );
        if c == 0 {
            unsafe {
                let url = wide(&repo_url());
                ShellExecuteW(null_mut(), wide("open").as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL);
            }
        }
        unsafe { SetFocus(self.docs[self.active].edit) };
    }

    /// A copy that is not installed (e.g. run from Downloads) must be installed before use.
    /// Returns true when the installed copy has been started in its place.
    fn install_first(&mut self, paths: &[PathBuf]) -> bool {
        let (c, _) = dlg::show(
            self.hwnd,
            "Install notefast",
            vec![
                "notefast will be installed for your account. It is added to the Start menu so Windows search finds it, and to Open with.".into(),
                "Once installed you can delete the downloaded file.".into(),
            ],
            &["Install", "Cancel"],
            None,
        );
        if c != 0 {
            return false;
        }
        match install::install() {
            Ok(exe) => {
                let mut cmd = std::process::Command::new(exe);
                cmd.arg("--restarted").args(paths);
                if cmd.spawn().is_ok() {
                    return true;
                }
                dlg::show(self.hwnd, "Can't install", vec!["The installed copy did not start.".into()], &["Close"], None);
            }
            Err(e) => {
                dlg::show(self.hwnd, "Can't install", vec![e], &["Close"], None);
            }
        }
        false
    }

    fn show_default_apps(&mut self) {
        let (c, _) = dlg::show(
            self.hwnd,
            "Set as default app",
            vec!["Windows only lets you choose default apps yourself.".into(), "In Default apps, pick a file type (for example .txt) and choose notefast.".into()],
            &["Open Default apps", "Close"],
            None,
        );
        if c == 0 {
            let _ = std::process::Command::new("explorer.exe").arg("ms-settings:defaultapps").spawn();
        }
    }

    fn check_updates(&mut self) {
        self.upd_release = None;
        self.upd_installed = false;
        let hwnd = self.hwnd as usize;
        std::thread::spawn(move || {
            let r = update::check();
            post_update(hwnd, UpdMsg::Checked(r));
        });
        let (choice, _) = dlg::show(self.hwnd, "Check for updates", vec!["Checking for updates...".into()], &["Close"], None);
        if let (Some(r), 0) = (self.upd_release.take(), choice) {
            let version = r.version.clone();
            std::thread::spawn(move || {
                let res = update::install(&r);
                post_update(hwnd, UpdMsg::Installed(res, version));
            });
            let (c, _) = dlg::show(self.hwnd, "Updating", vec!["Downloading the new version...".into()], &[], None);
            if self.upd_installed && c == 0 {
                RESTART.store(true, Ordering::Relaxed);
                self.close_window();
            }
        }
        if !self.closing {
            unsafe { SetFocus(self.docs[self.active].edit) };
        }
    }

    fn on_update_msg(&mut self, m: UpdMsg) {
        match m {
            UpdMsg::Checked(Ok(update::Check::UpToDate)) => {
                dlg::replace("You're up to date", vec![format!("notefast {} is the latest version.", update::VERSION)], &["Close"])
            }
            UpdMsg::Checked(Ok(update::Check::Available(r))) => {
                if dlg::is_open() {
                    dlg::replace("Update available", vec![format!("Version {} is available. You have {}.", r.version, update::VERSION)], &["Update now", "Later"]);
                    self.upd_release = Some(r);
                }
            }
            UpdMsg::Checked(Err(e)) => dlg::replace("Couldn't check for updates", vec![e], &["Close"]),
            UpdMsg::Installed(Ok(()), v) => {
                self.upd_installed = true;
                dlg::replace("Update installed", vec![format!("Restart notefast to start version {v}.")], &["Restart now", "Later"]);
            }
            UpdMsg::Installed(Err(e), _) => dlg::replace("Update failed", vec![e], &["Close"]),
        }
    }
}

fn post_update(hwnd: usize, m: UpdMsg) {
    let p = Box::into_raw(Box::new(m)) as isize;
    unsafe { PostMessageW(hwnd as HWND, WM_UPDATE, 0, p) };
}

// ---------------------------------------------------------------- menus

unsafe fn add(m: HMENU, id: usize, label: &str, flags: u32) {
    AppendMenuW(m, MF_STRING | flags, id, wide(label).as_ptr());
}
unsafe fn sep(m: HMENU) {
    AppendMenuW(m, MF_SEPARATOR, 0, null());
}
unsafe fn sub(m: HMENU, label: &str, s: HMENU) {
    AppendMenuW(m, MF_POPUP | MF_STRING, s as usize, wide(label).as_ptr());
}
fn chk(b: bool) -> u32 {
    if b {
        MF_CHECKED
    } else {
        0
    }
}
fn dis(on: bool) -> u32 {
    if on {
        0
    } else {
        MF_GRAYED
    }
}

impl App {
    unsafe fn popup(&mut self, which: Hit) {
        let m = CreatePopupMenu();
        let (r, align) = match which {
            Hit::Menu(i) => (self.menu_rect(i), TPM_LEFTALIGN),
            _ => (self.gear_rect(), TPM_RIGHTALIGN),
        };
        let d = &self.docs[self.active];
        let edit = d.edit;
        let ro = d.read_only;
        let (a, b) = selection(edit);
        let sel = b > a;
        match which {
            Hit::Menu(0) => {
                add(m, NEW_TAB, "New tab\tCtrl+N", 0);
                add(m, NEW_WINDOW, "New window\tCtrl+Shift+N", 0);
                sep(m);
                add(m, OPEN, "Open...\tCtrl+O", 0);
                let recent = CreatePopupMenu();
                if self.recent.is_empty() {
                    add(recent, 0, "(empty)", MF_GRAYED);
                }
                for (i, p) in self.recent.iter().enumerate() {
                    add(recent, RECENT_BASE + i, &p.to_string_lossy().replace('&', "&&"), 0);
                }
                sub(m, "Recent", recent);
                sep(m);
                add(m, SAVE, "Save\tCtrl+S", 0);
                add(m, SAVE_AS, "Save as...\tCtrl+Shift+S", 0);
                add(m, SAVE_ALL, "Save all\tCtrl+Alt+S", 0);
                sep(m);
                add(m, CLOSE_TAB, "Close tab\tCtrl+W", 0);
                add(m, CLOSE_WINDOW, "Close window\tCtrl+Shift+W", 0);
                add(m, EXIT, "Exit", 0);
            }
            Hit::Menu(1) => {
                add(m, UNDO, "Undo\tCtrl+Z", dis(!ro && SendMessageW(edit, EM_CANUNDO, 0, 0) != 0));
                sep(m);
                add(m, CUT, "Cut\tCtrl+X", dis(sel && !ro));
                add(m, COPY, "Copy\tCtrl+C", dis(sel));
                add(m, PASTE, "Paste\tCtrl+V", dis(!ro));
                add(m, DELETE, "Delete\tDel", dis(sel && !ro));
                sep(m);
                add(m, FIND, "Find\tCtrl+F", 0);
                add(m, FIND_NEXT, "Find next\tF3", 0);
                add(m, FIND_PREV, "Find previous\tShift+F3", 0);
                add(m, REPLACE, "Replace\tCtrl+H", 0);
                add(m, GOTO, "Go to...\tCtrl+G", 0);
                sep(m);
                add(m, SELECT_ALL, "Select all\tCtrl+A", 0);
                sep(m);
                let fonts = CreatePopupMenu();
                for (i, f) in FONTS.iter().enumerate() {
                    add(fonts, FONT_BASE + i, f, chk(self.font_name == *f));
                }
                sub(m, "Font", fonts);
            }
            Hit::Menu(_) => {
                let zoom = CreatePopupMenu();
                add(zoom, ZOOM_IN, "Zoom in\tCtrl+Plus", 0);
                add(zoom, ZOOM_OUT, "Zoom out\tCtrl+Minus", 0);
                add(zoom, ZOOM_RESET, "Restore default zoom\tCtrl+0", 0);
                sub(m, "Zoom", zoom);
                add(m, STATUS_BAR, "Status bar", chk(self.status_bar));
                add(m, WRAP, "Word wrap", chk(self.wrap));
            }
            _ => {
                let theme = CreatePopupMenu();
                let cur = THEME_PREF.load(Ordering::Relaxed) as usize;
                for (i, l) in ["System default", "Light", "Dark"].iter().enumerate() {
                    add(theme, THEME_BASE + i, l, chk(cur == i));
                }
                sub(m, "Theme", theme);
                let open = CreatePopupMenu();
                let mode = OPEN_MODE.load(Ordering::Relaxed) as usize;
                add(open, OPEN_MODE_BASE, "New tab", chk(mode == 0));
                add(open, OPEN_MODE_BASE + 1, "New window", chk(mode == 1));
                sub(m, "Open files in", open);
                sep(m);
                add(m, DEFAULT_APP, "Set as default app...", 0);
                add(m, CHECK_UPDATE, "Check for updates", 0);
                add(m, ABOUT, "About notefast", 0);
            }
        }
        let mut pt = POINT { x: if align == TPM_RIGHTALIGN { r.right } else { r.left }, y: r.bottom };
        ClientToScreen(self.hwnd, &mut pt);
        let id = TrackPopupMenuEx(m, align | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, self.hwnd, null());
        DestroyMenu(m);
        self.hover = Hit::None;
        InvalidateRect(self.hwnd, null(), 0);
        if id > 0 {
            self.command(id as usize);
        } else {
            SetFocus(self.docs[self.active].edit);
        }
    }

    fn command(&mut self, id: usize) {
        let edit = self.docs[self.active].edit;
        unsafe {
            match id {
                NEW_TAB => self.new_tab(),
                NEW_WINDOW => {
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).arg("--new").spawn();
                    }
                }
                OPEN => self.open_dialog(),
                SAVE => {
                    self.save_doc(self.active, false);
                }
                SAVE_AS => {
                    self.save_doc(self.active, true);
                }
                SAVE_ALL => self.save_all(),
                CLOSE_TAB => self.close_tab(self.active),
                CLOSE_WINDOW | EXIT => self.close_window(),
                UNDO => {
                    SendMessageW(edit, WM_UNDO, 0, 0);
                }
                CUT => {
                    SendMessageW(edit, WM_CUT, 0, 0);
                }
                COPY => {
                    SendMessageW(edit, WM_COPY, 0, 0);
                }
                PASTE => {
                    SendMessageW(edit, WM_PASTE, 0, 0);
                }
                DELETE => {
                    SendMessageW(edit, WM_CLEAR, 0, 0);
                }
                FIND => self.open_find(false),
                REPLACE => self.open_find(true),
                FIND_NEXT => self.find_step(true),
                FIND_PREV => self.find_step(false),
                GOTO => self.goto_line(),
                SELECT_ALL => {
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                }
                ZOOM_IN => self.set_zoom(self.zoom + 10),
                ZOOM_OUT => self.set_zoom(self.zoom.saturating_sub(10)),
                ZOOM_RESET => self.set_zoom(100),
                STATUS_BAR => self.toggle_status(),
                WRAP => self.set_wrap(!self.wrap),
                NEXT_TAB => self.cycle_tab(1),
                PREV_TAB => self.cycle_tab(-1),
                DEFAULT_APP => self.show_default_apps(),
                CHECK_UPDATE => self.check_updates(),
                ABOUT => self.show_about(),
                x if (OPEN_MODE_BASE..OPEN_MODE_BASE + 2).contains(&x) => {
                    OPEN_MODE.store((x - OPEN_MODE_BASE) as u8, Ordering::Relaxed);
                    save_settings();
                }
                x if (THEME_BASE..THEME_BASE + 3).contains(&x) => self.set_theme((x - THEME_BASE) as u8),
                x if (RECENT_BASE..RECENT_BASE + MAX_RECENT).contains(&x) => {
                    if let Some(p) = self.recent.get(x - RECENT_BASE).cloned() {
                        self.open_files(vec![p]);
                    }
                }
                x if (FONT_BASE..FONT_BASE + FONTS.len()).contains(&x) => {
                    self.font_name = FONTS[x - FONT_BASE].into();
                    self.make_edit_font();
                }
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------- window procedures

/// Word-wrap break rules. Windows only breaks lines at plain spaces, so text pasted with no-break or
/// other Unicode spaces (U+00A0, U+202F, ...) was cut in the middle of words. Treat them all as spaces.
unsafe extern "system" fn word_break(text: *mut u16, current: i32, count: i32, code: i32) -> i32 {
    if text.is_null() || count <= 0 {
        return 0;
    }
    let s = std::slice::from_raw_parts(text, count as usize);
    let n = count;
    let sp = |i: i32| matches!(s[i as usize], 32 | 9 | 10 | 13 | 0xA0 | 0x2000..=0x200B | 0x202F | 0x205F | 0x3000);
    let mut i = current.clamp(0, n);
    match code {
        2 => (i < n && sp(i)) as i32, // WB_ISDELIMITER
        0 => {
            // WB_LEFT: start of the word at or before `current`
            if i > 0 {
                i -= 1;
            }
            if sp(i) {
                while i > 0 && sp(i) {
                    i -= 1;
                }
                if i == 0 && sp(0) {
                    return 0;
                }
            }
            while i > 0 && !sp(i) {
                i -= 1;
            }
            if sp(i) {
                i += 1;
            }
            i
        }
        _ => {
            // WB_RIGHT: start of the next word
            if i > 0 {
                i -= 1;
            }
            if i < n && sp(i) {
                while i < n && sp(i) {
                    i += 1;
                }
            } else {
                while i < n && !sp(i) {
                    i += 1;
                }
                while i < n && sp(i) {
                    i += 1;
                }
            }
            i
        }
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let old = OLD_EDIT_PROC;
    if msg == WM_MOUSEWHEEL && GetKeyState(VK_CONTROL as i32) < 0 {
        let delta = ((wparam >> 16) & 0xFFFF) as i16;
        if let Some(a) = try_app() {
            a.command(if delta > 0 { ZOOM_IN } else { ZOOM_OUT });
        }
        return 0;
    }
    let r = CallWindowProcW(old, hwnd, msg, wparam, lparam);
    if matches!(msg, WM_KEYUP | WM_KEYDOWN | WM_LBUTTONUP | WM_LBUTTONDOWN | WM_CHAR | WM_PASTE | WM_CUT | WM_UNDO) || (msg == WM_MOUSEMOVE && wparam & 1 != 0) {
        if let Some(a) = try_app() {
            SetTimer(a.hwnd, TIMER_STATUS, 30, None);
        }
    }
    r
}

unsafe fn frame_thickness(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

fn hit_from_ht(ht: u32) -> Hit {
    match ht {
        HTMINBUTTON => Hit::Min,
        HTMAXBUTTON => Hit::Max,
        HTCLOSE => Hit::Close,
        _ => Hit::None,
    }
}

impl App {
    fn set_hover(&mut self, h: Hit) {
        if self.hover != h {
            self.hover = h;
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
    }
}

unsafe fn track(hwnd: HWND, flags: u32) {
    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
    TrackMouseEvent(&mut t);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCALCSIZE && wparam != 0 {
        // Drop the caption: the client area starts at the window's top edge.
        let p = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
        let top = p.rgrc[0].top;
        let r = DefWindowProcW(hwnd, WM_NCCALCSIZE, wparam, lparam);
        p.rgrc[0].top = top + if IsZoomed(hwnd) != 0 { frame_thickness(hwnd) } else { 0 };
        return r;
    }
    let Some(a) = try_app().filter(|a| a.hwnd == hwnd) else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    match msg {
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wparam, lparam);
            if r != HTCLIENT as isize {
                return r;
            }
            let mut pt = POINT { x: lo(lparam), y: hi(lparam) };
            ScreenToClient(hwnd, &mut pt);
            if IsZoomed(hwnd) == 0 && pt.y < GetSystemMetricsForDpi(SM_CYSIZEFRAME, a.dpi as u32) {
                return HTTOP as isize;
            }
            (match a.hit(pt.x, pt.y) {
                Hit::Min => HTMINBUTTON,
                Hit::Max => HTMAXBUTTON, // also what makes Windows 11 offer Snap Layouts
                Hit::Close => HTCLOSE,
                Hit::Caption => HTCAPTION,
                _ => HTCLIENT,
            }) as isize
        }
        WM_NCMOUSEMOVE => {
            a.set_hover(hit_from_ht(wparam as u32));
            if !a.tracking_nc {
                a.tracking_nc = true;
                track(hwnd, TME_LEAVE | TME_NONCLIENT);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCMOUSELEAVE => {
            a.tracking_nc = false;
            a.set_hover(Hit::None);
            0
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if hit_from_ht(wparam as u32) != Hit::None => 0,
        WM_NCLBUTTONUP if hit_from_ht(wparam as u32) != Hit::None => {
            match hit_from_ht(wparam as u32) {
                Hit::Min => {
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
                Hit::Max => {
                    ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE });
                }
                _ => {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            a.set_hover(a.hit(lo(lparam), hi(lparam)));
            if !a.tracking {
                a.tracking = true;
                track(hwnd, TME_LEAVE);
            }
            0
        }
        WM_MOUSELEAVE => {
            a.tracking = false;
            a.set_hover(Hit::None);
            0
        }
        WM_LBUTTONDOWN => {
            match a.hit(lo(lparam), hi(lparam)) {
                Hit::Tab(i) => a.select_tab(i),
                Hit::TabClose(i) => a.close_tab(i),
                Hit::Plus => a.new_tab(),
                h @ (Hit::Menu(_) | Hit::Gear) => {
                    a.hover = h;
                    a.popup(h)
                }
                _ => {}
            }
            0
        }
        WM_PAINT => {
            a.paint();
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            a.layout();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(lparam as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT { x: a.s(480), y: a.s(320) };
            0
        }
        WM_DPICHANGED => {
            a.dpi = (wparam & 0xFFFF) as i32;
            let r = &*(lparam as *const RECT);
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            a.make_fonts();
            a.layout();
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC if a.find_doc(lparam as HWND).is_some() => {
            let p = pal(a.dark);
            SetTextColor(wparam as HDC, p.fg);
            SetBkColor(wparam as HDC, p.editor);
            a.edit_brush as LRESULT
        }
        WM_COMMAND => {
            let (id, code) = (wparam & 0xFFFF, (wparam >> 16) & 0xFFFF);
            if id == EDIT_ID {
                if code == EN_CHANGE as usize {
                    if let Some(ix) = a.find_doc(lparam as HWND) {
                        if !a.docs[ix].dirty {
                            a.docs[ix].dirty = true;
                            a.update_title();
                            a.invalidate_title();
                        }
                        SetTimer(hwnd, TIMER_CHARS, 250, None);
                    }
                }
            } else {
                a.command(id);
            }
            0
        }
        WM_TIMER => {
            KillTimer(hwnd, wparam);
            if wparam == TIMER_STATUS {
                a.fix_scrollbars();
                a.update_pos();
            } else if wparam == TIMER_CHARS {
                a.update_chars();
                a.fix_scrollbars();
                a.update_pos();
            }
            0
        }
        WM_SETFOCUS => {
            if !a.docs.is_empty() && !dlg::is_open() {
                SetFocus(a.docs[a.active].edit);
            }
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) != 0 && !a.docs.is_empty() && !dlg::is_open() && !find::contains(GetFocus()) {
                SetFocus(a.docs[a.active].edit);
            }
            0
        }
        WM_SETTINGCHANGE => {
            if THEME_PREF.load(Ordering::Relaxed) == 0 && system_dark() != a.dark {
                a.apply_theme();
            }
            0
        }
        WM_DROPFILES => {
            let drop = wparam as _;
            let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            let mut paths = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(drop, i, null_mut(), 0) as usize;
                let mut b = vec![0u16; len + 1];
                DragQueryFileW(drop, i, b.as_mut_ptr(), len as u32 + 1);
                paths.push(PathBuf::from(from_wide(&b)));
            }
            DragFinish(drop);
            a.open_files(paths);
            0
        }
        WM_COPYDATA => {
            let cds = &*(lparam as *const COPYDATASTRUCT);
            if cds.dwData == 0x4E54 {
                let text = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                let paths: Vec<PathBuf> = String::from_utf16_lossy(text).split('\n').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
                // Opened later: the sender waits for this call, and a dialog may be needed.
                PostMessageW(hwnd, WM_OPEN_PATHS, 0, Box::into_raw(Box::new(paths)) as isize);
                return 1;
            }
            0
        }
        WM_OPEN_PATHS => {
            if dlg::is_open() {
                // A card is up: try again once it is gone instead of stacking another.
                std::thread::sleep(std::time::Duration::from_millis(50));
                PostMessageW(hwnd, WM_OPEN_PATHS, 0, lparam);
                return 0;
            }
            for p in *Box::from_raw(lparam as *mut Vec<PathBuf>) {
                a.open_path(p);
            }
            0
        }
        WM_UPDATE => {
            let m = *Box::from_raw(lparam as *mut UpdMsg);
            a.on_update_msg(m);
            0
        }
        WM_CLOSE => {
            a.close_window();
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------- entry

pub fn run(initial: Vec<PathBuf>, offer_install: bool) {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let icon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, 32, 32, 0) as HICON;
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = hinst;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hIcon = icon;
        RegisterClassW(&wc);

        let mut a = Box::new(App {
            hwnd: null_mut(),
            dpi: 96,
            dark: is_dark(),
            docs: Vec::new(),
            active: 0,
            status_bar: true,
            wrap: true,
            zoom: 100,
            font_name: "Consolas".into(),
            recent: load_recent(),
            hover: Hit::None,
            tracking: false,
            tracking_nc: false,
            pos: (1, 1),
            chars: 0,
            longest_px: 0,
            ui: null_mut(),
            ui_bold: null_mut(),
            small: null_mut(),
            icons: null_mut(),
            icons_small: null_mut(),
            edit_font: null_mut(),
            edit_brush: null_mut(),
            icon: null_mut(),
            icon_face: icon_face_name(),
            upd_release: None,
            upd_installed: false,
            closing: false,
        });
        APP = &mut *a;
        std::mem::forget(a);
        let a = app();

        let title = wide("notefast");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, null_mut(), null_mut(), hinst, null());
        if hwnd.is_null() {
            return;
        }
        a.hwnd = hwnd;
        a.dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let sz = 16 * a.dpi / 96;
        a.icon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, sz, sz, 0) as HICON;
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
        a.make_fonts();
        a.apply_theme();
        // Size: 900x640 logical, centred.
        let (w, h) = (a.s(900), a.s(640));
        let sw = GetSystemMetricsForDpi(SM_CXSCREEN, a.dpi as u32);
        let sh = GetSystemMetricsForDpi(SM_CYSCREEN, a.dpi as u32);
        SetWindowPos(hwnd, null_mut(), (sw - w) / 2, (sh - h) / 2, w, h, SWP_NOZORDER | SWP_FRAMECHANGED);
        if offer_install {
            // Nothing else is shown until the app is installed; the installed copy takes over.
            a.install_first(&initial);
            DestroyWindow(hwnd);
            return;
        }
        DragAcceptFiles(hwnd, 1);
        for p in initial {
            a.open_path(p);
        }
        if a.docs.is_empty() {
            a.new_tab();
        }
        ShowWindow(hwnd, SW_SHOW);
        a.after_switch();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                if find::pre_translate(&msg) {
                    continue;
                }
                if GetAncestor(msg.hwnd, GA_ROOT) == hwnd {
                    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                    let shift = GetKeyState(VK_SHIFT as i32) < 0;
                    let alt = GetKeyState(VK_MENU as i32) < 0;
                    if let Some(k) = KEYS.iter().find(|k| k.3 as usize == msg.wParam && k.0 == ctrl && k.1 == shift && k.2 == alt) {
                        PostMessageW(hwnd, WM_COMMAND, k.4, 0);
                        continue;
                    }
                }
            } else if find::contains(msg.hwnd) && find::pre_translate(&msg) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if RESTART.load(Ordering::Relaxed) {
            update::restart();
        }
    }
}
