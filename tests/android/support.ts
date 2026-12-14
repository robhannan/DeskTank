// Helpers for the Android tests (tests/android/, SPEC §7): adb for what
// Tapsmith has no API for (secure settings, the dream manager, logcat), and
// a PNG decoder for its screenshots.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { inflateSync } from "node:zlib";

export const PACKAGE = "io.github.robhannan.desktank";
export const ACTIVITY = `${PACKAGE}/.DeskTankActivity`;
export const SETTINGS_ACTIVITY = `${PACKAGE}/.SettingsActivity`;
export const DREAM = `${PACKAGE}/.DeskTankDream`;
// The same component as `dumpsys` prints it.
export const DREAM_FULL = `${PACKAGE}/${PACKAGE}.DeskTankDream`;

const run = promisify(execFile);

// Runs `adb shell <args>` on the device under test. adb itself reads
// ANDROID_SERIAL; set it (tapsmith.config.ts passes the same one to
// Tapsmith) when more than one device is attached.
export async function shell(...args: string[]): Promise<string> {
  const { stdout } = await run("adb", ["shell", ...args], { maxBuffer: 64 << 20 });
  return stdout.replaceAll("\r\n", "\n");
}

export async function adb(...args: string[]): Promise<string> {
  const { stdout } = await run("adb", args, { maxBuffer: 64 << 20 });
  return stdout.replaceAll("\r\n", "\n");
}

export async function readPrefs(file: "desktank" | "dream" = "desktank"): Promise<string> {
  const path = `shared_prefs/${file}.xml`;
  return shell("run-as", PACKAGE, "sh", "-c", `'if [ -f ${path} ]; then cat ${path}; fi'`);
}

// A secure setting's value, or undefined when it isn't set.
export async function getSecure(name: string): Promise<string | undefined> {
  const value = (await shell("settings", "get", "secure", name)).trim();
  return value === "null" ? undefined : value;
}

export async function putSecure(name: string, value: string | undefined): Promise<void> {
  if (value === undefined) await shell("settings", "delete", "secure", name);
  else await shell("settings", "put", "secure", name, value);
}

// `dumpsys dreams`'s current Dream, or "" when none is running.
export async function currentDream(): Promise<string> {
  const out = await shell("dumpsys", "dreams");
  return /mCurrentDream[^\n]*?ComponentInfo\{([^}]+)\}/.exec(out)?.[1] ?? "";
}

// Lines in the crash buffer and main logcat that show a crash of our app's
// process. Other processes' crashes don't count: the TV emulator's SystemUI
// logs an unrelated FATAL EXCEPTION (PROGRESS, A0). A Rust panic in a JNI
// callback becomes a Java exception the shim doesn't catch, so it shows as
// a FATAL EXCEPTION too.
export function appFatals(crash: string, main: string): string[] {
  const ours = new RegExp(`Process: ${PACKAGE.replaceAll(".", "\\.")}(?![\\w.])`);
  const found: string[] = [];
  const lines = (crash + "\n" + main).split("\n");
  lines.forEach((line, i) => {
    if (line.includes("FATAL EXCEPTION")) {
      // "Process: <name>, PID: <pid>" follows the header, possibly after
      // lines other processes interleave.
      const next = lines.slice(i + 1, i + 20);
      const end = next.findIndex((l) => l.includes("FATAL EXCEPTION") || l.trim() === "");
      if (next.slice(0, end === -1 ? next.length : end).some((l) => ours.test(l))) {
        found.push(line, ...next.slice(0, 5));
      }
    } else if (line.includes(`>>> ${PACKAGE} <<<`)) {
      // A native crash's tombstone header (a release build aborts on a
      // panic; libc's own "Fatal signal" line truncates the process name).
      found.push(line);
    } else if (/ E DeskTank\s*: panic: /.test(line)) {
      // The host's panic hook (crates/desktank-android).
      found.push(line);
    }
  });
  return found;
}

// Scope reads to the test's start on the device clock. Clearing logcat can
// fail on a device and also discards logs from unrelated processes.
export async function logcatTime(): Promise<string> {
  return (await shell("date", "+%s.%N")).trim();
}

export async function saveTimeZone(): Promise<() => Promise<void>> {
  const originalZone = (await shell("getprop", "persist.sys.timezone")).trim();
  const automatic = (await shell("settings", "get", "global", "auto_time_zone")).trim();
  return async () => {
    try {
      await shell("cmd", "alarm", "set-timezone", originalZone);
    } finally {
      if (automatic === "null") await shell("settings", "delete", "global", "auto_time_zone");
      else await shell("settings", "put", "global", "auto_time_zone", automatic);
    }
  };
}

export async function pinDaytimeZone(): Promise<number> {
  await shell("settings", "put", "global", "auto_time_zone", "0");
  // Aim for 13:00, an hour after the tank's default noon. Use UTC+1 at 13:00 UTC.
  const offsetHours = (13 - new Date().getUTCHours()) || 1;
  await setTimeZoneOffset(offsetHours);
  return offsetHours;
}

export async function setTimeZoneOffset(offsetHours: number): Promise<void> {
  // IANA's Etc/GMT names use the POSIX sign convention.
  const zone = `Etc/GMT${offsetHours > 0 ? "-" : "+"}${Math.abs(offsetHours)}`;
  await shell("cmd", "alarm", "set-timezone", zone);
  const actual = (await shell("date", "+%z")).trim();
  if (Number(actual) !== offsetHours * 100) {
    throw new Error(`expected device time zone ${zone}, got UTC offset ${actual}`);
  }
}

// Use the test host's UTC clock. Allow one minute of skew at either end of
// the launch-to-frame interval, including when the interval crosses midnight.
export function expectedLocalMinutes(offsetHours: number, since: number): number[] {
  const first = Math.floor(since / 60_000) + offsetHours * 60 - 1;
  const last = Math.floor(Date.now() / 60_000) + offsetHours * 60 + 1;
  return Array.from({ length: last - first + 1 }, (_, i) => (first + i) % 1440);
}

export async function logcat(since: string): Promise<{ crash: string; main: string }> {
  return {
    crash: await adb("logcat", "-d", "-T", since, "-b", "crash", "-v", "threadtime"),
    main: await adb("logcat", "-d", "-T", since, "-v", "threadtime"),
  };
}

export async function waitForFirstFrame(
  host: "App" | "Dream",
  since: string,
  timeoutMs: number,
): Promise<{ width: number; height: number; camera: boolean; minute: number }> {
  const frame = new RegExp(` I DeskTank\\s*: first frame (\\d+)x(\\d+)[^\\n]*, host ${host}, camera (on|off), tank minute (\\d+)\\)`);
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const { crash, main } = await logcat(since);
    const fatals = appFatals(crash, main);
    if (fatals.length > 0) throw new Error(`the app crashed before its first frame:\n${fatals.join("\n")}`);
    const match = frame.exec(main);
    if (match) {
      return { width: Number(match[1]), height: Number(match[2]), camera: match[3] === "on", minute: Number(match[4]) };
    }
    await new Promise((resolve) => setTimeout(resolve, 1000));
  }
  throw new Error(`no ${host} first frame within ${timeoutMs / 1000} s`);
}

// The host logs the settings window's state as it changes: `settings: open`,
// `settings: focus <row key>` (on open, and when the focus moves) and
// `settings: close`. They are written when the render thread applies the
// change, before any frame shows it. A software GPU can take seconds a frame
// and its display lags further, so tests wait for the state here and then give
// the screenshot a generous time to catch up.
export const settingsLine = (text: string) => new RegExp(` I DeskTank\\s*: settings: ${text}$`, "m");

// `first` and then `second`, each on a line of its own.
export const inOrder = (first: RegExp, second: RegExp) =>
  new RegExp(`${first.source}[\\s\\S]*${second.source}`, "m");

// Waits until the log since `since` matches `pattern`, failing at once on a
// crash. The message names what was awaited, so a failure says whether the
// host never reached the state or only the screen was late.
export async function waitForLog(
  since: string,
  pattern: RegExp,
  timeoutMs: number,
  what: string,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const { crash, main } = await logcat(since);
    const fatals = appFatals(crash, main);
    if (fatals.length > 0) throw new Error(`the app crashed while waiting for ${what}:\n${fatals.join("\n")}`);
    if (pattern.test(main)) return;
    if (Date.now() >= deadline) {
      const host = main.split("\n").filter((line) => / I DeskTank\s*: (?:settings|host): /.test(line));
      throw new Error(`no ${what} in the log within ${timeoutMs / 1000} s; the host logged:\n${host.join("\n")}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

export async function recordedFatals(since: string): Promise<string[]> {
  const { crash, main } = await logcat(since);
  return appFatals(crash, main);
}

// Where the tank-tools palette's slots are, from the host's
// `palette: layout ...` log line, written when the palette is rebuilt or
// refitted: its top-left and the surface pixels per palette pixel, how many
// slots each row has (`tabs` doesn't count the Settings slot after them),
// whether it runs down the left (portrait), the renderer's slot side and
// pitch in palette pixels, and the display's pixels per dp.
export interface PaletteLayout {
  x: number;
  y: number;
  scale: number;
  tabs: number;
  subs: number;
  items: number;
  morphs: number;
  /** Whether the brush size row (smaller, current, larger) is the last row. */
  size: boolean;
  portrait: boolean;
  slot: number;
  pitch: number;
  density: number;
}

export function lastPaletteLayout(log: string): PaletteLayout | undefined {
  const lines = [...log.matchAll(
    / I DeskTank\s*: palette: layout origin=(\d+),(\d+) scale=(\d+) tabs=(\d+) subs=(\d+) items=(\d+) morphs=(\d+) size=(\d) settings=1 portrait=(\d+) slot=(\d+) pitch=(\d+) density=([\d.]+)/g,
  )];
  const m = lines.at(-1);
  if (!m) return undefined;
  const [x, y, scale, tabs, subs, items, morphs, size, portrait, slot, pitch, density] = m.slice(1).map(Number);
  return { x, y, scale, tabs, subs, items, morphs, size: size === 1, portrait: portrait === 1, slot, pitch, density };
}

// The surface-pixel centre of a palette slot. Tabs, then sub-tabs if any,
// items, then morphs or the size row if any, form rows in landscape and columns in portrait;
// each row and column starts after a gap of `pitch - slot` palette pixels
// (hud.rs).
export function paletteSlot(
  layout: PaletteLayout,
  row: "tabs" | "subs" | "items" | "morphs" | "size",
  column: number,
): { x: number; y: number } {
  const rows = [
    "tabs",
    ...(layout.subs > 0 ? ["subs"] : []),
    "items",
    ...(layout.morphs > 0 ? ["morphs"] : []),
    ...(layout.size ? ["size"] : []),
  ];
  const index = rows.indexOf(row);
  if (index < 0) throw new Error(`the palette has no ${row} row: ${JSON.stringify(layout)}`);
  const [x, y] = layout.portrait ? [index, column] : [column, index];
  const centre = (n: number) => layout.pitch - layout.slot + layout.pitch * n + layout.slot / 2;
  return {
    x: Math.round(layout.x + layout.scale * centre(x)),
    y: Math.round(layout.y + layout.scale * centre(y)),
  };
}

// The palette's size in surface pixels at `scale` (its own by default): the
// widest row, the Settings slot included, by every row, turned on its side
// in portrait.
export function paletteSize(layout: PaletteLayout, scale = layout.scale): { width: number; height: number } {
  const counts = [layout.tabs + 1, layout.subs, layout.items, layout.morphs, layout.size ? 3 : 0]
    .filter((n, i) => i === 0 || n > 0);
  const gap = layout.pitch - layout.slot;
  const widest = Math.min(Math.max(...counts), 13);
  const along = scale * (gap + layout.pitch * widest);
  const across = scale * (gap + layout.pitch * counts.length);
  return layout.portrait ? { width: across, height: along } : { width: along, height: across };
}

export interface Image {
  width: number;
  height: number;
  // RGBA8, row-major.
  rgba: Uint8Array;
}

export interface SettingsWindow {
  imageHeight: number;
  top: number;
  bottom: number;
  focusY: number | undefined;
}

// Find the centered HUD frame and its gold focus stripe in a screenshot.
// This reads the drawn pixels, which have no corresponding Android views.
export function settingsWindow({ width, height, rgba }: Image): SettingsWindow | undefined {
  const center = Math.floor(width / 2);
  const span = Math.floor(width / 8);
  const matches = (x: number, y: number, r: number, g: number, b: number, tolerance = 0) => {
    const i = (y * width + x) * 4;
    return Math.abs(rgba[i] - r) <= tolerance &&
      Math.abs(rgba[i + 1] - g) <= tolerance &&
      Math.abs(rgba[i + 2] - b) <= tolerance;
  };
  const frame = (x: number, y: number) => matches(x, y, 0x2a, 0x36, 0x48);
  const edge = (y: number) => frame(center - span, y) && frame(center, y) && frame(center + span, y);
  let top = 0;
  while (top < height && !edge(top)) top++;
  let bottom = height - 1;
  while (bottom > top && !edge(bottom)) bottom--;
  if (bottom - top < 40) return undefined;

  let left = center;
  while (left > 0 && frame(left - 1, top)) left--;
  // Measure the top border. Screen scaling can blend a pixel at the
  // left edge and make the side border appear narrower than it is.
  let scale = 0;
  while (top + scale < bottom && edge(top + scale)) scale++;
  if (scale === 0) return undefined;
  // Android's screenshot colour conversion can round the focus stripe by a few levels.
  const stripe = left + 3 * scale + Math.floor((scale - 1) / 2);
  const gold = (y: number) => matches(stripe, y, 0xf4, 0xe9, 0xc8, 4);
  let focus = top;
  while (focus < bottom && !gold(focus)) focus++;
  let end = focus;
  while (end < bottom && gold(end)) end++;
  const focusY = end > focus ? Math.floor((focus + end) / 2) : undefined;
  return { imageHeight: height, top, bottom, focusY };
}

// Decodes an 8-bit, non-interlaced RGB or RGBA PNG (what `screencap` and
// Tapsmith's screenshots are).
export function decodePng(png: Uint8Array): Image {
  const view = new DataView(png.buffer, png.byteOffset, png.byteLength);
  let pos = 8;
  let width = 0;
  let height = 0;
  let channels = 0;
  const idat: Uint8Array[] = [];
  while (pos < png.length) {
    const len = view.getUint32(pos);
    const type = String.fromCharCode(...png.subarray(pos + 4, pos + 8));
    const data = png.subarray(pos + 8, pos + 8 + len);
    if (type === "IHDR") {
      const d = new DataView(data.buffer, data.byteOffset, data.byteLength);
      width = d.getUint32(0);
      height = d.getUint32(4);
      const [depth, colour, , , interlace] = data.subarray(8, 13);
      channels = colour === 6 ? 4 : colour === 2 ? 3 : 0;
      if (depth !== 8 || channels === 0 || interlace !== 0) {
        throw new Error(`unsupported PNG: depth ${depth}, colour type ${colour}, interlace ${interlace}`);
      }
    } else if (type === "IDAT") {
      idat.push(data);
    } else if (type === "IEND") {
      break;
    }
    pos += 12 + len;
  }
  const raw = inflateSync(Buffer.concat(idat));
  const stride = width * channels;
  const out = new Uint8Array(width * height * 4);
  let prev = new Uint8Array(stride);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)];
    const row = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    const cur = new Uint8Array(stride);
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? cur[x - channels] : 0;
      const b = prev[x];
      const c = x >= channels ? prev[x - channels] : 0;
      let p: number;
      switch (filter) {
        case 0: p = 0; break;
        case 1: p = a; break;
        case 2: p = b; break;
        case 3: p = (a + b) >> 1; break;
        case 4: {
          const pa = Math.abs(b - c);
          const pb = Math.abs(a - c);
          const pc = Math.abs(a + b - 2 * c);
          p = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
          break;
        }
        default: throw new Error(`bad PNG filter ${filter} on row ${y}`);
      }
      cur[x] = (row[x] + p) & 0xff;
    }
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 4;
      out[o] = cur[x * channels];
      out[o + 1] = cur[x * channels + 1];
      out[o + 2] = cur[x * channels + 2];
      out[o + 3] = channels === 4 ? cur[x * channels + 3] : 255;
    }
    prev = cur;
  }
  return { width, height, rgba: out };
}

// What the frame shows, sampling every `step`th pixel each way: the share
// of the whole frame that is water (blue well above red and at least
// green: the lit water's gradient from #1f4e79 down to its dark depths) and
// the share of the bottom quarter that is sand (warm and light, #d8c08a and
// its texels). A blank, black or one-colour frame has no sand.
export function tankShares(image: Image, step = 4): { water: number; sand: number } {
  let water = 0;
  let all = 0;
  let sand = 0;
  let bottom = 0;
  const floor = Math.floor(image.height * 0.75);
  for (let y = 0; y < image.height; y += step) {
    for (let x = 0; x < image.width; x += step) {
      const o = (y * image.width + x) * 4;
      const [r, g, b] = [image.rgba[o], image.rgba[o + 1], image.rgba[o + 2]];
      all++;
      if (b >= r + 30 && b >= g) water++;
      if (y >= floor) {
        bottom++;
        if (r >= 150 && r >= b + 50) sand++;
      }
    }
  }
  return { water: all ? water / all : 0, sand: bottom ? sand / bottom : 0 };
}

// Sample every row so a regular stripe pattern cannot alias with the stride.
export function tourShares(image: Image): { water: number; drawnRows: number } {
  let drawnRows = 0;
  const samples = Math.ceil(image.width / 4);
  for (let y = 0; y < image.height; y++) {
    let lit = 0;
    for (let x = 0; x < image.width; x += 4) {
      const offset = (y * image.width + x) * 4;
      if (Math.max(image.rgba[offset], image.rgba[offset + 1], image.rgba[offset + 2]) > 24) lit++;
    }
    if (lit >= samples / 4) drawnRows++;
  }
  return { water: tankShares(image).water, drawnRows: drawnRows / image.height };
}
