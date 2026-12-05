# Spatire

Save your desktop. Restore it exactly.

Spatire is a small menu bar app for macOS that saves every desktop (Space) and the windows on it, and puts them back with one click — including empty desktops.

## What it restores

- The number and order of desktops on each display, empty ones included. Missing desktops are added; existing desktops are never removed.
- Which desktop each window is on, and its position, size and minimized state.
- Finder windows, including the folder each one shows. A closed Finder window is opened again on its folder (Settings → Reopen Closed Finder Windows, on by default); a folder that no longer exists is reported. A Finder window showing another folder is left alone. Only the front tab of a window is recorded.

Spatire does not open or quit apps. A window whose app is not running is reported, not recreated.

A saved window is recognized by its title, or by its window id while the Mac has not restarted since the save (so a renamed window is still found). When an app has exactly one unrecognized window saved and one open, they are taken to be the same; with more, nothing is guessed and the saved windows are reported as not found. Several windows with the same title are paired by nearest position. A Finder window is only ever paired with a window showing the same folder.

## How it works

Spatire uses only what works with System Integrity Protection enabled:

- Desktops and windows are read from the window server and the Accessibility API.
- Desktops are added through Mission Control's own "add desktop" button.
- A window is carried to another desktop the way a person would: Spatire holds its title bar and presses the "Switch to Desktop N" shortcut. The screen slides between desktops while this happens; leave the mouse alone until it finishes.
- Window frames are set through the Accessibility API.

The shortcuts reach desktops 1 to 16; windows on later desktops are reported instead of moved. Full-screen apps are left as they are.

## Requirements

- macOS 26 or later
- Accessibility access (System Settings → Privacy & Security → Accessibility)
- Permission to ask Finder for its windows' folders (asked on first save)

Everything stays on the Mac: the layout is a JSON file in `~/Library/Application Support/Spatire/`.

## Building

Requires Rust (stable) and Xcode 26 or later.

```bash
./make-app.sh   # builds the Rust core, the app, and installs ~/Applications/Spatire.app
```

`crates/spatire-cli` builds a `spatire` command for development: `spatire save`, `spatire saved`, `spatire restore --dry-run`, `spatire restore`, plus inspection commands.

Releases are described in [docs/RELEASE.md](docs/RELEASE.md).

## License

MIT
