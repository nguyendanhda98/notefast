//! Installing the downloaded exe for the current user (no admin rights): copy it to
//! %LOCALAPPDATA%\Programs\notefast, add a Start menu shortcut (so Windows search finds
//! it), an "Open with" entry and an uninstall entry. The same exe does all of it.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONQUESTION, MB_YESNO};

use crate::util::*;

const NO_WINDOW: u32 = 0x0800_0000;
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\notefast";
const APP_KEY: &str = r"HKCU\Software\Classes\Applications\notefast.exe";
/// The file type notefast registers, so files it opens get its icon.
const PROG_ID: &str = "notefast.File";
const PROG_KEY: &str = r"HKCU\Software\Classes\notefast.File";

fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("Programs").join("notefast"))
}

pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join("notefast.exe"))
}

fn start_menu_link() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\notefast.lnk"))
}

/// Is this process the installed copy?
pub fn is_installed() -> bool {
    match (std::env::current_exe(), installed_exe()) {
        (Ok(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The version recorded when notefast was last installed, if it was.
pub fn installed_version() -> Option<String> {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\notefast");
    let val = wide("DisplayVersion");
    let mut buf = [0u16; 64];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as *mut _, &mut size)
    };
    (r == 0).then(|| from_wide(&buf))
}

/// Copies the running exe into the install folder. Returns the installed path.
pub fn install() -> Result<PathBuf, String> {
    let (src, dst) = (std::env::current_exe().map_err(|e| e.to_string())?, installed_exe().ok_or("no LOCALAPPDATA")?);
    std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
    // A running copy can be renamed but not overwritten.
    let old = dst.with_extension("exe.old");
    let _ = std::fs::remove_file(&old);
    if dst.exists() {
        let _ = std::fs::rename(&dst, &old);
    }
    std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
    Ok(dst)
}

fn reg_add(key: &str, name: Option<&str>, value: &str) -> bool {
    let mut c = std::process::Command::new("reg.exe");
    c.args(["add", key]);
    match name {
        Some(n) => c.args(["/v", n]),
        None => c.arg("/ve"),
    };
    c.args(["/d", value, "/f"]).creation_flags(NO_WINDOW);
    c.status().map(|s| s.success()).unwrap_or(false)
}

/// Start menu shortcut, "Open with" entry and uninstall entry for the installed copy.
/// Runs once per exe location and version of this routine; the choice of default app stays with the user.
pub fn register() {
    if !is_installed() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let exe_s = exe.to_string_lossy().into_owned();
    let Some(d) = dir() else { return };
    let marker = d.join("registered.txt");
    // The number changes when registration gains a step, so updated apps redo it once.
    let stamp = format!("{exe_s}|4|{}", crate::update::VERSION);
    if std::fs::read_to_string(&marker).map(|m| m.trim() == stamp).unwrap_or(false) {
        return;
    }
    let mut ok = reg_add(&format!(r"{APP_KEY}\shell\open\command"), None, &format!("\"{exe_s}\" \"%1\""));
    ok &= reg_add(APP_KEY, Some("FriendlyAppName"), "notefast");
    ok &= reg_add(&format!(r"{APP_KEY}\DefaultIcon"), None, &format!("{exe_s},0"));
    // A ProgID of our own (with the icon) listed under each extension: once the user picks
    // notefast as the default, Explorer shows this icon on those files.
    ok &= reg_add(&format!(r"{PROG_KEY}\shell\open\command"), None, &format!("\"{exe_s}\" \"%1\""));
    ok &= reg_add(PROG_KEY, None, "notefast file");
    ok &= reg_add(PROG_KEY, Some("FriendlyTypeName"), "notefast file");
    ok &= reg_add(&format!(r"{PROG_KEY}\DefaultIcon"), None, &format!("{exe_s},0"));
    for ext in [".txt", ".log", ".md", ".json", ".xml", ".ini", ".cfg", ".csv", ".yaml", ".yml", ".toml", ".rs"] {
        ok &= reg_add(&format!(r"{APP_KEY}\SupportedTypes"), Some(ext), "");
        ok &= reg_add(&format!(r"HKCU\Software\Classes\{ext}\OpenWithProgids"), Some(PROG_ID), "");
    }
    // The uninstall entry puts notefast in Settings > Apps.
    let install_dir = exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    for (name, value) in [
        ("DisplayName", "notefast".to_string()),
        ("DisplayVersion", crate::update::VERSION.to_string()),
        ("Publisher", AUTHOR.to_string()),
        ("InstallLocation", install_dir),
        ("DisplayIcon", format!("{exe_s},0")),
        ("UninstallString", format!("\"{exe_s}\" --uninstall")),
        ("URLInfoAbout", repo_url()),
    ] {
        ok &= reg_add(UNINSTALL_KEY, Some(name), &value);
    }
    ok &= reg_add(UNINSTALL_KEY, Some("NoModify"), "1");
    // The Start menu shortcut is what makes Windows search find the app.
    if let Some(lnk) = start_menu_link() {
        let esc = |s: &str| s.replace('\'', "''");
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.IconLocation='{},0';$s.Description='notefast';$s.Save()",
            esc(&lnk.to_string_lossy()),
            esc(&exe_s),
            esc(&exe_s)
        );
        ok &= std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(NO_WINDOW)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    // Tell Explorer the associations changed so icons are redrawn.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    if ok {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(&marker, stamp);
    }
}

/// `notefast.exe --uninstall`, started from Settings > Apps.
pub fn uninstall() {
    let text = wide("Remove notefast from this PC?\n\nYour downloaded copy, if any, is not touched.");
    let title = wide("notefast");
    let answer = unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONQUESTION) };
    if answer != IDYES {
        return;
    }
    for key in [UNINSTALL_KEY, APP_KEY, PROG_KEY] {
        let _ = std::process::Command::new("reg.exe").args(["delete", key, "/f"]).creation_flags(NO_WINDOW).status();
    }
    if let Some(lnk) = start_menu_link() {
        let _ = std::fs::remove_file(lnk);
    }
    if let Some(d) = dir() {
        for f in ["settings.txt", "recent.txt", "registered.txt"] {
            let _ = std::fs::remove_file(d.join(f));
        }
        let _ = std::fs::remove_dir(&d);
    }
    // This exe is running, so its folder is removed a moment after it exits.
    if let Some(d) = install_dir() {
        let cmd = format!("/C ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", d.display());
        let _ = std::process::Command::new("cmd.exe").raw_arg(cmd).creation_flags(NO_WINDOW).spawn();
    }
}
