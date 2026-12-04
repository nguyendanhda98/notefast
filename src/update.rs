//! Over-the-air updates from GitHub Releases.
//!
//! A release must carry two assets: `noterust.exe` and `noterust.exe.sha256`.
//! Downloads go through the `curl.exe` that ships with Windows 10+, so the app
//! needs no HTTP/TLS stack of its own.

use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use sha2::{Digest, Sha256};

pub const REPO: &str = "nguyendanhda98/noterust";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const NO_WINDOW: u32 = 0x0800_0000;

static EXE: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    exe_url: String,
    sha_url: Option<String>,
}

pub enum Check {
    UpToDate,
    Available(Release),
}

/// Remembers the exe path (it is renamed during an update) and removes a leftover from one.
pub fn init() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("exe.old"));
        let _ = EXE.set(exe);
    }
}

fn exe_path() -> Result<PathBuf, String> {
    EXE.get().cloned().ok_or_else(|| "cannot locate the executable".to_string())
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("curl.exe")
        .args(["-fsSL", "--max-time", "120", "-A", "noterust-updater"])
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("curl.exe is not available ({e})"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else if out.status.code() == Some(22) {
        Err("not found".into()) // HTTP 4xx, e.g. no release published yet
    } else {
        Err("Could not reach GitHub. Check your internet connection.".into())
    }
}

fn parse(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

fn is_newer(candidate: &str, current: &str) -> bool {
    parse(candidate) > parse(current)
}

pub fn check() -> Result<Check, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = curl(&[&url]).map_err(|e| {
        if e == "not found" {
            "No release has been published yet.".to_string()
        } else {
            e
        }
    })?;
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|_| "unexpected reply from GitHub".to_string())?;
    let tag = json["tag_name"].as_str().ok_or("no release has been published yet")?;
    if !is_newer(tag, VERSION) {
        return Ok(Check::UpToDate);
    }
    let asset = |name: &str| {
        json["assets"].as_array().and_then(|a| {
            a.iter()
                .find(|x| x["name"].as_str() == Some(name))
                .and_then(|x| x["browser_download_url"].as_str())
                .map(str::to_string)
        })
    };
    let exe_url = asset("noterust.exe").ok_or("the release has no noterust.exe file")?;
    Ok(Check::Available(Release {
        version: tag.trim_start_matches('v').to_string(),
        exe_url,
        sha_url: asset("noterust.exe.sha256"),
    }))
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads, verifies and swaps in the new exe. The running process keeps working;
/// the new version starts after a restart.
pub fn install(release: &Release) -> Result<(), String> {
    let exe = exe_path()?;
    let new = exe.with_extension("exe.new");
    let old = exe.with_extension("exe.old");
    let sha_url = release.sha_url.as_deref().ok_or("the release has no checksum file")?;

    let expected = String::from_utf8_lossy(&curl(&[sha_url])?)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let new_str = new.to_string_lossy().into_owned();
    curl(&["-o", &new_str, &release.exe_url]).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        e
    })?;
    if sha256_of(&new)? != expected {
        let _ = std::fs::remove_file(&new);
        return Err("The downloaded file failed its checksum, so it was discarded.".into());
    }

    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)
        .map_err(|e| format!("cannot replace the app here ({e}). Is it installed in a protected folder?"))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe); // put the old version back
        return Err(format!("cannot install the update ({e})"));
    }
    Ok(())
}

pub fn restart() {
    if let Ok(exe) = exe_path() {
        let _ = Command::new(exe).spawn();
    }
}
