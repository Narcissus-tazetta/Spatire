# Spatire

Save your desktop. Restore it exactly.

Spatire is a small menu bar app for macOS that saves every desktop (Space) and the windows on it, and puts them back with one click — including empty desktops.

## What it restores

- The number of desktops on each display, empty ones included. Missing desktops are added; existing desktops are never removed.
- Which desktop each window is on (the same desktop, wherever it now sits), and its position, size and minimized state.
- Finder windows, including the folder each one shows. A closed Finder window is opened again on its folder (Settings → Reopen Closed Finder Windows, on by default); a folder that no longer exists is reported. A Finder window showing another folder is left alone. Only the front tab of a window is recorded.
- Apps that had windows when the layout was saved and are not running are launched in the background (Settings → Launch Closed Apps, on by default). Spatire waits until their windows stop appearing, then puts the windows it recognizes in place. Which windows come back is up to the app (and to macOS's "Close windows when quitting an application" setting); Spatire never asks an app for a new window, so saved windows the app did not reopen are reported. An app that is no longer installed is reported.

Spatire never quits an app.

## Presets

Layouts are kept as named presets: Save Current Layout To → New Preset… names a new one, and choosing an existing preset there overwrites it. Restore Preset lists them with the time each was saved. Presets are renamed and deleted in Settings → Presets.

Settings → Restore After Restart picks a preset to restore once, the first time Spatire opens after the Mac starts (so Launch at Login must be on). It waits until the windows macOS reopens at login stop changing for 5 seconds (at most 60 seconds), then restores as usual. Relaunching Spatire without restarting the Mac does not restore. When it cannot restore — the preset is gone, or Accessibility is not allowed — it says so.

Restoring also puts each display's desktops back in their saved order, each with its windows: the saved desktops come first, desktops added since the save follow in their current order, and full-screen apps keep their place. The screen stays on the desktop you are looking at. While "Automatically rearrange Spaces based on most recent use" (System Settings → Desktop & Dock) is on, macOS moves a desktop next to the current one whenever you switch to an app on it, so the order drifts between restores. When that setting is on, saving offers to turn it off; the Dock restarts and desktops and windows stay as they are.

A saved window is recognized by its title, or by its window id while the Mac has not restarted since the save (so a renamed window is still found). When an app has exactly one unrecognized window saved and one open, they are taken to be the same; with more, nothing is guessed and the saved windows are reported as not found. Several windows with the same title are paired by nearest position. A Finder window is only ever paired with a window showing the same folder; when Finder cannot say which folders its windows show, only by title, and closed Finder windows are not reopened.

## How it works

Spatire uses only what works with System Integrity Protection enabled:

- Desktops and windows are read from the window server and the Accessibility API.
- Windows are moved to their desktop, missing desktops are added and desktops are put in order through the window server's own window-management operations. The screen stays on the desktop you are looking at, Mission Control does not open and the pointer is not used. Minimized windows stay minimized and hidden apps stay hidden.
- Window frames are set through the Accessibility API. A window the Accessibility API cannot reach on another desktop is brought to the desktop on screen for a moment, placed, and sent back.
- When those operations are missing or a window does not arrive, Spatire falls back to carrying the window the way a person would, and the restore report says so: it shows the window's desktop, holds the title bar and presses the "Switch to Desktop N" shortcut, or opens Mission Control and drags the window's thumbnail onto the target desktop. Desktops are then added with Mission Control's "add desktop" button, and desktops are left in their current order. The screen switches desktops while this happens; leave the mouse alone until it finishes.

The fallback's shortcuts reach desktops 1 to 16; windows it would carry to later desktops (possible only with several displays, as one display holds at most 16) are reported instead of moved. Full-screen apps are left as they are.

## Requirements

- macOS 26 or later
- Accessibility access (System Settings → Privacy & Security → Accessibility)
- Permission to ask Finder for its windows' folders (asked on first save)

Everything stays on the Mac: the layout is a JSON file in `~/Library/Application Support/Spatire/`.

## Install

Releases support Apple Silicon only.

```bash
brew install --cask narcissus-tazetta/tap/spatire
```

## Building

Requires Rust (stable) and Xcode 26 or later.

```bash
./make-app.sh   # builds the Rust core, the app, and installs ~/Applications/Spatire.app
```

`crates/spatire-cli` builds a `spatire` command for development: `spatire save <preset>`, `spatire saved [preset]`, `spatire restore <preset> [--dry-run]`, `spatire settle`, plus inspection commands.

Releases are described in [docs/RELEASE.md](docs/RELEASE.md).

## License

MIT
