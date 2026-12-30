# Otter

Shows which program is locking a file, a folder or a USB drive on Windows, and releases it so you can delete the file or eject the drive.

**Stack:** Rust · Slint (native UI) · one portable `otter.exe`, no installer

## Features

- Scan a file, folder or drive: the processes holding it, and how (open handle, working directory, loaded module, or reported by the Windows Restart Manager). A path through a `subst` drive, junction or symlink is scanned at its real path
- On the selected row: close that one handle, ask the program to close (a close request to its windows), or end the process. Critical Windows processes are marked `[CRITICAL]`, and asking one to close or ending it asks first
- **Unlock All** closes every handle found and ends the processes that hold the target another way (working directory, loaded module). It does not ask first, and it skips critical processes
- **Unlock & Recycle** and **Unlock & Delete** ask once, do the same, then move the target to the Recycle Bin or delete it for good. **Delete on Reboot** leaves the deleting to Windows at the next restart (needs administrator). A drive root is never deleted
- Removable drives: a list in the window and in the tray menu, to see what holds a drive and to eject it safely. Eject is refused while the drive is still in use
- **Elevate (Admin)** restarts Otter as administrator with the same path. Without it, locks held by elevated or system processes may stay hidden
- Tray icon: closing the window keeps Otter in the tray; **Quit** in the tray menu ends it. Starting Otter again, also with a path, shows the one that is running
- Optional **Unlock with Otter** in the Explorer right-click menu of files, folders, folder backgrounds and drives (checkbox in the window, or the tray menu), and start with Windows, straight to the tray (tray menu only). Both are for the current user, no administrator needed
- Updates itself from its GitHub releases (the row at the bottom of the window): checks every week, every month or never, and installs on a click or by itself. Only downloads signed by the author are installed
- **About** (top right of the window, and in the tray menu): version, author and the GitHub page

## Limits

- The path is typed or pasted, or comes from the Explorer menu or the command line (`otter.exe <path>`). The window has no browse button and takes no dropped files
- Only drives Windows reports as removable are listed
- For a large folder, the Restart Manager is asked about its first 2000 files; open handles are checked for all of it

## Requirements

- Windows 10/11, 64-bit
- [Rust](https://rustup.rs/) (stable)

## Run and test

```powershell
cargo run -p otter-app
cargo test --workspace
```

A debug build started with `OTTER_TEST_PORT=<port>` runs beside an Otter already in use.

## Build / publish

```powershell
pwsh ./scripts/publish-win-x64.ps1
```

Produces `dist/otter.exe`.

## Layout

- `core/`: models and path rules
- `engine/`: lock detection, unlocking, USB eject, Explorer menu and start with Windows
- `app/`: the window (Slint, `ui/app.slint`), the tray and About
- `update/`: self-update from GitHub releases
- `scripts/publish-win-x64.ps1`: builds the release exe into `dist/`

## Releases

Download the newest from [Releases](https://github.com/builtwithrust/otter/releases/latest): unpack the zip into a folder of its own and start `otter.exe`.

Releases are made by the workflow in `.github/workflows/build.yml`, not by hand: it runs the tests, builds the exe, zips and signs it (`scripts/package.py`), and publishes it when the version in `Cargo.toml` has no release yet.

## License

MIT
