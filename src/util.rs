//! Small helpers: strings, colours, theme, settings files, "Open with" registration.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

pub const AUTHOR: &str = "Nguyễn Danh Đa";
pub const LICENSE: &str = "MIT";
pub const MAX_RECENT: usize = 10;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

/// 0xRRGGBB to a GDI COLORREF.
pub const fn rgb(c: u32) -> u32 {
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

pub fn repo_url() -> String {
    format!("https://github.com/{}", crate::update::REPO)
}

// ---------------------------------------------------------------- theme

/// 0 = follow the system, 1 = light, 2 = dark.
pub static THEME_PREF: AtomicU8 = AtomicU8::new(0);

pub struct Pal {
    pub title: u32,
    pub header: u32,
    pub editor: u32,
    pub tab_hover: u32,
    pub btn_hover: u32,
    pub divider: u32,
    pub fg: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent_fg: u32,
    pub card: u32,
    pub card_footer: u32,
    pub button: u32,
}

pub fn system_dark() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let val = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut _,
            &mut size,
        )
    };
    r == 0 && data == 0
}

pub fn is_dark() -> bool {
    match THEME_PREF.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => system_dark(),
    }
}

/// Same lightness steps as Notepad (title < header < editor), in neutral grays.
pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            title: rgb(0x0c0c0c),
            header: rgb(0x202020),
            editor: rgb(0x272727),
            tab_hover: rgb(0x202020),
            btn_hover: rgb(0x333333),
            divider: rgb(0x3a3a3a),
            fg: rgb(0xf5f5f5),
            dim: rgb(0x9a9a9a),
            accent: rgb(0x4cc2ff),
            accent_fg: rgb(0x000000),
            card: rgb(0x1f1f1f),
            card_footer: rgb(0x2b2b2b),
            button: rgb(0x383838),
        }
    } else {
        Pal {
            title: rgb(0xe6e6e6),
            header: rgb(0xf6f6f6),
            editor: rgb(0xffffff),
            tab_hover: rgb(0xf0f0f0),
            btn_hover: rgb(0xdedede),
            divider: rgb(0xd0d0d0),
            fg: rgb(0x1a1a1a),
            dim: rgb(0x606060),
            accent: rgb(0x0067c0),
            accent_fg: rgb(0xffffff),
            card: rgb(0xffffff),
            card_footer: rgb(0xf3f3f3),
            button: rgb(0xfdfdfd),
        }
    }
}

// ---------------------------------------------------------------- settings

fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("noterust"))
}

fn write_file(name: &str, text: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join(name), text);
    }
}

/// 0 = open files in a new tab of the running window, 1 = in a new window.
pub static OPEN_MODE: AtomicU8 = AtomicU8::new(0);

fn setting(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
}

pub fn load_settings() {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join("settings.txt")).ok()).unwrap_or_default();
    let theme = match setting(&text, "theme=").as_deref() {
        Some("light") => 1,
        Some("dark") => 2,
        _ => 0,
    };
    THEME_PREF.store(theme, Ordering::Relaxed);
    OPEN_MODE.store((setting(&text, "open=").as_deref() == Some("window")) as u8, Ordering::Relaxed);
}

pub fn save_settings() {
    let theme = ["system", "light", "dark"][THEME_PREF.load(Ordering::Relaxed).min(2) as usize];
    let open = if OPEN_MODE.load(Ordering::Relaxed) == 1 { "window" } else { "tab" };
    write_file("settings.txt", &format!("theme={theme}
open={open}
"));
}

pub fn load_recent() -> Vec<PathBuf> {
    dir()
        .and_then(|d| std::fs::read_to_string(d.join("recent.txt")).ok())
        .map(|s| s.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
        .unwrap_or_default()
}

pub fn save_recent(list: &[PathBuf]) {
    let text: Vec<String> = list.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    write_file("recent.txt", &text.join("\n"));
}

/// Lists noterust in Windows' "Open with" menu (per user, no admin rights needed).
/// Runs once per exe location; the choice of default app stays with the user.
pub fn register_open_with() {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let exe_s = exe.to_string_lossy().into_owned();
    let Some(d) = dir() else { return };
    let marker = d.join("registered.txt");
    // The number changes when registration gains a step, so updated apps redo it once.
    let stamp = format!("{exe_s}|2");
    if std::fs::read_to_string(&marker).map(|m| m.trim() == stamp).unwrap_or(false) {
        return;
    }
    let base = r"HKCU\Software\Classes\Applications\noterust.exe";
    let reg = |key: String, name: Option<&str>, value: String| {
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
    // A Start menu shortcut makes the app findable from Windows search.
    if let Some(programs) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs")) {
        let lnk = programs.join("noterust.lnk");
        let esc = |s: &str| s.replace('\'', "''");
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.IconLocation='{},0';$s.Description='noterust';$s.Save()",
            esc(&lnk.to_string_lossy()),
            esc(&exe_s),
            esc(&exe_s)
        );
        ok &= std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(0x0800_0000)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    if ok {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(&marker, stamp);
    }
}
