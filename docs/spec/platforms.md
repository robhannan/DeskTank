# Display Modes per Platform

Desktop packaging, permission probes and Windows API evidence are recorded in the [P1 findings](../notes/packaging-and-identity.md).

### 3.1 Summary of feasibility

| | macOS | Windows | Linux (X11) | Linux (Wayland) |
|---|---|---|---|---|
| Wallpaper | ✅ desktop-level window | ✅ WorkerW child window 🔍 | ✅ `_NET_WM_WINDOW_TYPE_DESKTOP` | ✅ layer-shell `background` on wlroots/KDE; ⚠️ GNOME experimental/none 🔍 |
| Overlay | ✅ | ✅ (O1-Win integration test) | ✅ needs a running compositor | ✅ layer-shell `overlay` (same GNOME caveat) |
| Screensaver | ✅ `.saver` bundle ⚠️ host bugs 🔍 | ✅ `.scr` | ✅ built-in idle mode; ⚠️ XScreenSaver hack only where XScreenSaver is the saver | ✅ built-in idle mode |
| Lock screen | ⚠️ saver shown while locked | ⚠️ static snapshot image only | ⚠️ via saver | ⚠️ `ext-session-lock-v1` (stretch) |
| Interact (modifier key) | ✅ modifier polling | ✅ | ✅ | ⚠️ tray toggle or compositor key binding to the CLI |

Android (§3.6, D23): screensaver ✅ as a Dream (⚠️ Google TV has no
screensaver picker: the Dream is chosen over ADB); wallpaper ✅ as a live
wallpaper on phones and tablets; window ✅ as an app; overlay and lock
screen ❌.

### 3.2 Wallpaper

- **macOS**: one borderless `NSWindow` per display, at
  `CGWindowLevelForKey(kCGDesktopWindowLevelKey)` so it sits below the
  icons. It uses the collection behaviours `canJoinAllSpaces | stationary
  | ignoresCycle` and sets `ignoresMouseEvents`. It reacts to display
  add, remove and resize events, and to Space changes.
- **Windows**: send `0x052C` to `Progman` so it creates a `WorkerW`
  behind the icons, then parent our window into it.
  - 🔍 Windows 11 24H2 reportedly changed this hierarchy: users reported
    broken wallpaper apps and Microsoft placed a compatibility hold on
    some wallpaper customisation apps
    ([The Register](https://www.theregister.com/2025/04/14/windows_11_24h2_hold/)).
    We test on 23H2, 24H2 and 25H2. Lively Wallpaper is the reference
    for how others solved it. It is GPL-licensed, so we read it for
    behaviour only and never copy its code.
  - The WorkerW covers the whole virtual desktop. We create one child
    window per monitor, positioned in virtual-screen coordinates, each
    with its own per-monitor DPI scale.
  - Fallback if no WorkerW can be found: no live wallpaper. We set a
    rendered tank snapshot as the static wallpaper (`IDesktopWallpaper`)
    and refresh it at most every 30 minutes. The original wallpaper is
    restored on exit or when the mode is turned off.
- **Linux X11**: a window with `_NET_WM_WINDOW_TYPE_DESKTOP`, sized to
  each monitor.
- **Linux Wayland**: a `zwlr_layer_shell_v1` surface on the `background`
  layer through `smithay-client-toolkit`. On GNOME, where mutter's
  layer-shell support is at best experimental, the mode reports
  "unsupported on this desktop".

### 3.3 Overlay and interact input

The overlay is transparent, click-through, always on top, takes no focus
and has no taskbar or Dock entry. By default it is excluded from screen
capture on a best-effort basis, using `NSWindow.sharingType = .none` on
macOS and `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on Windows.
*O1-Mac:* verified on arm64 macOS 27 (26B131): `NSWindow.sharingType = .none`
excludes the overlay from `screencapture`, and switching to `.readOnly` via
`[overlay] exclude_from_capture = false` includes it again live;
third-party ScreenCaptureKit recorders that ignore `sharingType` remain
best-effort. This is configurable, because some people want to show their
tank off.

- **macOS**: transparent `NSWindow` at the floating window level, with
  `ignoresMouseEvents` and `canJoinAllSpaces | stationary`. It does
  **not** use `fullScreenAuxiliary`, so it never appears in full-screen
  Spaces. The app runs as an accessory app with no Dock icon.
- **Windows**: the primary path is a window with
  `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT |
  WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
  - Per-pixel alpha comes from a DirectComposition swap chain with
    premultiplied alpha. Select wgpu DX12’s `DxgiFromVisual` swap chain.
  - Click-through relies on `WS_EX_LAYERED | WS_EX_TRANSPARENT`. The P1
    reference overlay combines these with DirectComposition and
    `WS_EX_NOREDIRECTIONBITMAP`. O1-Win tests delivery to the app underneath.
  - Fallback path: render offscreen, read back, and present with
    `UpdateLayeredWindow` at a lower frame rate.
  - The O1-Win spike picks one path (O1-Win, §9).
- **Linux X11**: an ARGB visual plus an empty XShape input region. This
  needs a running compositing manager (`_NET_WM_CM_S<n>` owned).
  Without one the mode reports "needs a compositor" and does not start.
- **Linux Wayland**: a layer-shell `overlay` layer with an empty input
  region.
- **Full-screen apps**: the overlay and wallpaper pause and hide while a
  full-screen app is in front (§6.2 has detection details). *O1-Mac:* any
  active display covered by another process's window at `layer >= 0` hides
  and pauses the overlay; with both menu bar and Dock set to auto-hide, a
  display-sized maximised window can also match.
- **Interact input** (§2.5). Entering interact mode makes the
  overlay-type window accept mouse input. In toggle mode it also takes
  key focus for Esc and for typing creature names. It shows that window
  over the desktop, with the tank drawn in it, if only wallpaper mode is
  on. Leaving interact mode makes it click-through again.
  - **macOS**: toggle `ignoresMouseEvents`. The chord is detected by
    polling `CGEventSourceFlagsState` at 10 Hz, only while a tank is
    visible. It reads modifier flags only, never other keys. The P1 probe detected Shift without Accessibility or Input Monitoring permission. In toggle mode, Esc arrives as a normal key event,
    because the window is focused.
  - **Windows**: toggle `WS_EX_TRANSPARENT`; poll the modifier with
    `GetAsyncKeyState`.
  - **X11**: set or clear the XShape input region; poll with
    `XQueryKeymap`.
  - **Wayland**: set the input region. No modifier detection; the tray
    toggle or CLI is used instead.

### 3.4 Screensaver and lock screen

Every screensaver host, the built-in idle mode and the macOS lock screen
(which is the saver) run the **camera tour** by default for burn-in
protection (D29), with settings to turn it off and to show the tour's
inspect card (off by default). Wallpaper and the overlay never tour.

- **Windows `.scr`**: the `desktank-saver` binary, renamed to `.scr`.
  - It handles `/s` (run), `/p <HWND>` (preview in the settings dialog)
    and `/c` (configure, which opens the config). It exits on input.
  - It is one process: with `/s` it creates one window per monitor.
  - Install options:
    - per-machine copy into `System32` (needs elevation, done by the
      installer), so it appears in the Screen Saver list;
    - per-user, by passing the user-local path to `desk.cpl,InstallScreenSaver`, which points `HKCU\Control Panel\Desktop\SCRNSAVE.EXE` at
      the user-local copy (no elevation, without relying on picker discovery).

    `desktank saver install` does the per-user variant.
- **macOS `.saver`**: a bundle whose principal class is a
  `ScreenSaverView` subclass defined with `objc2`.
  - The host drives it: `startAnimation`, `animateOneFrame` and
    `stopAnimation` come from `legacyScreenSaver`'s run loop, not ours,
    so the core must be steppable from a foreign loop (§4.2). wgpu
    renders into the view's `CAMetalLayer`.
  - Package a Rust `cdylib` as the bundle executable. The P1 loader probe resolved the principal class from an `MH_DYLIB`.
  - 🔍 `legacyScreenSaver` on Sonoma, Sequoia and Tahoe reportedly never
    deallocates saver views, so it grows across activations
    ([cocoa-dev, Sep 2024](https://lists.apple.com/archives/cocoa-dev/2024/Sep/msg00001.html);
    [Apple forums](https://developer.apple.com/forums/thread/787444)).
    Mitigations:
    - free all GPU resources in `stopAnimation`;
    - keep one renderer per host process;
    - exit the host on the `com.apple.screensaver.willstop` distributed
      notification, a workaround saver authors report but which isn't
      reliable.

    Acceptance includes a leak-soak test.
  - The saver is ad-hoc signed only, with no Developer ID (D14), so
    users clear quarantine by hand, following the README (R2).
- **Built-in idle mode** works on every OS. The running app detects
  idleness itself and shows its own full-screen tank windows, then
  dismisses them on input:
  - **macOS**: `CGEventSourceSecondsSinceLastEventType`, polled at most
    every 10 s.
  - **Windows**: `GetLastInputInfo`, polled the same way.
  - **Wayland**: `ext-idle-notify-v1`, which is event-driven.
  - **X11**: the XScreenSaver extension's idle query.

  It is the screensaver on Wayland, the default on X11 (GNOME and KDE do
  not use XScreenSaver), and the fallback where a native saver
  misbehaves.
- **Linux X11 XScreenSaver hack** (optional): renders into the window
  given by `XSCREENSAVER_WINDOW` / `-window-id`.
- **Lock screen** (accepted, §11):
  - **macOS** allows no third-party lock screen. When "Require password
    after screen saver" is on, the saver keeps running over the lock
    until input. That is our lock-screen mode, and we document it.
  - **Windows** allows only a static image or slideshow. We render a tank
    snapshot periodically and set it with
    `Windows.System.UserProfile.LockScreen.SetImageFileAsync`.
    - The unpackaged desktop process can call this API. Ship the MSI.
    - It only shows when the user's lock-screen background is set to
      "Picture". We detect and report that case rather than changing the
      user's setting.
    - The user's previous image is saved and restored when the mode is
      turned off.
  - **Linux Wayland** could have a real live lock through
    `ext-session-lock-v1` on sway, river, labwc and Wayfire. That means
    authenticating through PAM, which is security-critical, and a crashed
    lock client must leave the session locked and recoverable. It is
    deferred, and is an escalation item.

### 3.5 Web (D15)

The web version is a full product target: the same simulation, renderer
and save format running in a browser tab. It is the natural home for
mobile too. It has no wallpaper, overlay, screensaver or lock-screen
modes; it is a "window mode" in a page.

- **Host**: `desktank-web` (wasm-bindgen) owns the page lifecycle and
  drives the loop-agnostic `Tank` (§4.2) from `requestAnimationFrame`,
  with a fixed 20 Hz simulation tick.
- **Backend selection**: request a WebGPU adapter; if there is none, or
  device creation fails, create a WebGL2 context instead. A `?backend=`
  URL parameter (`webgpu` or `webgl2`) forces one for testing.
- **Renderer limits**: from T2 on, `desktank-render` stays within wgpu's
  WebGL2 downlevel limits:
  - no compute shaders on the critical path;
  - no storage buffers in fragment shaders;
  - the grid texture is `Rg8Unorm`, read with `textureLoad`, never
    filtered;
  - textures stay within the downlevel maximum dimension (2048): at
    integer scale ≥ 2 a grid for a display up to 4096 px wide fits.

  T2 adds the wasm32 CI build that enforces this.
- **Device loss**: WebGL context loss or WebGPU device loss recreates the
  renderer from the simulation state, which is unaffected.
- **Grid size and scale**: the cell scale is an even whole number (2–8,
  as in §2.1; D19), or 1 when 2 doesn't fit. On the web it is chosen per
  device as the largest even scale that gives at least 320 cells across
  the viewport, and can be overridden in settings (1, 2, 4, 6 or 8). The
  grid size is fixed when a tank is created.
  - A tank opened later in a different-sized viewport, or imported from
    another device, keeps its own grid size. It is drawn at the largest
    even scale that fits (1 if 2 doesn't), letterboxed.
- **Input**: pointer and touch events. The page is always interactive,
  with no click-through, so the interact tools (§2.5) are simply
  available. Touch maps:
  - drag to pour;
  - two-finger drag to scoop;
  - long-press to inspect.

  With a device, ornament or placed-plant tool, touch (and a pen's
  press) previews instead (§2.5): the ghost shows where the finger lands,
  follows a drag and is placed on lift where it fits. A long press doesn't
  inspect, and a second finger cancels the placement without scooping. A
  hovering pen moves the ghost as a mouse does.

  The canvas sets `touch-action: none` and suppresses the context menu,
  so browser pinch, scroll and long-press defaults don't interfere. The
  rest of the page stays normally zoomable.
- **Controls**: an in-page menu replaces the tray, with the same actions
  as §4.3. The web has no config file, so a small in-page settings panel
  (saved to `localStorage`) is how config is edited there. This is part
  of D15. Native v1 still has no settings window (§4.3).
- **Persistence**: the same envelope and payload as §2.6, stored in
  IndexedDB.
  - A browser tab has no reliable exit hook. So the page saves on
    `visibilitychange` (hidden) and `pagehide` (best effort), and
    autosaves every 5 minutes as on native.
  - It calls `navigator.storage.persist()` and offers export/import of a
    save file.
  - 🔍 Safari may still evict script-written storage for sites not added
    to the Home Screen (the 7-day cap). Installing the PWA (WB4) avoids
    this, and the page shows a "last saved / export" reminder.
- **Ownership**: the Web Locks API (`navigator.locks`) ensures only one
  tab simulates and writes. Another tab shows "open in another tab" and
  offers **Take over**. That sends a `BroadcastChannel` message asking
  the owner to save and release the lock, mirroring the saver handover
  in §2.6.
- **Time and power**:
  - Hidden tabs pause through the Page Visibility API, so world time
    stops (§2.6). The **Catch up after time away** checkbox in Settings
    enables catch-up on the owning tab's next load or resume.
  - Visible tabs get rAF at the display refresh rate. The host draws
    only when a frame is due, capped at 30 fps, and skips the rest. The
    simulation only runs when a tick is due.
  - Where the Battery Status API exists (Chromium) the host drops to
    15 fps on battery. Elsewhere it stays at 30 fps.
- **Camera tour** (D29): off unless the URL asks. `?tour` or `?tour=1`
  runs it, `?tour=card` also pins the read-only inspect card, and
  `?tour=0` stays off. While it runs the page is a screensaver: the first
  pointer press, wheel turn or key ends the tour for the session and is
  swallowed, and normal interaction resumes. The name input is off while
  the tour card shows, and the card isn't announced to screen readers. The
  tour sizes its views from the canvas, so a resize keeps it.
- **Sound** (E3): WebAudio, started only after a user gesture, as
  browsers require. On iOS the ring/silent switch can mute it.
- **Offline / install** (WB4): a web app manifest and service worker,
  with all paths relative (`start_url` and `scope` of `./`) so they work
  under the GitHub Pages project subpath `/DeskTank/`. The service
  worker cache is versioned by build hash and old caches are deleted on
  activate.
- **Legacy-Chromium (webOS) variant** (D26): the same page built for
  Chrome 68, the WebAppManager of LG webOS 5 TVs (OLED CX; Mali-G51, WebGL2,
  1920×1080 CSS px at devicePixelRatio 2), so DeskTank can later run as
  the TV's screensaver. `pnpm build:web:webos` writes `target/site-webos/`:
  - **wasm**: MVP only. Our code is compiled with `-C target-cpu=mvp`;
    binaryen lowers what the precompiled std still holds (sign-ext, bulk
    memory, saturating float-to-int) and strips the `target_features`
    section, so wasm-bindgen emits glue without an externref table; the
    final `wasm-opt -Oz` runs with `--mvp-features` (no multivalue).
  - **JS**: the page, the service worker and wasm-bindgen's glue lowered
    to Chrome 68 syntax by esbuild; the page's TypeScript is also
    type-checked against ES2018's library. DOM APIs newer than Chrome 68
    are avoided or feature-detected by hand.
  - **Pixels**: `<html data-build="webos">` caps the canvas at 1 device
    pixel per CSS pixel (a 1080p backing store, not 4K); `?dpr=` overrides
    it on any build.
  - **Diagnostics**: startup steps are named; a step stalled for 10 s is
    reported in the status line, and `?debug=1` lists the steps, visibility
    and errors on screen, for a browser with no developer tools at hand.
  - **Graphics**: Chrome 68's GPU stack can't compile the one-pass grid
    shader (its 2018 SwiftShader allows 4096 temporary registers per
    fragment shader, and the TV showed a black tank), so the webOS build
    draws with the *split grid*: the ground first, then leafy and other
    plant parts in two blended passes, and the sprites in two passes split
    by the plant part under each pixel, each shader reaching only its own
    code. It draws the same picture (the render tests check every scene
    both ways). The two plant passes shade only the rectangle round the
    plants (their bounds, plus a margin for swaying leaves), and are skipped
    with no plants: they discard everywhere else, but on a software GPU even
    that cost 15 ms of a 105 ms 1280×720 frame, and the first draw of each
    program compiled its shader (about 0.8 s more than before the stem leaves
    grew; #494). Its canvas is non-sRGB, which WebGL2 presents with a blit
    rather than wgpu's sRGB present shader (which draws nothing on that
    SwiftShader). `?grid=split|single` and `?srgb=1|0` override both on
    any build, and a GPU error (such as a rejected shader) is shown on
    screen rather than leaving the tank black.
  - CI builds it, checks it (`scripts/check-webos.ts`: MVP wasm, Chrome 68
    syntax), loads it in the web tests and runs it in a real Chromium 68
    (`scripts/check-chrome68.ts`). It stays within the §6.1 budget.

### 3.6 Android (D23)

Android is a native target, led by the screensaver: Android TV first,
phones and tablets second. It uses the same simulation, renderer and save
format as the desktop and the web, through a thin Kotlin shim.

| Mode | Android host | Package |
|---|---|---|
| Screensaver | A `DreamService` ("Dream": the screensaver on Android TV, and on phones while charging or docked) | A1 |
| Window | An Activity: the tank with touch interaction and an in-app menu and settings | A3 |
| Wallpaper | A `WallpaperService` live wallpaper (phones and tablets) | A4 |

There is no overlay (it would need `SYSTEM_ALERT_WINDOW`, and an always-on
layer over other apps would break the budget) and no lock-screen mode
(Android has no third-party lock-screen surface; a Dream already shows
over the keyguard while charging).

- **Host**: a thin Gradle project in `android/`, written in Kotlin.
  Each host owns a `SurfaceView` (or the wallpaper's
  `SurfaceHolder`) and forwards
  its lifecycle over JNI to `desktank-android`, a Rust `cdylib`
  (`libdesktank_android.so`):
  - `surfaceCreated` / `surfaceChanged` / `surfaceDestroyed`, plus
    `onDreamingStarted` / `onDreamingStopped`, the Activity's
    `onResume` / `onPause` and the wallpaper's `onVisibilityChanged`.
    Dream start/stop and Activity resume/pause map to shared started/stopped
    events. Tokens from one increasing counter let the newest drawable host
    take over and scope each surface callback to its own host.
  - The full-screen Activity forwards touch actions with pointer IDs,
    surface pixel coordinates and monotonic event times. Rust applies §3.5's
    gestures using an 8 dp slop and a 500 ms long-press deadline.
    Android reports its system gesture margins with the safe area
    (`systemGestures()` and `mandatorySystemGestures()`). While the system
    takes bottom swipes, Rust keeps that band at least 32 dp tall to cover
    quick-switch swipes on devices that report a thin home-bar inset.
    Edge taps, strokes and scoops apply when all fingers lift, and a still
    press can inspect after 500 ms. The brush outline can appear 180 ms
    after the first touch. Mostly horizontal side drags in either direction,
    downward top drags that can reveal the bars, and all bottom-band drags
    wait for a move at least 180 ms after the drag took that direction before
    showing the outline. Corner touches use all applicable bands.
    Rust drops flicks averaging at least 500 dp/s that lift within 180 ms
    of crossing the slop and travel horizontally from a side, down from the
    top, or up or across from the bottom. A side touch that crosses the slop
    over 250 ms after landing is past the Back timeout. A slower top-down
    stroke can apply on a clean lift. Accepted strokes press where they
    started and replay the buffered path in order. Android retains its
    gesture regions without exclusions.
    `ACTION_CANCEL`, pause and focus loss drop pending strokes and any
    placement ghost. They end active gestures without the release that
    would finish them. An ordinary stroke or scoop has a 100 ms hold;
    the net outside the margins starts when the finger crosses the slop.
    Placement previews follow the finger from the first touch and place on
    an accepted lift, including within the margins. The Activity posts
    ticks at both hold deadlines on the UI thread. Rust uses
    `MotionEvent` timestamps and these ticks to resolve the hold in input
    order. A second finger landing in a margin during an interior tank
    gesture is ignored for scooping. It still abandons a placement preview.
    The HUD fits above the bottom band. On a portrait palette slot or a card
    in a side margin, only a tap that lifts within the slop acts.
    The menu button and tool badge take touches through the Activity's own
    views.
    With a painting tool in hand (pour, scoop, glue, or seeds) two
    fingers wait to learn what they are before anything reaches the tank.
    Moving apart or together by more than the 8 dp slop is a **pinch** that
    sizes the brush: it presses nothing, so it never paints, and a stroke
    already pressed by the first finger is let go as the second lands. The
    radius is the one the fingers landed with, `radius + 1` scaled by how far
    apart they are now over how far apart they landed (twice the spread, twice
    the brush), held to the shared `Tools` limits (0 to 24 cells), and the
    outline shows at the new size between the fingers. Fingers that instead
    move across the screen together by the slop still scoop (starting where
    they landed), and two that lift before they have moved by the slop scoop
    once, as a two-finger tap does. A pinch that starts in a gesture margin
    resizes live (the radius isn't tank state), while a scoop from there waits
    for a clean lift like any edge stroke, and a pair that loses one finger
    there scoops nothing. Other tools scoop with two fingers as before: the
    camera never pans or zooms on a phone, so no other two-finger gesture is
    displaced.
  - The tool in hand shows as its 16×16 palette face (`palette_face`, at the
    UI size) in a badge beside the menu button, inside the safe area; with
    no tool only the menu icon shows. "No tool" (🚫, a red ring with a slash) is the first slot of
    the Tools tab and the default on a phone (TV keeps pouring sand): a tap
    or a drag does nothing, a long press still inspects, and two fingers
    still scoop. Tapping the badge puts the tool down. The shim saves the
    choice in its preferences (`tool`, as `kind:name`) as Rust reports it,
    even if the Activity pauses first, and hands it back at start. A creature
    shows the colour morph picked for it.
  - The brush size is one setting shared by every painting tool. Besides the
    pinch, the palette's last row (the morph row's place; a creature with
    morphs has no brush) shows a minus, a disc as wide as the brush (its
    radius scaled to the 16×16 face) and a plus while the open sub-category
    holds a painting tool's selection. A tap or the remote's OK steps the
    radius along 0 1 2 3 4 6 8 12 16 24 (a pinch can leave it between rungs);
    the disc resets it to the default 3; the card names the slot ("Smaller
    brush", "Brush size n", "Larger brush"). The D-pad moves onto the row and
    along it like any other. The shim saves the radius in its preferences
    (`brush_radius`) as Rust reports it (`brush<TAB>radius` on the palette
    listener, after a palette step or when a pinch ends) and hands it back at
    start; Rust holds it to the limits, so a stale value never breaks the
    brush.
  - Tap the menu button (a pixel-art slot icon in the HUD's colours, at a
    whole device-pixel scale) on a phone or press OK or Menu on TV to open
    the tank tools: the HUD palette the desktop draws (`hud.rs`: tabs,
    sub-tabs, items and a selected creature's morphs, the selection marked,
    and a card), drawn by the tank over the live tank at an
    integer scale that makes a slot about 44 dp wide where the surface has
    room (`Tank::set_palette_scale`). A cog slot ends the tab row for hosts
    that ask for it (`Palette::settings`). The phone palette uses columns
    down the left in portrait, with its card beside them. Landscape and TV
    use rows across the top, with the card below. Window insets from Kotlin
    keep the palette, card, menu button and settings clear of the cutout
    and visible system bars. Rust owns the palette's state;
    Kotlin only forwards touches and keys while it is open and hears
    `closed` or `settings`. A tap on a slot acts as a click on the desktop;
    picking a material or tool closes the palette, while a creature or
    plant keeps it open so its card can be read and a morph picked. The
    card names the focused slot, and a brief label names a selection that
    closes the palette. Back or a tap outside the palette and clear of the
    gesture margins closes it without painting. An edge tap outside the
    palette keeps it open. Inspecting (the Inspect tool, or a long press with
    any tool but a placement tool, whose ghost a long press only holds in
    place, §2.5) pins the same inspect card as the web and desktop
    (`Tank::set_inspected`, SPEC §2.5): a tap on the card turns its page,
    a tap on empty water with Inspect, or Back, removes it, and another
    tool removes it too. Rust reports `pinned` / `unpinned` on the palette
    listener so the shim takes Back only while one is up. On TV the D-pad
    follows the displayed rows or columns, and OK activates the focused
    slot. The ring hides on a touch. The
    palette is never shown in the Dream. Its image is rebuilt only when
    its state changes, so it adds no redraws. The cog closes it and opens
    a Rust-drawn pixel-art settings window over the live tank. While the
    window is open, taps act on its rows and D-pad up/down moves focus.
    On touchscreens, drag vertically in the list to scroll by distance.
    A swipe leaves controls inactive, and the gutter arrows still page the list.
    Left/right cycles a choice and OK activates the focused row. Back or a
    tap outside closes the window. The Activity restores an open window
    after resuming or recreation.

  `desktank-android` turns the `Surface` into an `ANativeWindow`
  (`ndk::NativeWindow::from_surface`), makes a wgpu surface from its
  raw window handle, and drives the loop-agnostic `Tank` (§4.2) on a
  render thread it owns, paced by the frame pacer: no `Choreographer`
  callback runs while nothing is due. Kotlin holds no tank state.
- **Backend selection**: Vulkan where the device offers a conformant
  Vulkan 1.1 driver, otherwise OpenGL ES 3.0 through wgpu's GL backend
  (EGL). The renderer already stays within WebGL2 limits (§3.5), which
  GLES 3.0 meets. Settings offers Auto, Vulkan and OpenGL ES. A backend
  choice applies on the next app process start, and a Vulkan
  device that is lost or fails to create falls back to GLES. Android
  requires Vulkan 1.1 only of 64-bit devices, and most Google TV devices
  run a 32-bit userspace (below), so Vulkan can't be assumed there.
  *A0:* on the Android TV and Google TV emulators wgpu gets Vulkan
  (SwiftShader) and, forced, GLES 3.0; both draw. On the reference TV
  device (Chromecast with Google TV 4K, 32-bit userspace, Mali-G31) wgpu
  gets Vulkan 1.3 and draws with it, so its Vulkan driver is usable;
  forced GLES 3.2 draws too. On an NVIDIA SHIELD (64-bit, Tegra X1+)
  Vulkan draws but forced GLES fails to open the device ("Parent device
  is lost"). *A1:* its EGL gives a desktop GL 3.3 context, on which
  wgpu-core's indirect-draw validation can't build its compute pipeline,
  so A1 must still make the fallback work there (PROGRESS).
- **Builds**: `cargo-ndk` builds the `cdylib` for `arm64-v8a`,
  `armeabi-v7a` (many TV devices run a 32-bit userspace on a 64-bit CPU,
  including Chromecast with Google TV and the Google TV Streamer; wgpu
  builds for it) and `x86_64` (the emulator); Gradle packages it, and
  `./gradlew assembleDebug` runs `cargo-ndk` itself. `minSdk` is API 26
  (Android 8): every Google TV device ships Android 10 or later, and
  older Android TV boxes are out of scope (A0). *A0:* the reference TV
  device runs only 32-bit code (`armeabi-v7a`) and the app runs there as
  `armeabi-v7a`, so that ABI stays in every build.
- **Grid and scale**: an even scale from 2 to 8 (§2.1, D19), chosen from
  the display's size: at 1080p the default 4× (D1) gives 480×270 cells,
  and at 4K the same tank is drawn at 8×, so a tank looks the same on any
  TV. Kotlin passes the device's TV status at initialization. Phones use
  the web's width rule (§3.5), with sides clamped to 16–2048 cells. A new
  tank takes its grid from the first drawable surface. On phones, compute
  the scale and grid with the longer side as the width, then swap the
  cell counts for a tall tank. A 1080×2400 surface gives 400×180 cells
  wide or 180×400 cells tall, both at 6×. The tank keeps its grid across
  display changes and host handoffs. Rendering uses the largest even
  scale that fits, or 1× when needed. Settings offers Auto and 2×, 4×,
  6× or 8×. Changing the scale opens a confirmation where the choice (and
  an optional preset) is still adjustable. Cancel, Back or a tap outside
  returns to Settings. Confirming from in-app Settings starts a fresh tank
  using the Activity's surface size. Settings opened from the system
  screensaver picker queues the change for the next drawable host. Rust
  backs up the previous tank in a rotation of three and applies the scale
  after saving the new tank.
  *A0:* both 4K TVs tried give the Dream a 1920×1080 surface when their UI
  runs at 1080p.
- **New tank presets** (#591). On both phones and TVs, **New tank** in
  Settings lets the player choose any of the five shared `TankPreset` layouts
  (`Empty`, `Nature`, `Iwagumi`, `Dutch`, `Artificial`) at the tank's current
  scale and shape, reusing the saved world's dimensions and settings
  (`easy_mode`, creature cap, time ratio). Confirming warns that the current
  tank is kept as a backup (`before-scale-change` or `before-shape-change`
  when combined with a scale or orientation change, otherwise
  `before-preset-change`, each in a rotation of three), saves the generated world before replacing the live tank, and keeps the
  prior tank on Back, Cancel, or save failure. Scale and phone Orientation
  confirmations also include a **Preset** choice (`Starter` by default for
  the stocked starter tank, or any of the five presets) so choosing a preset
  with a scale or orientation change runs as one replacement. Settings opened
  from the system screensaver picker have no drawable surface, so a preset
  there queues like a scale change (`pending_scale` at the current scale plus
  `pending_preset`) and applies on the Activity's next resume. Orientation
  changes there take no preset. A replacement request parked while a host has
  no surface belongs to that host: it is refused (reply 0) when the host stops
  and never moves to another.
- **Tank shape** (#572). The saved grid determines the shape. A grid with
  more rows than columns is tall. A phone's Activity requests
  `sensorPortrait` for tall tanks and `sensorLandscape` for wide tanks
  using the last known shape and updates the request when the save
  finishes loading. If the surface still differs after about 1.5 s,
  the Activity crops and pans to fill it using the Dream's camera policy.
  It does this immediately in multi-window mode. A surface resize keeps
  the saved tank and its grid. New tanks default to wide, including when
  the Dream draws first without a save. To exercise shape changes over
  adb, use
  `adb shell am start -n io.github.robhannan.desktank/.DeskTankActivity --es tank_shape tall`
  or pass `wide`. A different shape starts a fresh tank after saving the
  previous one in the rotating `before-shape-change` backups. The last
  three shape changes are kept. A fourth drops the oldest backup. If the
  fresh tank fails to save, the previous save remains and can return on
  relaunch. A matching shape keeps the current tank. Android TV only
  creates wide tanks and ignores the extra. On phones, the Orientation
  choice in Settings offers Portrait and Landscape. Confirming starts a
  fresh tank with the selected shape and backs up the current one through
  the same shape-change path. Cancel, Back or a tap outside returns to
  Settings and preserves the current tank.
- **Screensaver** (the Dream):
  - full screen, non-interactive (`isInteractive = false`), so any key or
    touch ends it, as a screensaver should; no tools or cheats (D20), and
    an inspect card only as the tour's option (D29);
  - it starts drawing on `onDreamingStarted` and stops, saves and
    releases the surface on `onDreamingStopped`;
  - on a phone, when screen and tank shapes differ, the Dream and the
    future live wallpaper crop to fill the screen with square texels and
    pan along the cropped axis at minimum cover zoom. In the Dream, each
    sweep takes about a minute. With the tour on, the pan is the
    establishing view and resumes from the same point at each pull-back.
    Every shot and glide stays at or above minimum cover zoom;
  - to protect OLED and plasma TVs from burn-in by the static bed and
    glass edges, it runs the camera tour (D29, on by default): the view
    zooms in on one creature at a time, follows it, glides to the next
    and now and then pulls back to the whole tank, optionally with the
    creature's inspect card stepping through its pages (off by default).
    The Dream reads two booleans from its `SharedPreferences` file
    `dream` on each start and passes them to Rust: `tour` (default
    true) and `tour_card` (default false). Each start seeds the tour from
    the world seed and the uptime clock. The settings window edits them.
    The Activity never tours;
  - its `android:settingsActivity` metadata points to a no-display
    `SettingsActivity` that launches or brings forward the tank Activity
    with the same settings window open.
- **Choosing the screensaver**: plain Android TV and phones list the
  Dream in Settings (Display → Screen saver). Google TV devices (Android
  TV 12 and later: Chromecast with Google TV, Google TV Streamer, and
  Google TV sets) hide third-party screensavers from that picker, or
  have none. The app's Screensaver section shows whether DeskTank is
  selected and links to the system picker when available. On TV without
  that picker, it shows the one-time ADB grant for `WRITE_SECURE_SETTINGS`.
  After the grant, **Use DeskTank as screensaver** selects its Dream
  in `screensaver_components` and enables the Android screensaver.
  A launcher with a screensaver override is the other route, though a 2025 Google TV update
  blocked one such launcher (Projectivy). *A0:* on the Google TV emulator
  image (Android 16) `adb shell settings put secure screensaver_components`
  selects the Dream and it runs. On the reference TV device (Chromecast
  with Google TV 4K, Android 14, a 2025 build) there is no screensaver
  picker at all (`android.settings.DREAM_SETTINGS` doesn't resolve), and
  the same `settings put` selects the Dream: the screensaver timeout
  starts it, a remote key ends it, and the setting survives a reboot.
  Turning on network ADB there takes Wireless debugging (pairing
  with a code), and the "Stay awake" developer option stops the
  screensaver from starting; A1's README says both (PROGRESS).
- **Easy mode and OLED mode** (§2.6, both off by default): Settings saves
  both in `SharedPreferences` and applies changes to the shared tank
  over JNI. The Activity and Dream read them when they start. The
  launcher still accepts `--ez oled true` or `--ez oled false` from adb
  to set and save OLED mode for testing.
- **Simulation** (§2.3, Simple by default): Settings applies Simple or
  Full mode to the shared tank immediately. The choice is saved in
  `SharedPreferences` and used by both the Activity and the Dream, including
  after creating a new tank or changing its scale or orientation. Returning
  to Simple discards the additional water chemistry fields.
- **UI size** (§2.6, Normal by default): a Settings choice row under Scale
  steps the HUD (palette, species and inspect cards, magnifier bezel) and
  the Activity's menu button, saved in `SharedPreferences` (`ui_size`, the
  step 0 to 3). It changes only the HUD, so it applies at once with no
  new-tank confirmation, through the same JNI path as OLED mode.
- **Persistence**: one shared tank across the modes (D10): the same
  envelope and payload as §2.6, through `SaveStore` with the tank name
  `main` in the `tanks` subdirectory of `Context.getFilesDir()` (passed in
  over JNI). Every host runs in the one app process, so at most one
  surface owns the tank at a time. When another becomes visible it takes
  over as in §2.6's saver handover. Saves happen when a surface stops or
  is destroyed, and every 5 minutes while drawing. The app offers export
  and import of a save file (Storage Access Framework), so a tank moves
  between Android, the web and the desktop.
- **Time and power** (§6.2):
  - world time runs only while a surface is visible (§2.6); optional
    catch-up works as on native;
  - 30 fps cap; 15 fps on battery and paused in battery saver
    (`BatteryManager`, `PowerManager.isPowerSaveMode`); a TV is always
    on mains power, and a phone Dream runs only while charging;
  - nothing runs while no surface is visible: the render thread parks and
    no timers are left set.
- **Interaction** (app only): touch as on the web (§3.5). D-pad control
  of the tools on a TV (a cursor moved by the arrows) is open.
