# Phase 1: Spaces technical validation

Measured on macOS 27.2.1 (26B131), Apple Silicon, one built-in display, SIP enabled, on 2026-12-06.
Every probe is a subcommand of the `spatire` CLI (`crates/spatire-cli`). The implementations live in
`crates/spatire-core/src/sys/`.

## Results

| Capability | Method | Result |
| --- | --- | --- |
| List Spaces per display, including empty desktops | `SLSCopyManagedDisplaySpaces` | Works. Returns each display's Spaces in Mission Control order with `ManagedSpaceID`, `uuid` and `type` (0 = desktop, 4 = fullscreen). An empty desktop is listed like any other. |
| Spaces a window belongs to | `SLSCopySpacesForWindows` (mask 0x7) | Works for windows on every Space. |
| Windows on all Spaces | `CGWindowListCopyWindowInfo(OptionAll)` | Works, titles included (the CLI ran under a host that has Screen Recording; titles without it are not yet measured). |
| AX elements of windows on the current Space | `kAXWindowsAttribute` | Works, current Space only (Teams on another Space: none). |
| AX elements of windows on other Spaces | `_AXUIElementCreateWithRemoteToken`, element ids 0..1000 | Works (Teams' window on another Space found, about 35 ms per app). |
| Map AX element to window id | `_AXUIElementGetWindow` | Works. |
| Set window position and size | `AXPosition` / `AXSize` | Works. |
| Switch the visible Space | `SLSManagedDisplaySetCurrentSpace` | Does not work: the reported current Space changes but the screen keeps showing the old one. |
| Switch the visible Space | "Switch to Desktop N" symbolic hot key, posted with `CGEventPost` | Works. The shortcuts are off on this Mac; enabling one for the key press and turning it off again works and leaves the setting as it was. |
| Move another app's window to another Space | `SLSMoveWindowsToManagedSpace` | Does not work (returns, window stays). |
| | Compat id (`SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace`, tag 0x79616265) | Does not work. |
| | `SLSBridgedMoveWindowsToManagedSpaceOperation` with `performWithWMBridgeDelegate`, `invokeFallback`, or the file-static `SLSPerformAsynchronousBridgedWindowManagementOperation` | Does not work in any of the three forms. |
| | Hold the title bar with synthesized mouse events and press the desktop hot key | **Works.** |
| Create a desktop | Mission Control's "add desktop" button, pressed through AX | **Works.** |
| Remove a desktop | Mission Control's `AXRemoveDesktop` action | Present; not exercised. |
| Finder window folder and bounds | Accessibility | Not available (`AXDocument` has no value; the title-bar proxy has no URL). |
| | Apple Events (`NSAppleScript`) | Works, including Finder windows on other Spaces. Finder's `id` of a window equals its CGWindowID. |
| Open a Finder window on a folder | `make new Finder window to (POSIX file … as alias)` | **Works.** The window opens on the desktop on screen, also when Finder's other windows are on other desktops (4 of 4 tries from desktops 1–4). |
| Launch an app without bringing it forward | `NSWorkspace openApplicationAtURL:configuration:completionHandler:` with `activates = NO` | **Works.** The front app stays in front and the screen does not switch. |
| Reorder desktops | Mission Control AX | Not available: desktop buttons offer only `AXPress` and `AXRemoveDesktop`. |
| | Synthesized drag of a desktop thumbnail in Mission Control | Does not work (2 tries, including a 0.7 s hold and slow travel; order unchanged). |
| What reorders desktops | `com.apple.dock` `mru-spaces` (missing = on) | Bringing forward an app on another desktop moves that desktop right after the current one. Switching with the desktop hot keys does not reorder. |
| Turn off `mru-spaces` | `CFPreferencesSetAppValue` + `CFPreferencesAppSynchronize`, then `NSRunningApplication terminate` on the Dock | **Works.** launchd restarts the Dock (about 0.5 s); desktop order and every window's desktop are unchanged, and app activation no longer reorders. |
| Add a 17th desktop on one display | Mission Control's "add desktop" button | Not possible: the button disappears once a display has 16 desktops. |

## What the working methods need

**Moving a window by drag.** The window must be on the Space that is on screen, so the restore first
switches to the window's Space. Then:

- Raise it (`AXFrontmost` on the app, `AXRaise` on the window) so nothing covers the title bar.
- Pick a press point with `AXUIElementCopyElementAtPosition`: the hit element must be the window
  or its toolbar. Buttons don't drag, and the title text in document apps opens a rename popover.
- Travel about 30 points in 3-point steps 16 ms apart before pressing the hot key. 8 points in
  1-point steps does not start a window drag.
- Keep sending drag events for about 0.7 s while the Space slides, then release. The window lands
  about 30 points right of where it was, so set its frame through AX afterwards.

Shortcuts must be typed as a keyboard does: modifier down, key down and up, modifier up. Posting
only the key with modifier flags leaves the window server believing Control is held. After that,
every synthesized click arrives as a Control-click and no drag starts.

The drag needs the Accessibility permission. It moves the pointer and flips the screen through
Spaces while it runs.

**Mission Control.** On macOS 27, the WindowManager process (`com.apple.WindowManager`) draws
Mission Control. The `mc.display` groups are direct children of its application element. The
Dock's AX tree no longer has the `mc` group that Hammerspoon and macOS 15 use. Under each display
are `mc.spaces` → `mc.spaces.list` (one button per desktop, with `AXPress` and `AXRemoveDesktop`)
and `mc.spaces.add`. Mission Control is opened and closed with
`CoreDockSendNotification("com.apple.expose.awake")`.

While Mission Control opens or closes, `CGWindowListCopyWindowInfo` reports every window's bounds
scaled toward its thumbnail, windows of other Spaces included. The bounds settle about 0.5 s after
the AX tree disappears. Frames read in that window are wrong for apps that expose no AX windows
(RustDesk does not), so after closing Mission Control the restore waits until two reads 100 ms
apart agree. Save and restore close Mission Control first if it is already open, for the same
reason. Several desktops are added in one Mission Control session; each press is confirmed by the
Space count growing before the next. While Mission Control is open, WindowManager puts a layer-0
window of its own on every desktop.

**Remote-token elements.** An app answers no element built from a remote token until something
has read its `AXWindows` through the application element. Reading `AXRole` is not enough. Before
that, every scan of a freshly launched app comes back empty. The scan therefore reads `AXWindows`
first. A responsive app's scan of 1000 ids takes about 20 ms, and AX calls are capped at 1 s each
through the system-wide element's messaging timeout.

**Window ids.** Finder's `id` for a Finder window is its CGWindowID.

**Finder.** Inside `tell application "Finder"`, `tab` resolves to Finder's tab class. Properties
read through `repeat with w in (every Finder window)` fail with -1731. The script therefore
addresses windows by index and binds separators outside the tell block.

**Opening a Finder window.** `make new Finder window` returns the new window's `id` (its
CGWindowID) after about 0.23 s. The window server lists it about 0.25 s after the call and
accessibility about 0.3 s after. Finder comes to the front. The folder is reported as Finder
resolves it: `/tmp/x` comes back as `/private/tmp/x/`. With "Prefer tabs when opening documents"
set to Always, the new window becomes a tab of a Finder window already on the desktop on screen:
a new id is returned and the other window turns into a background tab (no Space). Running apps
read that setting at launch only, so Finder has to be relaunched for a change to apply.

**Launching an app.** NSWorkspace reports the launch about 0.1–0.2 s after the call. Calculator
lists its window after about 0.5 s; TextEdit, restoring two documents (one had been on another
desktop), lists both after about 0.4 s. In every try the windows opened on the desktop on screen,
whatever desktop they had been on before quitting, and they came back with new window ids but
their old titles.

**Raising a window.** Calculator lists `AXRaise` among its window's actions but answers every
call with -25205; setting the window's `AXMain` brings it to the front of the app instead, and a
window covered by another app's window can then be carried.

**A window being closed.** For about 0.5 s after a window is closed, the window server still
lists it (alpha fading from 1 to 0, bounds shrinking, still on its Space), while accessibility
has already dropped it.

## Hypotheses measured and rejected

- "The bridged operation works with SIP enabled." It was reported on 26.4–26.7. On 27.2.1 all
  three ways of performing it leave the window in place, in line with Hammerspoon issue #3903 on
  27.0.1.
- "Mission Control is invisible to AX on 26+." SpaceNamer reported this. On 27.2.1 the Dock's tree
  indeed lacks it, but WindowManager exposes the full tree.
- "Synthesized drags cannot move windows." The first attempts failed for three separate reasons,
  each confirmed by fixing it alone:
  - A stuck Control modifier, left behind by posting only the key with modifier flags.
  - Too little travel before the drag starts.
  - Pressing on the title text.

## Not yet measured

- Several displays, and the "Displays have separate Spaces" setting. Desktop hot keys count desktops
  across displays, and only 16 exist.
- Fullscreen Spaces as a source or target.
- Window titles from `CGWindowList` without Screen Recording.
- Apps whose title bar is entirely custom (Electron, browsers with tabs in the title bar).
