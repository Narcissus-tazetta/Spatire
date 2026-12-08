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
| AX elements of windows on other Spaces | `_AXUIElementCreateWithRemoteToken`, element ids 0..1000, up to 30000 while a window is missing | Works (Teams' window on another Space found, about 35 ms per app). |
| Map AX element to window id | `_AXUIElementGetWindow` | Works. |
| Set window position and size | `AXPosition` / `AXSize` | Works. |
| Switch the visible Space | `SLSManagedDisplaySetCurrentSpace` | Does not work: the reported current Space changes but the screen keeps showing the old one. |
| Switch the visible Space | "Switch to Desktop N" symbolic hot key, posted with `CGEventPost` | Works. The shortcuts are off on this Mac; enabling one for the key press and turning it off again works and leaves the setting as it was. |
| Move another app's window to another Space | `SLSMoveWindowsToManagedSpace` | Does not work (returns, window stays). |
| | Compat id (`SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace`, tag 0x79616265) | Does not work. |
| | `SLSBridgedMoveWindowsToManagedSpaceOperation`, performed by the file-static `SLSPerformAsynchronousBridgedWindowManagementOperation` and kept alive until the window lands | **Works** (measured 2026-12-08). No pointer, no shortcut, and the screen does not switch. See below. |
| | The same operation released right after the call, or performed with `performWithWMBridgeDelegate` or `invokeFallback` and released | Does not work: the window stays. |
| | Hold the title bar with synthesized mouse events and press the desktop hot key | Works, but not for every app (see below). |
| | Drag the window's thumbnail in Mission Control onto a desktop of the Spaces bar, with synthesized mouse events | **Works.** The window keeps its frame. |
| | Minimize, switch desktops, unminimize | Does not work: the window comes back on its own desktop. |
| Create a desktop | `SLSBridgedSpaceCreateOperation` (`initWithOptions:0 values:@{}`, `performWithWMBridgeDelegate`) | **Works.** The desktop goes to the end of the row; the screen does not switch and Mission Control does not open. |
| | Mission Control's "add desktop" button, pressed through AX | **Works.** |
| Reorder desktops | `SLSBridgedMoveManagedSpaceToDisplayIndexOperation` (`initWithSpaceID:displayIdentifier:index:`, `performWithWMBridgeDelegate`, kept alive) | Works: a desktop moves with its windows in 5–120 ms without the screen switching. Used to restore the order. |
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

**Moving a window with the bridged operation.** Measured on 27.2.1 with SIP enabled, 2026-12-08:

- Allocate `SLSBridgedMoveWindowsToManagedSpaceOperation`, `initWithWindows:` an `NSArray` of
  `NSNumber` (window ids as `UInt32`) `spaceID:` the target, and pass it to
  `SLSPerformAsynchronousBridgedWindowManagementOperation`, found in SkyLight's symbol table
  (`dlsym` cannot see it). The function returns no status: its value is nonzero on success.
- The operation is asynchronous and must outlive the move: released right after the call, the
  window never moves. Released once `SLSCopySpacesForWindows` lists the window on the target, the
  window stays there.
- Windows of TextEdit, Finder and Discord (Electron) landed in 50–180 ms with their frames kept,
  several in one operation as well as one at a time. A minimized window stays minimized and a
  hidden app's window stays hidden; brought back, each shows on the target desktop. The desktop
  on screen never changed.
- A window the app has not numbered for remote tokens (see below) can be brought to the desktop on
  screen the same way, where `AXWindows` lists it; its frame is set there and it is sent back.

**Creating a desktop with the bridged operation.** `SLSBridgedSpaceCreateOperation` is
synchronous: `performWithWMBridgeDelegate` returns a result whose `spaceID` is the new desktop,
already at the end of the display's row. Only one display was available; on several, the
display it lands on is not measured, and the restore moves it with
`SLSBridgedMoveManagedSpaceToDisplayIndexOperation` when it lands elsewhere.

**Moving a desktop with the bridged operation.** Measured on 27.2.1 with SIP enabled, 2026-12-08,
on one display:

- Allocate `SLSBridgedMoveManagedSpaceToDisplayIndexOperation`, `initWithSpaceID:` the desktop
  (`UInt64`) `displayIdentifier:` the display's UUID (`NSString`) `index:` (`UInt32`), and call
  `performWithWMBridgeDelegate`. It returns nothing and is asynchronous: the operation is kept
  until `SLSCopyManagedDisplaySpaces` lists the desktop at `index`.
- `index` is the position the desktop ends up at, counted from 0 among all of the display's
  Spaces, fullscreen ones included. Moving a desktop past a fullscreen Space shifts that Space
  by one, so a restore that keeps fullscreen Spaces in place steps desktops over them instead of
  moving the fullscreen Space.
- The desktop's windows go with it. The desktop on screen does not change, even when it is the
  one moved or a fullscreen Space shifts. Several moves in a row each land in 5–120 ms.
- The order persists across a Dock restart and is written to `com.apple.spaces`.

**Moving a window by its title bar.** The window must be on the Space that is on screen, so the restore first
switches to the window's Space. Then:

- Raise it (`AXFrontmost` on the app, `AXRaise` on the window) so nothing covers the title bar.
- Pick a press point with `AXUIElementCopyElementAtPosition`: the hit element must be the window
  or its toolbar. Buttons don't drag, and the title text in document apps opens a rename popover.
  An Electron app (its bundle has `Contents/Frameworks/Electron Framework.framework`) draws its
  title bar as web content, so for one `AXWebArea` and `AXGroup` also count: Discord and
  Antigravity drag from there. Other apps keep the strict roles, because in Chrome the same roles
  cover the tab strip, where a press drags a tab.
- Drag in 3-point steps 16 ms apart and press the hot key only once `CGWindowListCopyWindowInfo`
  shows the window moving, then 3 more steps. TextEdit follows from the 2nd step, Discord and
  Antigravity from the 5th (about 110 ms, 12 points behind the pointer's 15). A window that has
  not moved after 30 steps is let go where it is and the desktop is not switched.
- Keep sending drag events for about 0.7 s while the Space slides, then release. The window lands
  about 30 points right of where it was, so set its frame through AX afterwards.

Shortcuts must be typed as a keyboard does: modifier down, key down and up, modifier up. Posting
only the key with modifier flags leaves the window server believing Control is held. After that,
every synthesized click arrives as a Control-click and no drag starts.

The drag needs the Accessibility permission. It moves the pointer and flips the screen through
Spaces while it runs.

**Moving a window through Mission Control.** Mission Control shows thumbnails of the windows of
the desktop on screen only, so the restore first switches to the window's desktop (with Mission
Control closed: switching while it is open is not relied on) and brings a minimized window back.
Mission Control leaves out every window of a hidden app, so a hidden app is shown first, without
coming to the front, and hidden again at the end of the restore. `NSRunningApplication`'s `hide` and `unhide` answer NO even when
they take effect, and an instance's `isHidden` changes only when the run loop runs, so the state
is read from a fresh lookup until it changes. Then, with Mission Control open:

- Find the thumbnail by window id: while Mission Control is open, `CGWindowListCopyWindowInfo`
  reports a window's bounds as its thumbnail's rectangle (within 2 points of the thumbnail's AX
  frame). Its title is not needed. The press is made only if one of the thumbnail buttons of
  `mc.display` (identified as `<bundle id>.space.<space id>`, one per window of every desktop)
  has that rectangle: windows Mission Control leaves out, such as Chrome's extension bubbles, keep
  their own bounds, and a press there would pick up another window's thumbnail.
- Find the target among the `mc.spaces.list` buttons by its position on the display, and check
  that the digits of its title ("Desktop 5", "デスクトップ5") are its number among the display's
  desktops.
- Press on the thumbnail's center and glide to the top edge under the button. The Spaces bar is
  collapsed until a drag reaches it and then expands, moving the buttons, so the button's position
  is read again after 0.4 s.
- Glide to the button's `AXPosition` and hold still 0.4 s before releasing. The button's
  `AXPosition` is the center of its thumbnail, not its corner. Dropping at position + size / 2
  lands on the "new full-screen space" slot and makes the window full screen.
- Mission Control stays open after the drop, so the next window of the same desktop is carried in
  the same session. One window takes about 2.5 s; opening Mission Control about 0.7 s.

A drop that makes the window full screen is undone by setting `AXFullScreen` to false on the
window. That fails while Mission Control is open and works once it is closed. The window then
lands on the first desktop, not on the one it came from, and that desktop comes on screen.

The thumbnail drag needs no accessibility element for the window. It needs the Accessibility
permission for the synthesized events and the Spaces bar, and it moves the pointer.

**Which method goes first.** The bridged operation goes first for every window. The two drags
below are the fallback for windows it does not land within 1 s, and for a system without it.

Between the drags, measured with three TextEdit windows and a Finder window carried from
one desktop to three others and back: the title-bar drag took 1.5–2.2 s a window, whatever the
distance, and the Mission Control drag 3.1–4.4 s (more when the windows come from different
desktops, since each needs its desktop shown and Mission Control opened again). Both moved every
window. The title-bar drag therefore goes first, and Mission Control is the fallback. Mission
Control goes first for minimized windows, windows of hidden apps, moves to another display and
desktops past 16. Shortening the Mission Control drag (half the steps, the holds cut to 200–250
ms) made 12 of 16 drops turn the window full screen.

The title-bar drag still fails where no press point is found (Teams, Chrome) and where the point
found does not drag (the gaps of VS Code's `AXToolbar`); those windows go to Mission Control.

**Windows the scan misses.** A window on a desktop that is not on screen is out of `AXWindows`,
and the remote-token scan reaches it only if the app has numbered it (below). A window no
accessibility client has asked about yet has no number: one opened by AppleScript and carried
to another desktop before anything read its app's `AXWindows` was not found by a scan of 50000
ids, and was found once `AXMainWindow` had handed it out. The restore therefore shows the
desktop of a window it has no element for and reads `AXWindows` there before placing it.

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
first. An app numbers elements in order as accessibility first touches them and never reuses a
number; reading the same tree again does not use new numbers. A window opened after an app has
been driven through accessibility for long gets a large id: TextEdit passed 1000 after 45
windows were opened, read and closed, and long-running apps here sat at 40 to 468. Every scan
covers ids below 1000 and goes on up to 30000 only while a window the window server shows for
that app is still missing; a window not reached by then is saved with its window-server name
and no minimized state. A responsive app's scan takes about 20 ms for 1000 ids and 1.4 to 2.3 s for 50000; each
app's scan stops after 2 s, and AX calls are capped at 1 s each through the system-wide
element's messaging timeout.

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

**Windows kept ordered out.** Apps keep windows ordered out that the window server still lists at
layer 0 on a Space, with full alpha: Chrome's extension bubble (1254×89 under the toolbar, unknown
to accessibility, carried along with its browser window) is one. `SLSWindowQueryWindows` tells
them apart: its iterator's attribute bit 0x2 is set for every ordered-in window, on any Space, and
clear for these, for minimized windows (which carry tag 0x1000000000000000) and for windows of a
hidden app. A window unknown to accessibility is saved only when one of those three holds; windows
accessibility reports are kept regardless, as before. Without the functions every window is kept.

## Hypotheses measured and rejected

- "The bridged operation does not work on 27.2.1." First concluded from three tries that all left
  the window in place. Two mistakes made it look so: the operation was released right after the
  call, and the function's nonzero return value was taken for an error, so the move was not
  waited for. Kept alive until the window lands, it works.
- "Mission Control is invisible to AX on 26+." SpaceNamer reported this. On 27.2.1 the Dock's tree
  indeed lacks it, but WindowManager exposes the full tree.
- "Electron windows start dragging 26–30 points late, so the hot key comes too early." Waiting
  for the window to move showed Discord and Antigravity following 3 points behind the pointer.
  The failures came from the press point: the strict roles found no point in their title bars.
- "Synthesized drags cannot move windows." The first attempts failed for three separate reasons,
  each confirmed by fixing it alone:
  - A stuck Control modifier, left behind by posting only the key with modifier flags.
  - Too little travel before the drag starts.
  - Pressing on the title text.

## Not yet measured

- Several displays, and the "Displays have separate Spaces" setting. Desktop hot keys count desktops
  across displays, and only 16 exist. Mission Control is taken to number desktops per display.
- Fullscreen Spaces as a source or target.
- Window titles from `CGWindowList` without Screen Recording.
