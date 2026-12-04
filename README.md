# noterust

A fast, lightweight Notepad for Windows, written in Rust with [GPUI Kit](https://gpui-kit.com).
It opens instantly and uses little memory (about 50 MB), and sticks to what a notepad needs:
open a file, edit it, save it.

## Features

- Multiple tabs, with a Windows 11 Notepad look
- File, Edit and View menus: open, save, recent files, find and replace, go to line, zoom, word wrap, fonts
- Status bar: line and column, character count, line endings, encoding
- Follows the system light/dark theme (or pick one in the settings menu)
- Keeps CRLF line endings and UTF-8 BOM when saving
- One window: opening more files while it runs adds tabs to it
- Listed in Windows' *Open with* menu; settings menu, *Set as default app*, jumps to Default apps
- Binary or non-UTF-8 files open read-only (UTF-8, UTF-8 BOM and UTF-16 round-trip safely)
- Updates itself from GitHub Releases (settings menu, then *Check for updates*)

## Build

```powershell
cargo build --release
```

The executable is `target\release\noterust.exe`. Pass file paths as arguments to open them.

## Releasing an update

The app updates from the latest GitHub Release, which must contain `noterust.exe` and `noterust.exe.sha256`.
The workflow in `.github/workflows/release.yml` builds and uploads both when a version tag is pushed:

1. Bump `version` in `Cargo.toml` and commit.
2. `git tag v0.2.0` (the tag must match the version) and `git push origin v0.2.0`.

Installed apps then offer the update; it is downloaded, checked against its SHA-256 and applied on restart.

## License

[MIT](LICENSE) © Nguyễn Danh Đa
