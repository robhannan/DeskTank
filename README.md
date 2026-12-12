# DeskTank

A lightweight virtual aquarium for your desktop, written in Rust.

DeskTank renders a calm, living fish tank that can run as any combination of:

- **Wallpaper** — drawn behind your desktop icons
- **Screensaver** — takes over when the machine is idle
- **Lock screen** — shown while the session is locked (where the OS allows it)
- **Overlay** — a transparent, click-through layer floating above open windows

## Goals

- **Minimal resource use** — low idle CPU/GPU, small memory footprint, frame rate that throttles when hidden or on battery.
- **Rust first** — idiomatic, safe Rust with platform-specific code isolated behind small, well-defined boundaries.
- **Cross-platform** — macOS, Windows and Linux.

**[Try the sand tank in your browser](https://robhannan.github.io/DeskTank/)**: the simulation and GPU renderer compiled to WebAssembly (WebGPU, or WebGL2 as the fallback). Pour sand, gravel, rock, bubbles and food into the water, glue rocks in place and place bubblers, with the mouse or touch (drag pours, two-finger drag scoops, long-press inspects). Add creatures from the palette, inspect one to see its card and give it a name (N, or tap the Name row on its card). To make fish flee the pointer, enable **Fish avoid the pointer** in web Settings or press **A** in `desktank window`. Cursor avoidance starts off. The tank is saved in your browser (when you leave the page, and every 5 minutes while it runs) and reopened next visit; **Export** and **Import** move it to and from the desktop app. After the first online visit, you can reopen the aquarium offline. Use your browser’s install command or **Add to Home Screen** to launch it as an app. Open it in a second tab and that tab shows "open in another tab" with **Take over**.

Advanced building lets you build behind existing structures: enable **Advanced building** in web Settings (or `[building] advanced = true` for `desktank window`), pick one of the eight depth layers (shown as "Layer 4 of 8", 1 is the front glass) with **Page Up** / **Page Down** (web: the Nearer and Further buttons), and switch the layers in front between ghosted and hidden with **V**. Everything you place goes into that layer.

Plant sway is off by default. Enable **Plant sway** in web Settings or press **S** in `desktank window`. Where battery power is detected, also enable **Allow plant sway on battery** in web Settings or press **Shift+S** in the window. To start the desktop window with both enabled, run `desktank window --sway --sway-on-battery`.

## Status

Early days: the falling-sand simulation core works (see the browser demo above) and renders in a window. Working commands:

```sh
cargo run --release -p desktank -- window   # the tank in a window: click a tab in the palette (top left; G / Shift+G step the tabs), then a sub-tab where it has several (H / Shift+H; scrolling over the palette steps through every sub-tab), then an item (or keys 1–9 and 0 within the sub-tab) for a tool, material, device, plant or creature, left drag uses it, right drag scoops, scroll sets the brush size, F cycles nutrient, CO₂, light and water flow (the tint changes from teal to yellow as water speed increases), W changes the water, Q shows the water quality, X mounts the next device on the other side glass (the see-through ghost shows where it goes; scooping any part of a device removes it whole), each plant species has its own item under Plants and P cycles how the selected one starts (seeds, cuttings, fragments, runners or buds, as the species allows), the Konami code (↑↑↓↓←→←→BA) opens a cheat field in the title bar (type `help`, Enter runs, Esc closes); inspecting a creature shows its card, and N or a click on its Name row names it there (Enter names, Esc cancels; names are saved); `[building] advanced = true` in `config.toml` turns on advanced building (build in one of eight depth layers, shown in the title bar; Page Up / Page Down move the layer nearer or further back, V ghosts or hides the layers in front); --time HH:MM lights it for a time of day. The tank is saved (to `~/Library/Application Support/DeskTank/tanks`, `%APPDATA%\DeskTank\tanks` or `~/.local/share/desktank/tanks`; `DESKTANK_DATA_DIR` overrides) every 5 minutes, when hidden and on close, and reopened next time; --fresh starts a new tank, --no-save neither loads nor saves; creatures age, grow while fed and die of old age, starvation or foul water (their corpses sink and rot into detritus): --easy-mode lets only old age kill, --creature-cap N sets the population cap (default 60), both saved with the tank; creatures added one after another make pairs, and well-fed adults breed (guppies and cherry shrimp give birth, other fish lay amber eggs that hatch), slower as the tank fills; colour morphs pass on (crossed cherry shrimp revert to brown), and bettas, gouramis and guppies eat fry and shrimp they catch (not in easy mode)
cargo run --release -p desktank -- export tank.dtank   # copy the newest save to a file (opens on the web with Import)
cargo run --release -p desktank -- import tank.dtank   # make a save file (e.g. the web's Export) the tank's newest save; quit the app first
cargo run --release -p desktank -- bench    # 60 s scripted pour + settle, prints CPU, tick, GPU and memory numbers
cargo run --release -p desktank -- bench --catch-up  # Compare 24 h of catch-up with full simulation, no GPU
cargo run --release -p desktank -- capture --script crates/desktank/tests/scenes/starter.toml --out shots   # headless PNG capture
```

The other commands are still stubs that print "not yet implemented".

Capture scripts and the render tests are described in [docs/capture.md](docs/capture.md).

## Building

Install [rustup](https://rustup.rs); the pinned toolchain in `rust-toolchain.toml` is fetched automatically. On Linux, install the system packages the windowing, tray and render crates need (CI installs them already):

```sh
sudo apt-get install libxkbcommon-dev libwayland-dev libdbus-1-dev mesa-vulkan-drivers
```

Then:

```sh
cargo build --workspace            # debug build of every crate
cargo run -p desktank -- --help    # list the commands
cargo build --release --workspace  # small, stripped release binaries
cargo test --workspace
```

Before a PR, also run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo deny check` (`cargo install --locked cargo-deny`).

Set power, plant sway and life preferences for `desktank window` in
[`config.toml`](docs/config.md). Changes apply while the window is open.
Use `--catch-up` or set `catch_up = true` in `[life]` to advance the tank
when it reopens or resumes after a power or visibility pause.
Use `--ecosystem-mode full` or set `ecosystem_mode = "full"` in `[life]` to
enable the Full ecosystem fields. The mode is saved with the tank. In Full
mode a tank rests at room temperature (20 °C); place a heater from the device
palette to warm it (50, 100, 200 or 300 W, each with its own target, 25 °C by
default).

With `desktank window` running, use `desktank status` to see its state,
`desktank feed [FOOD]` to drop food (flake food by default), and
`desktank pause` to pause or resume the tank. `desktank interact on|off|toggle`
sets the interact flag reported by status. The window itself is always interactive.

## Web

The [web version](https://robhannan.github.io/DeskTank/) (SPEC §3.5, D15) is `crates/desktank-web`, a wasm-bindgen host that drives `desktank-render`'s `Tank` through wgpu (WebGPU first, WebGL2 as the fallback; `?backend=webgpu|webgl2` forces one), plus the static page in `web/` (TypeScript, emitted to JS by the build). To build and preview it locally you need [Node](https://nodejs.org) 22.18+ (it runs the TypeScript scripts directly), [pnpm](https://pnpm.io) and the wasm-bindgen CLI at the version in `Cargo.lock`; [`wasm-opt`](https://github.com/WebAssembly/binaryen) is used if it is on the `PATH`:

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.130
pnpm install
pnpm build:web           # builds target/site/ and reports the gzip transfer size (budget 3 MB)
pnpm build:web:webos     # the Chrome 68 variant for LG webOS 5 TVs (SPEC D26) in target/site-webos/, served at /webos/
pnpm typecheck           # strict tsc over the page, scripts and tests (after a build)
pnpm serve:web           # then open http://127.0.0.1:8000
pnpm exec playwright install chromium
pnpm test:web            # Playwright: smoke test, context-loss recovery, render match with the native reference, tools with mouse and touch, settings
pnpm bench:web chrome 60 # p50/p95 loop and drawn-frame intervals over 60 s of pouring at DPR 2 (also chromium, firefox, webkit)
```

`?dpr=<n>` caps the canvas's device pixels per CSS pixel (1 by default on the webOS build) and `?debug=1` lists the startup steps and any error on screen.

Turn on **Catch up after time away** in Settings to advance your tank when
you return to a hidden tab or reopen a saved tank.

Pushes to `main` deploy it to GitHub Pages (`.github/workflows/pages.yml`).

## Android

Install the debug APK and open **DeskTank** from the launcher on a phone or
Android TV. The app and the DeskTank screensaver share one saved tank. Tap to
use the active tool (sand by default), drag to pour, drag with two fingers
to scoop and hold for half a second to inspect a cell, plant, device or
creature in logcat. Tap the tank menu button on a phone or press OK or Menu
on TV to open the same pixel-art tool palette as the desktop; its last slot
(the cog) opens **Settings**. Tap a slot to choose it, or tap the tank to
close the palette. On TV use the D-pad to move the highlighted slot, OK to
choose it and Back to close the palette.

With JDK 17+, the Android SDK and pinned NDK, `cargo-ndk` and the Rust
Android targets installed, build and install with:

```sh
(cd android && ./gradlew assembleDebug)
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -W -n io.github.robhannan.desktank/.DeskTankActivity
```

**Settings** opens a pixel-art window over the live tank. Tap a control
or use the D-pad to move focus, Left/Right to cycle choices and OK to
activate the focused row. Back or a tap outside closes the window.
Settings saves your scale, rendering backend, easy mode, OLED mode and
screensaver tour options. Changing scale starts a fresh tank when the
tank next opens and keeps the previous one as a backup.

To set DeskTank as your screensaver, open **Settings → Screensaver** and
choose **Open Android screensaver settings** if available, then select
**DeskTank aquarium**. On Google TV without that picker, connect over ADB
(pair with Wireless debugging if prompted) and grant permission once:

```sh
adb shell pm grant io.github.robhannan.desktank android.permission.WRITE_SECURE_SETTINGS
```

Reopen **Settings** and select **Use DeskTank as screensaver**. Turn off
the **Stay awake** developer option to let idle time start the screensaver.

Run `pnpm test:android` on a test device or emulator after building the APK
and installing the Node dependencies. Tapsmith clears DeskTank's app data at
suite startup, then exercises the Activity and the Dream. Set `ANDROID_SERIAL`
if several devices are connected.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
