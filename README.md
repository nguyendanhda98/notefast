# noterust

A fast, tiny Notepad for Windows, written in Rust on plain Win32 (no UI framework, no GPU).
The executable is about 350 KB and uses roughly 2 MB of private memory when idle. It sticks to what
a notepad needs: open a file, edit it, save it.

## Features

- Multiple tabs, with a Windows 11 Notepad look
- File, Edit and View menus: open, save, recent files, find and replace, go to line, zoom, word wrap, fonts
- Status bar: line and column, character count, line endings, encoding
- Follows the system light/dark theme (or pick one in the settings menu)
- Keeps line endings and the encoding (UTF-8, UTF-8 BOM, UTF-16) when saving
- Undo is the system edit control's single level, with no redo
- One window: opening more files while it runs adds tabs to it
- Installs itself for the current user (no admin): the first run offers to copy it to `%LOCALAPPDATA%\Programs\noterust`, adds a Start menu entry so Windows search finds it, an *Open with* entry and a Settings > Apps entry (uninstall). The downloaded file can then be deleted
- Settings menu, *Set as default app*, jumps to Default apps
- Binary or non-UTF-8 files open read-only (UTF-8, UTF-8 BOM and UTF-16 round-trip safely)
- Updates itself from GitHub Releases (settings menu, then *Check for updates*)

## Build

```powershell
cargo build --release
```

The executable is `target\release\noterust.exe`. Pass file paths as arguments to open them. A copy that is not installed asks to install first.

## Releasing an update

The app updates from the latest GitHub Release, which must contain `noterust.exe` and `noterust.exe.sha256`.
The workflow in `.github/workflows/release.yml` builds and uploads both when a version tag is pushed:

1. Bump `version` in `Cargo.toml` and commit.
2. `git tag v0.3.1` (the tag must match the version) and `git push origin v0.2.1`.

Installed apps then offer the update; it is downloaded, checked against its SHA-256 and applied on restart.

## License

[MIT](LICENSE) © Nguyễn Danh Đa
