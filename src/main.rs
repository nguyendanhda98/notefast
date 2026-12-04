#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(static_mut_refs)]

mod app;
mod dlg;
mod file;
mod find;
mod install;
mod update;
mod util;

use std::path::PathBuf;
use std::ptr::null;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

use util::wide;

/// Takes the process-wide mutex. The handle is leaked on purpose: it lives as long as we do.
fn claim() -> bool {
    let name = wide("Local\noterust-single-instance");
    unsafe {
        let h = CreateMutexW(null(), 0, name.as_ptr());
        if !h.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            false
        } else {
            true
        }
    }
}

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--uninstall") {
        install::uninstall();
        return;
    }
    let restarted = args.iter().any(|a| a == "--restarted");
    let new_window = args.iter().any(|a| a == "--new");
    let portable = args.iter().any(|a| a == "--portable");
    let paths: Vec<PathBuf> = args
        .into_iter()
        .filter(|a| a != "--restarted" && a != "--new" && a != "--portable")
        .map(|a| std::path::absolute(&a).unwrap_or_else(|_| PathBuf::from(a)))
        .collect();

    // A downloaded copy hands over to the installed one, unless it is newer.
    if !portable && !restarted && !install::is_installed() {
        if let (Some(exe), Some(v)) = (install::installed_exe(), install::installed_version()) {
            if exe.exists() && !update::is_newer(update::VERSION, &v) {
                let mut c = std::process::Command::new(exe);
                if new_window {
                    c.arg("--new");
                }
                if c.args(&paths).spawn().is_ok() {
                    return;
                }
            }
        }
    }

    util::load_settings();
    // With "new window" chosen, a later launch is simply its own window.
    let new_window = new_window || util::OPEN_MODE.load(std::sync::atomic::Ordering::Relaxed) == 1;
    if restarted {
        // The updater started us while the old process may still be shutting down.
        for _ in 0..100 {
            if claim() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    } else if !new_window && !claim() {
        // Hand the files to the running window; it may still be starting up.
        for _ in 0..30 {
            if app::forward(&paths) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    update::init();
    std::thread::spawn(install::register);
    app::run(paths, !portable && !install::is_installed());
}
