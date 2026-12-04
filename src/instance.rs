//! Single-instance support: the first process listens on loopback; later ones
//! hand their files over to it and exit.
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use sha2::{Digest, Sha256};

extern "system" {
    fn CreateMutexW(attrs: *mut core::ffi::c_void, owner: i32, name: *const u16) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn GetLastError() -> u32;
}
const ERROR_ALREADY_EXISTS: u32 = 183;

pub enum Start {
    /// Another instance took our files; this process should exit.
    Exit,
    /// We are the instance; the receiver yields files sent by later launches.
    Primary(Option<async_channel::Receiver<Vec<PathBuf>>>),
}

fn info_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("noterust").join("instance.txt"))
}

/// Takes the process-wide mutex. The handle is leaked on purpose: it lives as long as we do.
fn claim() -> bool {
    let name: Vec<u16> = "Local\noterust-single-instance".encode_utf16().chain([0]).collect();
    unsafe {
        let h = CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
        if h != 0 && GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            false
        } else {
            true
        }
    }
}

fn forward(paths: &[PathBuf]) -> bool {
    let Some(text) = info_file().and_then(|f| std::fs::read_to_string(f).ok()) else { return false };
    let mut lines = text.lines();
    let (Some(port), Some(token)) = (lines.next().and_then(|p| p.parse::<u16>().ok()), lines.next()) else {
        return false;
    };
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else { return false };
    let mut msg = format!("{token}\n");
    for p in paths {
        msg.push_str(&p.to_string_lossy());
        msg.push('\n');
    }
    s.write_all(msg.as_bytes()).and_then(|_| s.flush()).is_ok()
}

fn listen() -> Option<async_channel::Receiver<Vec<PathBuf>>> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let seed = format!(
        "{}{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    );
    let token = format!("{:x}", Sha256::digest(seed.as_bytes()));
    let file = info_file()?;
    let _ = std::fs::create_dir_all(file.parent()?);
    std::fs::write(file, format!("{port}\n{token}\n")).ok()?;

    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut lines = BufReader::new(stream).lines().map_while(Result::ok);
            if lines.next().as_deref() != Some(token.as_str()) {
                continue;
            }
            let paths: Vec<PathBuf> = lines.filter(|l| !l.is_empty()).map(PathBuf::from).collect();
            if tx.send_blocking(paths).is_err() {
                break;
            }
        }
    });
    Some(rx)
}

/// `restarted`: we were started by the updater while the old process may still be
/// shutting down, so wait for it instead of handing our files to it.
pub fn start(paths: &[PathBuf], restarted: bool) -> Start {
    if restarted {
        for _ in 0..100 {
            if claim() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    } else if !claim() {
        // The running instance may still be setting up its listener.
        for _ in 0..30 {
            if forward(paths) {
                return Start::Exit;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Start::Primary(listen())
}
