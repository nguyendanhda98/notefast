#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod instance;
mod update;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use gpui_kit::{
    actions,
    base::input::{InputEvent, TextareaState},
    component::{
        button::{Button, ButtonVariants},
        h_flex,
        input::{self as inp, Input, InputState, Position, Textarea},
        menu::{DropdownMenu, PopupMenuItem},
        v_flex, ActiveTheme, Icon, IconName, Sizable, Theme, ThemeMode, TitleBar,
    },
    prelude::FluentBuilder as _,
    *,
};

actions!(
    noterust,
    [
        NewTab, NewWindow, OpenFile, Save, SaveAs, SaveAll, CloseTab, CloseWindow, Exit, Find,
        FindNext, FindPrev, ReplaceText, GoTo, ZoomIn, ZoomOut, ZoomReset, ToggleStatusBar,
        ToggleWordWrap, NextTab, PrevTab
    ]
);

const DEFAULT_FONT: &str = "Consolas";
const FONTS: [&str; 5] = ["Consolas", "Cascadia Mono", "Courier New", "Segoe UI", "Arial"];
const BASE_FONT_PX: f32 = 15.0;
const MAX_RECENT: usize = 10;

// ---------------------------------------------------------------- file I/O

#[derive(Clone, Copy, PartialEq, Eq)]
enum Enc {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Enc {
    fn label(self) -> &'static str {
        match self {
            Enc::Utf8 => "UTF-8",
            Enc::Utf8Bom => "UTF-8 with BOM",
            Enc::Utf16Le => "UTF-16 LE",
            Enc::Utf16Be => "UTF-16 BE",
        }
    }
}

struct Loaded {
    text: String,
    crlf: bool,
    enc: Enc,
    /// Opened for viewing only, because saving could damage the file.
    read_only: bool,
}

impl Loaded {
    fn empty() -> Self {
        // New documents use Windows line endings, like Notepad.
        Loaded { text: String::new(), crlf: true, enc: Enc::Utf8, read_only: false }
    }
}

/// Why a file can't be edited safely.
#[derive(Clone, Copy)]
enum Issue {
    Binary,
    NotUtf8,
}

fn decode(bytes: Vec<u8>) -> (Loaded, Option<Issue>) {
    let (enc, text, issue) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        match String::from_utf8(rest.to_vec()) {
            Ok(t) => (Enc::Utf8Bom, t, None),
            Err(e) => (Enc::Utf8Bom, String::from_utf8_lossy(e.as_bytes()).into_owned(), Some(Issue::NotUtf8)),
        }
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        let issue = (bytes.len() % 2 != 0).then_some(Issue::NotUtf8);
        (if le { Enc::Utf16Le } else { Enc::Utf16Be }, String::from_utf16_lossy(&units), issue)
    } else if bytes.iter().take(8192).any(|&b| b == 0) {
        (Enc::Utf8, String::from_utf8_lossy(&bytes).into_owned(), Some(Issue::Binary))
    } else {
        match String::from_utf8(bytes) {
            Ok(t) => (Enc::Utf8, t, None),
            Err(e) => (Enc::Utf8, String::from_utf8_lossy(e.as_bytes()).into_owned(), Some(Issue::NotUtf8)),
        }
    };
    let crlf = text.contains("\r\n");
    let text = if crlf { text.replace("\r\n", "\n") } else { text };
    (Loaded { text, crlf, enc, read_only: false }, issue)
}

fn recent_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("noterust").join("recent.txt"))
}

fn load_recent() -> Vec<PathBuf> {
    recent_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
        .unwrap_or_default()
}

fn save_recent(list: &[PathBuf]) {
    if let Some(f) = recent_file() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text: Vec<String> = list.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let _ = std::fs::write(f, text.join("\n"));
    }
}

fn file_name(path: &Option<PathBuf>) -> String {
    path.as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into())
}

const AUTHOR: &str = "Nguyễn Danh Đa";
const LICENSE: &str = "MIT";
fn repo_url() -> String {
    format!("https://github.com/{}", update::REPO)
}

/// Set when the app should start itself again once its last window has closed.
static RESTART_ON_EXIT: AtomicBool = AtomicBool::new(false);
/// 0 = follow the system, 1 = light, 2 = dark. Shared by every window.
static THEME_PREF: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemePref {
    System,
    Light,
    Dark,
}

impl ThemePref {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::System,
        }
    }
}

fn settings_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("noterust").join("settings.txt"))
}

fn load_theme_pref() {
    let v = settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("theme=").map(str::to_string)))
        .map(|t| match t.trim() {
            "light" => 1,
            "dark" => 2,
            _ => 0,
        })
        .unwrap_or(0);
    THEME_PREF.store(v, Ordering::Relaxed);
}

fn save_theme_pref(pref: ThemePref) {
    if let Some(f) = settings_file() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let name = match pref {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
        };
        let _ = std::fs::write(f, format!("theme={name}\n"));
    }
}

fn apply_theme(pref: ThemePref, window: &mut Window, cx: &mut App) {
    match pref {
        ThemePref::System => Theme::sync_system_appearance(Some(window), cx),
        ThemePref::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        ThemePref::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
}

struct Palette {
    /// Strip behind the tabs.
    title: Hsla,
    /// Active tab, menu row and footer.
    header: Hsla,
    /// Text area.
    editor: Hsla,
    tab_hover: Hsla,
    btn_hover: Hsla,
    divider: Hsla,
}

/// Same lightness steps as Notepad (title < header < editor), in neutral grays.
fn palette(dark: bool) -> Palette {
    let c = |x: u32| -> Hsla { rgb(x).into() };
    if dark {
        Palette {
            title: c(0x0c0c0c),
            header: c(0x202020),
            editor: c(0x272727),
            tab_hover: c(0x202020),
            btn_hover: c(0x333333),
            divider: c(0x3a3a3a),
        }
    } else {
        Palette {
            title: c(0xe6e6e6),
            header: c(0xf6f6f6),
            editor: c(0xffffff),
            tab_hover: c(0xf0f0f0),
            btn_hover: c(0xdedede),
            divider: c(0xd0d0d0),
        }
    }
}

// ---------------------------------------------------------------- model

struct Doc {
    editor: Entity<TextareaState>,
    path: Option<PathBuf>,
    dirty: bool,
    crlf: bool,
    enc: Enc,
    read_only: bool,
    _subs: Vec<Subscription>,
}

struct Confirm {
    editor: Entity<TextareaState>,
    closing_window: bool,
}

#[derive(Clone, Copy)]
enum Choice {
    Save,
    Discard,
    Cancel,
}

/// A message box with custom buttons (about, update progress and results).
struct Info {
    title: String,
    lines: Vec<String>,
    buttons: Vec<(&'static str, InfoAction)>,
}

#[derive(Clone)]
enum InfoAction {
    Close,
    OpenRepo,
    Install(update::Release),
    Restart,
    /// Open this file read-only, as text with undecodable bytes replaced.
    OpenReadOnly(PathBuf),
    OpenDefaultApps,
}

struct Notepad {
    focus: FocusHandle,
    docs: Vec<Doc>,
    active: usize,
    status_bar: bool,
    word_wrap: bool,
    zoom: u32,
    font: SharedString,
    recent: Vec<PathBuf>,
    goto: Option<(Entity<InputState>, Vec<Subscription>)>,
    force_close: bool,
    confirm: Option<Confirm>,
    info: Option<Info>,
    info_seq: u64,
    _appearance: Subscription,
}

impl Notepad {
    fn new(initial: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        apply_theme(ThemePref::from_u8(THEME_PREF.load(Ordering::Relaxed)), window, cx);
        let appearance = window.observe_window_appearance(|window, cx| {
            if THEME_PREF.load(Ordering::Relaxed) == 0 {
                Theme::sync_system_appearance(Some(window), cx);
            }
        });
        let me = cx.entity().downgrade();
        let handle = window.window_handle();
        cx.update_global::<Windows, _>(|w, _| w.0.push((handle, me)));
        let mut this = Self {
            focus: cx.focus_handle(),
            docs: Vec::new(),
            active: 0,
            status_bar: true,
            word_wrap: true,
            zoom: 100,
            font: DEFAULT_FONT.into(),
            recent: load_recent(),
            goto: None,
            force_close: false,
            confirm: None,
            info: None,
            info_seq: 0,
            _appearance: appearance,
        };
        for p in initial {
            this.open_path(p, window, cx);
        }
        if this.docs.is_empty() {
            this.new_tab(window, cx);
        }

        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |t, cx| t.should_close(window, cx)).unwrap_or(true)
        });
        this.update_title(window);
        this
    }

    fn doc(&self) -> &Doc {
        &self.docs[self.active]
    }

    fn update_title(&self, window: &mut Window) {
        let d = self.doc();
        let star = if d.dirty { "*" } else { "" };
        window.set_window_title(&format!("{star}{} - noterust", file_name(&d.path)));
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let h = self.doc().editor.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    }

    fn find_doc(&self, editor: &Entity<TextareaState>) -> Option<usize> {
        self.docs.iter().position(|d| &d.editor == editor)
    }

    // ---- documents

    fn make_doc(
        &mut self,
        loaded: Loaded,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Doc {
        let wrap = self.word_wrap;
        let editor = cx.new(|cx| TextareaState::new(window, cx).searchable(true).soft_wrap(wrap));
        editor.update(cx, |e, cx| e.set_value(loaded.text, window, cx));
        let on_event = cx.subscribe_in(&editor, window, |this, ed, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change) {
                if let Some(ix) = this.find_doc(ed) {
                    if !this.docs[ix].dirty {
                        this.docs[ix].dirty = true;
                        this.update_title(window);
                    }
                    cx.notify();
                }
            }
        });
        // Cursor moves re-render the status bar.
        let on_notify = cx.observe(&editor, |_, _, cx| cx.notify());
        Doc {
            editor,
            path,
            dirty: false,
            crlf: loaded.crlf,
            enc: loaded.enc,
            read_only: loaded.read_only,
            _subs: vec![on_event, on_notify],
        }
    }

    fn push_doc(&mut self, doc: Doc, window: &mut Window, cx: &mut Context<Self>) {
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.update_title(window);
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.make_doc(Loaded::empty(), None, window, cx);
        self.push_doc(doc, window, cx);
    }

    fn select_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.docs.len() {
            self.active = ix;
            self.goto = None;
            self.update_title(window);
            self.focus_editor(window, cx);
            cx.notify();
        }
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.docs.len() as isize;
        let ix = (self.active as isize + delta).rem_euclid(n) as usize;
        self.select_tab(ix, window, cx);
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.docs.iter().position(|d| d.path.as_ref() == Some(&path)) {
            self.select_tab(ix, window, cx);
            return;
        }
        let loaded = match std::fs::read(&path) {
            Ok(b) => {
                let (loaded, issue) = decode(b);
                if let Some(issue) = issue {
                    self.warn_unsafe(path, issue, window, cx);
                    return;
                }
                loaded
            }
            // A file that doesn't exist yet becomes a new document with that name.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded::empty(),
            Err(e) => {
                self.show_info(
                    "Can't open file",
                    vec![path.to_string_lossy().into_owned(), e.to_string()],
                    vec![("Close", InfoAction::Close)],
                    window,
                    cx,
                );
                return;
            }
        };
        self.add_loaded(loaded, path, window, cx);
    }

    fn warn_unsafe(&mut self, path: PathBuf, issue: Issue, window: &mut Window, cx: &mut Context<Self>) {
        let why = match issue {
            Issue::Binary => "This looks like a binary file, not text.",
            Issue::NotUtf8 => "This file isn't valid UTF-8 text.",
        };
        self.show_info(
            "Open this file?",
            vec![
                file_name(&Some(path.clone())),
                why.into(),
                "It can be opened read-only; saving over it is disabled so it can't be damaged.".into(),
            ],
            vec![("Open read-only", InfoAction::OpenReadOnly(path)), ("Cancel", InfoAction::Close)],
            window,
            cx,
        );
    }

    fn add_loaded(&mut self, loaded: Loaded, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.make_doc(loaded, Some(path.clone()), window, cx);
        // An untouched empty "Untitled" tab is replaced, like Notepad does.
        let replace_ix = (self.docs.len() == 1
            && self.docs[0].path.is_none()
            && !self.docs[0].dirty)
            .then_some(0);
        match replace_ix {
            Some(ix) => {
                self.docs[ix] = doc;
                self.active = ix;
                self.update_title(window);
                self.focus_editor(window, cx);
                cx.notify();
            }
            None => self.push_doc(doc, window, cx),
        }
        self.remember(path);
    }

    fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
        save_recent(&self.recent);
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |this, window, cx| {
                    for p in paths {
                        this.open_path(p, window, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    // ---- saving

    /// Writes the document to `path`. Returns whether it succeeded.
    fn write(&mut self, ix: usize, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let d = &self.docs[ix];
        let mut text = d.editor.read(cx).value().to_string();
        if d.crlf {
            text = text.replace('\n', "\r\n");
        }
        let mut out = Vec::with_capacity(text.len() + 3);
        match d.enc {
            Enc::Utf8 => out.extend_from_slice(text.as_bytes()),
            Enc::Utf8Bom => {
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
                out.extend_from_slice(text.as_bytes());
            }
            Enc::Utf16Le | Enc::Utf16Be => {
                let le = d.enc == Enc::Utf16Le;
                out.extend_from_slice(if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
                for u in text.encode_utf16() {
                    out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
                }
            }
        }
        if std::fs::write(&path, out).is_err() {
            return false;
        }
        self.docs[ix].path = Some(path.clone());
        self.docs[ix].dirty = false;
        self.docs[ix].read_only = false;
        self.remember(path);
        self.update_title(window);
        cx.notify();
        true
    }

    /// Saves a document, asking for a path if it has none. `then` runs after a successful save.
    fn save_doc(
        &mut self,
        editor: Entity<TextareaState>,
        force_dialog: bool,
        then: Option<Box<dyn FnOnce(&mut Self, &mut Window, &mut Context<Self>)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.find_doc(&editor) else { return };
        let force_dialog = force_dialog || self.docs[ix].read_only;
        if let (Some(p), false) = (self.docs[ix].path.clone(), force_dialog) {
            if self.write(ix, p, window, cx) {
                if let Some(f) = then {
                    f(self, window, cx);
                }
            }
            return;
        }
        let dir = self.docs[ix]
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let name = self.docs[ix].path.as_ref().map(|_| file_name(&self.docs[ix].path));
        let rx = cx.prompt_for_new_path(&dir, name.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                this.update_in(cx, |this, window, cx| {
                    if let Some(ix) = this.find_doc(&editor) {
                        if this.write(ix, path, window, cx) {
                            if let Some(f) = then {
                                f(this, window, cx);
                            }
                        }
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn save_active(&mut self, force_dialog: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ed = self.doc().editor.clone();
        self.save_doc(ed, force_dialog, None, window, cx);
    }

    fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let eds: Vec<_> = self.docs.iter().filter(|d| d.dirty).map(|d| d.editor.clone()).collect();
        for ed in eds {
            self.save_doc(ed, false, None, window, cx);
        }
    }

    // ---- closing

    fn remove_doc(&mut self, editor: &Entity<TextareaState>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.find_doc(editor) else { return };
        if self.docs.len() == 1 {
            self.force_close = true;
            window.remove_window();
            return;
        }
        self.docs.remove(ix);
        if self.active > ix || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1).min(self.docs.len() - 1);
        }
        self.update_title(window);
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.docs.get(ix) else { return };
        let editor = d.editor.clone();
        if !d.dirty {
            self.remove_doc(&editor, window, cx);
            return;
        }
        self.ask_save(editor, false, window, cx);
    }

    /// Shows the "Do you want to save changes?" dialog for one document.
    fn ask_save(
        &mut self,
        editor: Entity<TextareaState>,
        closing_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.find_doc(&editor) {
            self.active = ix;
            self.update_title(window);
        }
        self.confirm = Some(Confirm { editor, closing_window });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ---- settings, updates, about

    fn set_theme(&mut self, pref: ThemePref, window: &mut Window, cx: &mut Context<Self>) {
        THEME_PREF.store(pref as u8, Ordering::Relaxed);
        save_theme_pref(pref);
        apply_theme(pref, window, cx);
        cx.notify();
    }

    fn show_info(
        &mut self,
        title: &str,
        lines: Vec<String>,
        buttons: Vec<(&'static str, InfoAction)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.info_seq += 1;
        self.info = Some(Info { title: title.into(), lines, buttons });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_info(
            "noterust",
            vec![
                format!("Version {}", update::VERSION),
                format!("Author: {AUTHOR}"),
                format!("Repository: {}", repo_url()),
                format!("License: {LICENSE}"),
            ],
            vec![("Open repository", InfoAction::OpenRepo), ("Close", InfoAction::Close)],
            window,
            cx,
        );
    }

    fn show_default_apps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_info(
            "Set as default app",
            vec![
                "Windows only lets you choose default apps yourself.".into(),
                "In Default apps, pick a file type (for example .txt) and choose noterust.".into(),
            ],
            vec![("Open Default apps", InfoAction::OpenDefaultApps), ("Close", InfoAction::Close)],
            window,
            cx,
        );
    }

    fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_info(
            "Check for updates",
            vec!["Checking for updates...".into()],
            vec![("Close", InfoAction::Close)],
            window,
            cx,
        );
        let seq = self.info_seq;
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async { update::check() }).await;
            this.update_in(cx, |this, window, cx| {
                if this.info_seq != seq {
                    return; // the user closed the dialog meanwhile
                }
                match result {
                    Ok(update::Check::UpToDate) => this.show_info(
                        "You're up to date",
                        vec![format!("noterust {} is the latest version.", update::VERSION)],
                        vec![("Close", InfoAction::Close)],
                        window,
                        cx,
                    ),
                    Ok(update::Check::Available(r)) => this.show_info(
                        "Update available",
                        vec![format!("Version {} is available. You have {}.", r.version, update::VERSION)],
                        vec![("Update now", InfoAction::Install(r)), ("Later", InfoAction::Close)],
                        window,
                        cx,
                    ),
                    Err(e) => this.show_info(
                        "Couldn't check for updates",
                        vec![e],
                        vec![("Close", InfoAction::Close)],
                        window,
                        cx,
                    ),
                }
            })
            .ok();
        })
        .detach();
    }

    fn install_update(&mut self, release: update::Release, window: &mut Window, cx: &mut Context<Self>) {
        self.show_info(
            "Updating",
            vec![format!("Downloading version {}...", release.version)],
            vec![],
            window,
            cx,
        );
        let seq = self.info_seq;
        cx.spawn_in(window, async move |this, cx| {
            let r = release.clone();
            let result = cx.background_executor().spawn(async move { update::install(&r) }).await;
            this.update_in(cx, |this, window, cx| {
                if this.info_seq != seq {
                    return;
                }
                match result {
                    Ok(()) => this.show_info(
                        "Update installed",
                        vec![format!("Restart noterust to start version {}.", release.version)],
                        vec![("Restart now", InfoAction::Restart), ("Later", InfoAction::Close)],
                        window,
                        cx,
                    ),
                    Err(e) => this.show_info(
                        "Update failed",
                        vec![e],
                        vec![("Close", InfoAction::Close)],
                        window,
                        cx,
                    ),
                }
            })
            .ok();
        })
        .detach();
    }

    fn info_choice(&mut self, action: InfoAction, window: &mut Window, cx: &mut Context<Self>) {
        self.info = None;
        self.info_seq += 1;
        match action {
            InfoAction::Close => {
                self.focus_editor(window, cx);
                cx.notify();
            }
            InfoAction::OpenRepo => {
                cx.open_url(&repo_url());
                self.focus_editor(window, cx);
                cx.notify();
            }
            InfoAction::Install(r) => self.install_update(r, window, cx),
            InfoAction::OpenReadOnly(path) => {
                let (mut loaded, _) = decode(std::fs::read(&path).unwrap_or_default());
                loaded.read_only = true;
                self.add_loaded(loaded, path, window, cx);
            }
            InfoAction::OpenDefaultApps => {
                let _ = std::process::Command::new("explorer.exe").arg("ms-settings:defaultapps").spawn();
                self.focus_editor(window, cx);
                cx.notify();
            }
            InfoAction::Restart => {
                RESTART_ON_EXIT.store(true, Ordering::Relaxed);
                if self.should_close(window, cx) {
                    self.force_close = true;
                    window.remove_window();
                }
            }
        }
    }

    fn confirm_choice(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Confirm { editor, closing_window }) = self.confirm.take() else { return };
        let ed = editor.clone();
        // What happens once this document is dealt with.
        let proceed = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if closing_window {
                if this.should_close(window, cx) {
                    this.force_close = true;
                    window.remove_window();
                }
            } else {
                this.remove_doc(&ed, window, cx);
            }
        };
        match choice {
            Choice::Cancel => {
                RESTART_ON_EXIT.store(false, Ordering::Relaxed);
                self.focus_editor(window, cx);
                cx.notify();
            }
            Choice::Discard => {
                if let Some(ix) = self.find_doc(&editor) {
                    self.docs[ix].dirty = false;
                }
                proceed(self, window, cx);
            }
            Choice::Save => self.save_doc(editor, false, Some(Box::new(proceed)), window, cx),
        }
    }

    /// Called when the window is asked to close. Returns true when it may close now.
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.force_close {
            return true;
        }
        match self.docs.iter().find(|d| d.dirty).map(|d| d.editor.clone()) {
            None => true,
            Some(editor) => {
                self.ask_save(editor, true, window, cx);
                false
            }
        }
    }

    fn exit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close(window, cx) {
            cx.quit();
        }
        // Otherwise the prompt's "Discard" closes this window, which quits when it is the last.
    }

    // ---- search / navigation

    fn with_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TextareaState, &mut Context<TextareaState>),
    ) {
        let ed = self.doc().editor.clone();
        ed.update(cx, f);
        self.focus_editor(window, cx);
    }

    fn open_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Line number"));
        let on_event = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => {
                let line: usize = input.read(cx).value().trim().parse().unwrap_or(0);
                this.goto = None;
                if line > 0 {
                    let ed = this.doc().editor.clone();
                    ed.update(cx, |e, cx| e.set_cursor_position(Position::new(line as u32 - 1, 0), window, cx));
                }
                this.focus_editor(window, cx);
                cx.notify();
            }
            InputEvent::Blur => {
                this.goto = None;
                cx.notify();
            }
            _ => {}
        });
        let handle = input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.goto = Some((input, vec![on_event]));
        cx.notify();
    }

    // ---- view

    fn set_zoom(&mut self, zoom: u32, cx: &mut Context<Self>) {
        self.zoom = zoom.clamp(10, 500);
        cx.notify();
    }

    fn set_wrap(&mut self, wrap: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.word_wrap = wrap;
        for d in &self.docs {
            d.editor.update(cx, |e, cx| e.set_soft_wrap(wrap, window, cx));
        }
        cx.notify();
    }

    // ---- rendering pieces

    fn render_titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        const TITLE_H: f32 = 42.;
        const TAB_H: f32 = 30.;
        let this = cx.entity();
        let theme = cx.theme();
        let fg = theme.foreground;
        let pal = palette(theme.is_dark());
        let (header, tab_hover, btn_hover) = (pal.header, pal.tab_hover, pal.btn_hover);

        // Tabs start wide and narrow evenly once they no longer fit.
        // Reserved: logo (48) + "+" (38) + three caption buttons (3 x 46) + slack.
        let avail = f32::from(window.viewport_size().width) - (48. + 38. + 138. + 4.);
        let tab_w = (avail / self.docs.len() as f32 - 1.).clamp(48., 238.);

        let tabs = self.docs.iter().enumerate().map(|(i, d)| {
            let active = i == self.active;
            let marker = if d.dirty {
                Some(div().child("\u{25CF}").into_any_element())
            } else if active {
                Some(Icon::new(IconName::Close).small().into_any_element())
            } else {
                None
            };
            let select = this.clone();
            let close = this.clone();
            h_flex()
                .id(("tab", i))
                .h(px(TAB_H))
                .items_center()
                .gap_2()
                .pl(px(8.))
                .pr(px(8.))
                .w(px(tab_w))
                .flex_none()
                .rounded_t_lg()
                .occlude()
                .text_size(px(13.))
                .text_color(fg)
                .when(active, |t| t.bg(header).font_weight(FontWeight::SEMIBOLD))
                .when(!active, |t| t.hover(move |s| s.bg(tab_hover)))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    select.update(cx, |t, cx| t.select_tab(i, window, cx));
                })
                .child(div().flex_1().min_w_0().truncate().child(file_name(&d.path)))
                .children(marker.map(|m| {
                    div()
                        .id(("close", i))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded_md()
                        .occlude()
                        .hover(move |s| s.bg(btn_hover))
                        .child(m)
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            close.update(cx, |t, cx| t.close_tab(i, window, cx));
                        })
                }))
        });

        let new_tab = {
            let this = this.clone();
            div().flex_none().h_full().pt(px(12.)).ml(px(8.)).child(
                div()
                    .id("new-tab")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(TAB_H))
                    .rounded_md()
                    .text_color(fg)
                    .occlude()
                    .hover(move |s| s.bg(btn_hover))
                    .child(Icon::new(IconName::Plus).small())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, window, cx| {
                        this.update(cx, |t, cx| t.new_tab(window, cx));
                    }),
            )
        };

        let logo = div()
            .w(px(48.))
            .h_full()
            .pt(px(12.))
            .flex_none()
            .flex()
            .justify_center()
            .child(
                div().h(px(TAB_H)).flex().items_center().child(
                    div()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(3.5))
                        .px(px(3.5))
                        .w(px(16.))
                        .h(px(20.))
                        .rounded_sm()
                        .bg(rgb(0x4cc2ff))
                        .child(div().h(px(1.5)).bg(rgb(0xffffff)))
                        .child(div().h(px(1.5)).bg(rgb(0xffffff)))
                        .child(div().h(px(1.5)).bg(rgb(0xffffff))),
                ),
            );

        // Caption buttons, 46 px wide like the system ones; Windows handles the clicks.
        let maximized = window.is_maximized();
        let caption = move |id: &'static str, area: WindowControlArea, icon: IconName, close: bool| {
            div()
                .id(id)
                .w(px(46.))
                .h(px(TITLE_H))
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg)
                .window_control_area(area)
                .hover(move |s| {
                    if close {
                        s.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                    } else {
                        s.bg(btn_hover)
                    }
                })
                .child(Icon::new(icon).xsmall())
        };

        h_flex()
            .w_full()
            .h(px(TITLE_H))
            .bg(pal.title)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        h_flex()
                            .h_full()
                            .items_start()
                            .child(logo)
                            .child(h_flex().h_full().pt(px(12.)).items_end().gap_px().children(tabs))
                            .child(new_tab),
                    ),
            )
            .child(
                h_flex()
                    .h_full()
                    .flex_none()
                    .child(caption("cap-min", WindowControlArea::Min, IconName::WindowMinimize, false))
                    .child(caption(
                        "cap-max",
                        WindowControlArea::Max,
                        if maximized { IconName::WindowRestore } else { IconName::WindowMaximize },
                        false,
                    ))
                    .child(caption("cap-close", WindowControlArea::Close, IconName::WindowClose, true)),
            )
    }

    fn render_menus(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let ctx = self.doc().editor.read(cx).focus_handle(cx);
        let recent = self.recent.clone();
        let status_bar = self.status_bar;
        let wrap = self.word_wrap;
        let font = self.font.clone();

        let file = Button::new("menu-file").label("File").ghost().small().px(px(13.)).dropdown_menu({
            let ctx = ctx.clone();
            let this = this.clone();
            move |menu, window, cx| {
                let recent = recent.clone();
                let this = this.clone();
                menu.action_context(ctx.clone())
                    .menu("New tab", Box::new(NewTab))
                    .menu("New window", Box::new(NewWindow))
                    .separator()
                    .menu("Open", Box::new(OpenFile))
                    .submenu("Recent", window, cx, move |mut m, _, _| {
                        if recent.is_empty() {
                            return m.item(PopupMenuItem::new("(empty)").disabled(true));
                        }
                        for p in recent.iter().cloned() {
                            let this = this.clone();
                            let label = p.to_string_lossy().into_owned();
                            m = m.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                let p = p.clone();
                                this.update(cx, |t, cx| t.open_path(p, window, cx));
                            }));
                        }
                        m
                    })
                    .separator()
                    .menu("Save", Box::new(Save))
                    .menu("Save as", Box::new(SaveAs))
                    .menu("Save all", Box::new(SaveAll))
                    .separator()
                    .menu("Close tab", Box::new(CloseTab))
                    .menu("Close window", Box::new(CloseWindow))
                    .menu("Exit", Box::new(Exit))
            }
        });

        let edit = Button::new("menu-edit").label("Edit").ghost().small().px(px(13.)).dropdown_menu({
            let ctx = ctx.clone();
            let this = this.clone();
            let font = font.clone();
            move |menu, window, cx| {
                let this = this.clone();
                let font = font.clone();
                menu.action_context(ctx.clone())
                    .menu("Undo", Box::new(inp::Undo))
                    .separator()
                    .menu("Cut", Box::new(inp::Cut))
                    .menu("Copy", Box::new(inp::Copy))
                    .menu("Paste", Box::new(inp::Paste))
                    .menu("Delete", Box::new(inp::Delete))
                    .separator()
                    .menu("Find", Box::new(Find))
                    .menu("Find next", Box::new(FindNext))
                    .menu("Find previous", Box::new(FindPrev))
                    .menu("Replace", Box::new(ReplaceText))
                    .menu("Go to", Box::new(GoTo))
                    .separator()
                    .menu("Select all", Box::new(inp::SelectAll))
                    .separator()
                    .submenu("Font", window, cx, move |mut m, _, _| {
                        for name in FONTS {
                            let this = this.clone();
                            m = m.item(
                                PopupMenuItem::new(name)
                                    .checked(font.as_ref() == name)
                                    .on_click(move |_, _, cx| {
                                        this.update(cx, |t, cx| {
                                            t.font = name.into();
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        m
                    })
            }
        });

        let view = Button::new("menu-view").label("View").ghost().small().px(px(13.)).dropdown_menu({
            let ctx = ctx.clone();
            move |menu, window, cx| {
                menu.action_context(ctx.clone())
                    .submenu("Zoom", window, cx, |m, _, _| {
                        m.menu("Zoom in", Box::new(ZoomIn))
                            .menu("Zoom out", Box::new(ZoomOut))
                            .menu("Restore default zoom", Box::new(ZoomReset))
                    })
                    .menu_with_check("Status bar", status_bar, Box::new(ToggleStatusBar))
                    .menu_with_check("Word wrap", wrap, Box::new(ToggleWordWrap))
            }
        });

        let pref = ThemePref::from_u8(THEME_PREF.load(Ordering::Relaxed));
        let settings = Button::new("menu-settings")
            .icon(IconName::Settings)
            .ghost()
            .small()
            .dropdown_menu_with_anchor(Anchor::TopRight, {
                let this = this.clone();
                move |menu, window, cx| {
                    let theme_this = this.clone();
                    let update_this = this.clone();
                    let about_this = this.clone();
                    let default_this = this.clone();
                    menu.submenu("Theme", window, cx, move |mut m, _, _| {
                        for (label, p) in [
                            ("System default", ThemePref::System),
                            ("Light", ThemePref::Light),
                            ("Dark", ThemePref::Dark),
                        ] {
                            let this = theme_this.clone();
                            m = m.item(PopupMenuItem::new(label).checked(pref == p).on_click(
                                move |_, window, cx| {
                                    this.update(cx, |t, cx| t.set_theme(p, window, cx));
                                },
                            ));
                        }
                        m
                    })
                    .separator()
                    .item(PopupMenuItem::new("Set as default app...").on_click(move |_, window, cx| {
                        default_this.update(cx, |t, cx| t.show_default_apps(window, cx));
                    }))
                    .item(PopupMenuItem::new("Check for updates").on_click(move |_, window, cx| {
                        update_this.update(cx, |t, cx| t.check_updates(window, cx));
                    }))
                    .item(PopupMenuItem::new("About noterust").on_click(move |_, window, cx| {
                        about_this.update(cx, |t, cx| t.show_about(window, cx));
                    }))
                }
            });

        h_flex()
            .h(px(34.))
            .items_center()
            .justify_between()
            .px(px(11.))
            .bg(palette(cx.theme().is_dark()).header)
            .child(h_flex().gap_1().child(file).child(edit).child(view))
            .child(settings)
    }

    /// The modal card shared by every dialog: title, text lines and a row of buttons.
    fn dialog(
        &self,
        title: String,
        lines: Vec<String>,
        buttons: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (card_bg, footer_bg, border) = (theme.popover, theme.secondary, theme.border);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(400.))
                    .max_w_full()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .bg(card_bg)
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .gap_2()
                            .p_6()
                            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(title))
                            .children(lines.into_iter().map(|l| div().text_sm().child(l))),
                    )
                    .child(div().p_4().bg(footer_bg).child(h_flex().gap_2().justify_center().children(buttons))),
            )
    }

    fn render_confirm(&self, c: &Confirm, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .find_doc(&c.editor)
            .map(|ix| file_name(&self.docs[ix].path))
            .unwrap_or_default();
        let button = |id: &'static str, label: &'static str, choice: Choice, primary: bool, cx: &mut Context<Self>| {
            let b = Button::new(id).label(label).w(px(104.));
            let b = if primary { b.primary() } else { b };
            b.on_click(cx.listener(move |t, _, w, cx| t.confirm_choice(choice, w, cx))).into_any_element()
        };
        let buttons = vec![
            button("dlg-save", "Save", Choice::Save, true, cx),
            button("dlg-discard", "Don't save", Choice::Discard, false, cx),
            button("dlg-cancel", "Cancel", Choice::Cancel, false, cx),
        ];
        self.dialog("noterust".into(), vec![format!("Do you want to save changes to {name}?")], buttons, cx)
    }

    fn render_info(&self, info: &Info, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons: Vec<AnyElement> = info
            .buttons
            .iter()
            .enumerate()
            .map(|(i, (label, action))| {
                let action = action.clone();
                let b = Button::new(("info-btn", i)).label(*label).w(px(120.));
                let b = if i == 0 { b.primary() } else { b };
                b.on_click(cx.listener(move |t, _, w, cx| t.info_choice(action.clone(), w, cx)))
                    .into_any_element()
            })
            .collect();
        self.dialog(info.title.clone(), info.lines.clone(), buttons, cx)
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.doc();
        let (pos, chars) = {
            let e = d.editor.read(cx);
            (e.cursor_position(), e.text().len_chars())
        };
        let fg = cx.theme().foreground;
        let pal = palette(cx.theme().is_dark());
        let divider = pal.divider;
        // (text, fixed width or None to fill, left padding, divider before)
        let cell = move |text: String, w: Option<f32>, pl: f32, line: bool| {
            let base = div()
                .h(px(20.))
                .flex()
                .items_center()
                .pl(px(pl))
                .text_size(px(12.))
                .text_color(fg)
                .when(line, |d| d.border_l_1().border_color(divider));
            match w {
                Some(w) => base.w(px(w)).flex_none(),
                None => base.flex_1(),
            }
            .child(text)
        };
        h_flex()
            .w_full()
            .h(px(34.))
            .items_center()
            .flex_none()
            .bg(pal.header)
            .child(cell(format!("Ln {}, Col {}", pos.line + 1, pos.character + 1), Some(96.), 22., false))
            .child(cell(format!("{chars} characters"), Some(208.), 9., true))
            .child(cell(if d.read_only { "Plain text - read-only" } else { "Plain text" }.into(), None, 9., true))
            .child(cell(format!("{}%", self.zoom), Some(70.), 13., true))
            .child(cell(
                if d.crlf { "Windows (CRLF)" } else { "Unix (LF)" }.into(),
                Some(167.),
                11.,
                true,
            ))
            .child(cell(
                d.enc.label().into(),
                Some(146.),
                12.,
                true,
            ))
    }
}

impl Render for Notepad {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.doc().editor.clone();
        let titlebar = self.render_titlebar(window, cx);
        let menus = self.render_menus(cx);
        let status = self.status_bar.then(|| self.render_status(cx));
        let goto = self.goto.as_ref().map(|(input, _)| {
            h_flex()
                .gap_2()
                .p_1()
                .child("Go to line:")
                .child(div().w(px(160.)).child(Input::new(input)))
        });
        let confirm = self.confirm.as_ref().map(|c| self.render_confirm(c, cx).into_any_element());
        let info = self.info.as_ref().map(|i| self.render_info(i, cx).into_any_element());
        let font_px = BASE_FONT_PX * self.zoom as f32 / 100.0;

        v_flex()
            .size_full()
            .relative()
            .bg(palette(cx.theme().is_dark()).editor)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|t, ev: &KeyDownEvent, w, cx| {
                if let Some(info) = &t.info {
                    let first = info.buttons.first().map(|b| b.1.clone());
                    match (ev.keystroke.key.as_str(), first) {
                        ("enter", Some(a)) => t.info_choice(a, w, cx),
                        ("escape", _) => t.info_choice(InfoAction::Close, w, cx),
                        _ => {}
                    }
                } else if t.confirm.is_some() {
                    match ev.keystroke.key.as_str() {
                        "enter" => t.confirm_choice(Choice::Save, w, cx),
                        "escape" => t.confirm_choice(Choice::Cancel, w, cx),
                        _ => {}
                    }
                }
            }))
            .on_action(cx.listener(|t, _: &NewTab, w, cx| t.new_tab(w, cx)))
            .on_action(cx.listener(|_, _: &NewWindow, _, cx| open_window(Vec::new(), cx)))
            .on_action(cx.listener(|t, _: &OpenFile, w, cx| t.open_dialog(w, cx)))
            .on_action(cx.listener(|t, _: &Save, w, cx| t.save_active(false, w, cx)))
            .on_action(cx.listener(|t, _: &SaveAs, w, cx| t.save_active(true, w, cx)))
            .on_action(cx.listener(|t, _: &SaveAll, w, cx| t.save_all(w, cx)))
            .on_action(cx.listener(|t, _: &CloseTab, w, cx| t.close_tab(t.active, w, cx)))
            .on_action(cx.listener(|t, _: &CloseWindow, w, cx| {
                if t.should_close(w, cx) {
                    t.force_close = true;
                    w.remove_window();
                }
            }))
            .on_action(cx.listener(|t, _: &Exit, w, cx| t.exit(w, cx)))
            .on_action(cx.listener(|t, _: &Find, w, cx| t.with_editor(w, cx, |e, cx| e.open_search(false, cx))))
            .on_action(cx.listener(|t, _: &ReplaceText, w, cx| t.with_editor(w, cx, |e, cx| e.open_search(true, cx))))
            .on_action(cx.listener(|t, _: &FindNext, w, cx| {
                t.with_editor(w, cx, |e, cx| {
                    e.next_search_match(cx);
                })
            }))
            .on_action(cx.listener(|t, _: &FindPrev, w, cx| {
                t.with_editor(w, cx, |e, cx| {
                    e.previous_search_match(cx);
                })
            }))
            .on_action(cx.listener(|t, _: &GoTo, w, cx| t.open_goto(w, cx)))
            .on_action(cx.listener(|t, _: &ZoomIn, _, cx| t.set_zoom(t.zoom + 10, cx)))
            .on_action(cx.listener(|t, _: &ZoomOut, _, cx| t.set_zoom(t.zoom.saturating_sub(10), cx)))
            .on_action(cx.listener(|t, _: &ZoomReset, _, cx| t.set_zoom(100, cx)))
            .on_action(cx.listener(|t, _: &ToggleStatusBar, _, cx| {
                t.status_bar = !t.status_bar;
                cx.notify();
            }))
            .on_action(cx.listener(|t, _: &ToggleWordWrap, w, cx| t.set_wrap(!t.word_wrap, w, cx)))
            .on_action(cx.listener(|t, _: &NextTab, w, cx| t.cycle_tab(1, w, cx)))
            .on_action(cx.listener(|t, _: &PrevTab, w, cx| t.cycle_tab(-1, w, cx)))
            .child(titlebar)
            .child(menus)
            .child(
                div().flex_1().min_h_0().child(
                    Textarea::new(&editor)
                        .readonly(self.doc().read_only)
                        .appearance(false)
                        .bordered(false)
                        .h(relative(1.))
                        .font_family(self.font.clone())
                        .text_size(px(font_px)),
                ),
            )
            .children(goto)
            .children(status)
            .children(confirm)
            .children(info)
    }
}

// ---------------------------------------------------------------- app

/// Every open window, so files sent by later launches can be opened in one of them.
struct Windows(Vec<(AnyWindowHandle, WeakEntity<Notepad>)>);
impl Global for Windows {}

fn open_external(paths: Vec<PathBuf>, cx: &mut App) {
    let target = cx.global::<Windows>().0.iter().rev().find_map(|(h, e)| e.upgrade().map(|e| (*h, e)));
    match target {
        Some((handle, entity)) => {
            let _ = handle.update(cx, |_, window, cx| {
                entity.update(cx, |t, cx| {
                    for p in paths {
                        t.open_path(p, window, cx);
                    }
                });
                window.activate_window();
            });
        }
        None => open_window(paths, cx),
    }
}

/// Lists noterust in Windows' "Open with" menu (per user, no admin rights needed).
/// Runs once per exe location; the choice of default app stays with the user.
fn register_open_with() {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe_s = exe.to_string_lossy().into_owned();
    let Some(marker) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("noterust").join("registered.txt"))
    else {
        return;
    };
    if std::fs::read_to_string(&marker).map(|m| m.trim() == exe_s).unwrap_or(false) {
        return;
    }
    let base = r"HKCU\Software\Classes\Applications\noterust.exe";
    let reg = |key: String, name: Option<&str>, value: String| {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("reg.exe");
        c.args(["add", &key]);
        match name {
            Some(n) => c.args(["/v", n]),
            None => c.arg("/ve"),
        };
        c.args(["/d", &value, "/f"]).creation_flags(0x0800_0000);
        c.status().map(|s| s.success()).unwrap_or(false)
    };
    let mut ok = reg(format!(r"{base}\shell\open\command"), None, format!("\"{exe_s}\" \"%1\""));
    ok &= reg(base.to_string(), Some("FriendlyAppName"), "noterust".into());
    ok &= reg(format!(r"{base}\DefaultIcon"), None, format!("{exe_s},0"));
    for ext in [".txt", ".log", ".md", ".json", ".xml", ".ini", ".cfg", ".csv", ".yaml", ".yml", ".toml", ".rs"] {
        ok &= reg(format!(r"{base}\SupportedTypes"), Some(ext), String::new());
    }
    if ok {
        if let Some(dir) = marker.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&marker, exe_s);
    }
}

fn open_window(initial: Vec<PathBuf>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(900.), px(640.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| Notepad::new(initial, window, cx))
    })
    .expect("failed to open window");
}

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let restarted = args.iter().any(|a| a == "--restarted");
    let initial: Vec<PathBuf> = args
        .into_iter()
        .filter(|a| a != "--restarted")
        .map(|a| std::path::absolute(&a).unwrap_or_else(|_| PathBuf::from(a)))
        .collect();
    let incoming = match instance::start(&initial, restarted) {
        instance::Start::Exit => return,
        instance::Start::Primary(rx) => rx,
    };
    update::init();
    load_theme_pref();
    std::thread::spawn(register_open_with);

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        cx.set_global(Windows(Vec::new()));
        if let Some(rx) = incoming {
            cx.spawn(async move |cx| {
                while let Ok(paths) = rx.recv().await {
                    let _ = cx.update(|cx| open_external(paths, cx));
                }
            })
            .detach();
        }

        cx.bind_keys([
            KeyBinding::new("ctrl-n", NewTab, None),
            KeyBinding::new("ctrl-shift-n", NewWindow, None),
            KeyBinding::new("ctrl-o", OpenFile, None),
            KeyBinding::new("ctrl-s", Save, None),
            KeyBinding::new("ctrl-shift-s", SaveAs, None),
            KeyBinding::new("ctrl-alt-s", SaveAll, None),
            KeyBinding::new("ctrl-w", CloseTab, None),
            KeyBinding::new("ctrl-shift-w", CloseWindow, None),
            KeyBinding::new("ctrl-f", Find, None),
            KeyBinding::new("f3", FindNext, None),
            KeyBinding::new("shift-f3", FindPrev, None),
            KeyBinding::new("ctrl-h", ReplaceText, None),
            KeyBinding::new("ctrl-g", GoTo, None),
            KeyBinding::new("ctrl-=", ZoomIn, None),
            KeyBinding::new("ctrl-+", ZoomIn, None),
            KeyBinding::new("ctrl--", ZoomOut, None),
            KeyBinding::new("ctrl-0", ZoomReset, None),
            KeyBinding::new("ctrl-tab", NextTab, None),
            KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        ]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                if RESTART_ON_EXIT.load(Ordering::Relaxed) {
                    update::restart();
                }
                cx.quit();
            }
        })
        .detach();

        open_window(initial.clone(), cx);
        cx.activate(true);
    });
}
