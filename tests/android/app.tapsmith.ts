// A3 smoke tests for tank input, the tool menu and shared settings.
import { mkdir, writeFile } from "node:fs/promises";
import { afterAll, beforeAll, expect, test, type Device } from "tapsmith";
import {
  ACTIVITY,
  PACKAGE,
  SETTINGS_ACTIVITY,
  adb,
  decodePng,
  expectedLocalMinutes,
  inOrder,
  logcat,
  lastPaletteLayout,
  logcatTime,
  paletteSize,
  paletteSlot,
  type PaletteLayout,
  pinDaytimeZone,
  readPrefs,
  recordedFatals,
  saveTimeZone,
  setTimeZoneOffset,
  settingsLine,
  settingsWindow,
  shell,
  type SettingsWindow,
  tankShares,
  waitForFirstFrame,
  waitForLog,
} from "./support.ts";

const OUT = "tapsmith-results/app";
let logStart: string;
let offsetHours: number;
let restoreTimeZone: (() => Promise<void>) | undefined;

const key = (...names: string[]) => shell("input", "keyevent", ...names);

// What a slow emulator needs: CI's software GPU takes about 3 s a frame, the
// host applies a key between frames, and the display shows a frame several
// seconds after it is drawn. Waits that depend on a frame use this.
const SLOW = 45_000;

async function captureSettings(
  device: Device,
  name: string,
  accept: (window: SettingsWindow) => boolean = () => true,
): Promise<SettingsWindow> {
  let result: SettingsWindow | undefined;
  await expect.poll(async () => {
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    await writeFile(`${OUT}/${name}.png`, shot.data);
    result = settingsWindow(decodePng(shot.data));
    return result !== undefined && accept(result);
  }, { timeout: SLOW }).toBe(true);
  if (result === undefined) throw new Error("settings window missing from screenshot");
  return result;
}

const windowHeight = ({ top, bottom }: SettingsWindow) => bottom - top;

beforeAll(async () => {
  await mkdir(OUT, { recursive: true });
  logStart = await logcatTime();
  restoreTimeZone = await saveTimeZone();
  offsetHours = await pinDaytimeZone();
  // Start with a fresh tank, since this test paints into the shared save.
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
});

afterAll(async () => {
  try {
    // Leave no changed preferences or replaced tank for later tests.
    expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
    const { crash, main } = await logcat(logStart);
    await writeFile(`${OUT}/logcat.txt`, main);
    await writeFile(`${OUT}/logcat-crash.txt`, crash);
  } finally {
    await restoreTimeZone?.();
  }
});

test("the Activity draws, pours with touch and saves on Back", async ({ device }) => {
  const launch = () => shell(
    "am", "start", "-W", "-a", "android.intent.action.MAIN",
    "-c", "android.intent.category.LAUNCHER", "-n", ACTIVITY,
  );
  const localStart = Date.now();
  expect(await launch()).toContain("Status: ok");
  const { width, height, minute } = await waitForFirstFrame("App", logStart, 120_000);
  expect(expectedLocalMinutes(offsetHours, localStart)).toContain(minute);

  try {
    await expect
      .poll(
        async () => {
          const res = await device.takeScreenshot();
          if (!res.success) throw new Error(`screenshot failed: ${res.errorMessage}`);
          await writeFile(`${OUT}/activity.png`, res.data);
          const { water, sand } = tankShares(decodePng(res.data));
          return water >= 0.5 && sand >= 0.1 ? "drawn" : `water ${water.toFixed(3)}, sand ${sand.toFixed(3)}`;
        },
        { timeout: 15_000, intervals: [500] },
      )
      .toBe("drawn");
  } catch (error) {
    // The first-frame log means the present call returned. Record which
    // buffers SurfaceFlinger actually latched before force-stopping the app.
    await Promise.allSettled([
      shell("dumpsys", "-t", "5", "SurfaceFlinger").then((dump) =>
        writeFile(`${OUT}/surfaceflinger.txt`, dump),
      ),
      adb("logcat", "-b", "events", "-d", "-T", logStart, "-v", "threadtime").then((events) =>
        writeFile(`${OUT}/events.txt`, events),
      ),
    ]);
    throw error;
  }

  const pid = await shell("pidof", PACKAGE);
  const backgrounded = await logcatTime();
  await key("HOME");
  await waitForLog(backgrounded, / I DeskTank\s*: host: Stopped/, 15_000, "Activity stop after HOME");
  // Change the clock while the same process is idle, staying in full daylight.
  const resumeOffset = offsetHours === 1 ? 2 : offsetHours - 1;
  await setTimeZoneOffset(resumeOffset);
  const resumed = await logcatTime();
  const resumeStart = Date.now();
  expect(await launch()).toContain("Status: ok");
  const resumedFrame = await waitForFirstFrame("App", resumed, 30_000);
  expect(await shell("pidof", PACKAGE)).toBe(pid);
  expect(expectedLocalMinutes(resumeOffset, resumeStart)).toContain(resumedFrame.minute);
  // A retained surface can present before the launcher transition accepts touch.
  await device.waitForIdle();

  // Use the surface size for input, since screencap can be at panel resolution.
  const x = (fraction: number) => String(Math.round(width * fraction));
  const y = String(Math.round(height * 0.38));
  if (!(await isTelevision())) {
    // A phone starts with no tool in hand: a swipe across the tank does nothing to it.
    await shell("input", "touchscreen", "swipe", x(0.35), y, x(0.65), y, "350");
    await new Promise((resolve) => setTimeout(resolve, 1500));
    expect((await logcat(logStart)).main).not.toMatch(/ I DeskTank\s*: touch: (?:poured|scooped)/);
    // Take the first substrate from the Build tab to pour with.
    const palette = await openPalette(device, false);
    const picked = await logcatTime();
    await tapAt(paletteSlot(palette, "tabs", 1));
    await tapAt(paletteSlot(await nextLayout(picked), "items", 0));
    await expect.poll(async () => (await logcat(picked)).main, { timeout: 15_000 })
      .toMatch(/ I DeskTank\s*: palette: selected \w+ \(material\)/);
    await expect(device.getByDescription("Tank menu")).toBeVisible();
  }
  await shell("input", "touchscreen", "swipe", x(0.35), y, x(0.65), y, "350");
  await expect
    .poll(async () => (await logcat(logStart)).main, { timeout: 10_000 })
    .toMatch(/ I DeskTank\s*: touch: poured [1-9]\d* cells/);

  await shell("input", "keyevent", "BACK");
  await expect
    .poll(
      async () => {
        const { main } = await logcat(logStart);
        const stroke = main.lastIndexOf("touch: poured ");
        return stroke === -1 ? "" : main.slice(stroke);
      },
      { timeout: 15_000 },
    )
    .toMatch(/ I DeskTank\s*: (?:host stopped|active surface destroyed): .*\.dtank/);
  expect(await recordedFatals(logStart)).toEqual([]);
});

const isTelevision = async () =>
  (await shell("pm", "list", "features")).split("\n").includes("feature:android.software.leanback");

// The tank-tools palette is drawn by Rust, so there are no views to find: the
// menu button opens it (OK or Menu on a TV), the host logs where its slots
// are after each change, and a selection logs `palette: selected <name>`.
async function openPalette(device: Device, television: boolean, remoteKey = "DPAD_CENTER") {
  const button = device.getByDescription("Tank menu");
  const since = await logcatTime();
  if (television) await key(remoteKey);
  else await button.tap();
  const layout = await nextLayout(since);
  await expect(button).not.toBeVisible();
  return layout;
}

async function nextLayout(since: string): Promise<PaletteLayout> {
  let layout: PaletteLayout | undefined;
  await expect.poll(async () => {
    layout = lastPaletteLayout((await logcat(since)).main);
    return layout !== undefined;
  }, { timeout: 15_000 }).toBe(true);
  if (layout === undefined) throw new Error("no palette layout logged");
  return layout;
}

const tapAt = ({ x, y }: { x: number; y: number }) => shell("input", "tap", String(x), String(y));

const selectedLog = (name: string) => new RegExp(` I DeskTank\\s*: palette: selected ${name} `);

test("the palette picks a tool by touch or remote and a tap outside closes it without painting", async ({ device }) => {
  const television = await isTelevision();
  // A new install, so the default tool is in hand whatever an earlier test picked.
  await shell("am", "force-stop", PACKAGE);
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  const surface = await waitForFirstFrame("App", started, 120_000);
  const button = device.getByDescription("Tank menu");

  // It opens on the selection: a TV's sand tab (with sub-tabs) and its item, or
  // a phone's hand ("No tool") on the Tools tab (no sub-tabs).
  let layout = await openPalette(device, television);
  if (television) expect(layout.subs).toBeGreaterThan(0);
  else expect([layout.subs, layout.items]).toEqual([0, 6]);
  expect(layout.tabs).toBeGreaterThan(5);
  // Slots are about 44 dp: the smallest scale that reaches it, or smaller
  // only where the next scale up would not fit the surface.
  const slotDp = (layout.scale * layout.slot) / layout.density;
  expect(slotDp).toBeLessThanOrEqual(44 + layout.slot / layout.density);
  const larger = paletteSize(layout, layout.scale + 1);
  const margin = 4 * (layout.scale + 1);
  if (larger.width + margin <= surface.width && larger.height + margin <= surface.height) {
    expect(slotDp).toBeGreaterThanOrEqual(44);
  }
  const picked = await logcatTime();
  if (television) {
    // The focus starts on the selected item; up to the tabs, left to the
    // tools tab, OK opens it, down into it (on the hand, first), right to
    // the scoop and OK picks it.
    await key("DPAD_UP", "DPAD_UP", "DPAD_UP");
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    await writeFile(`${OUT}/palette-focus.png`, shot.data);
    await key(...Array<string>(12).fill("DPAD_LEFT"));
    await key("DPAD_CENTER");
    await nextLayout(picked);
    await key("DPAD_DOWN", "DPAD_RIGHT", "DPAD_CENTER");
  } else {
    await tapAt(paletteSlot(layout, "tabs", 0));
    layout = await nextLayout(picked);
    await tapAt(paletteSlot(layout, "items", 1));
  }
  await expect.poll(async () => (await logcat(picked)).main, { timeout: 15_000 })
    .toMatch(selectedLog("scoop"));
  // A tool is ready to use: the palette closes.
  await expect(button).toBeVisible();

  // Reopened, it is on the tools tab (no sub-tabs, the hand and five tools).
  layout = await openPalette(device, television, "MENU");
  expect([layout.subs, layout.items]).toEqual([0, 6]);
  const shot = await device.takeScreenshot();
  if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
  await writeFile(`${OUT}/palette-reopened.png`, shot.data);

  // Back, or a tap on the tank away from the palette, closes it. Neither
  // paints: no stroke is logged.
  const outside = await logcatTime();
  if (television) {
    await key("BACK");
  } else {
    await tapAt({ x: Math.round(surface.width / 2), y: Math.round(surface.height * 0.8) });
  }
  await expect(button).toBeVisible();
  await new Promise((resolve) => setTimeout(resolve, 1500));
  expect((await logcat(outside)).main).not.toMatch(/ I DeskTank\s*: touch: /);
  expect(await recordedFatals(logStart)).toEqual([]);
});

const BADGE = "Put the tool down";

test("the active tool shows beside the menu button, tapping it puts the tool down and the choice is saved", async ({ device }) => {
  const television = await isTelevision();
  // A new install: nothing is saved, so the platform's default tool is in hand.
  await shell("am", "force-stop", PACKAGE);
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  let started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  const surface = await waitForFirstFrame("App", started, 120_000);
  const badge = device.getByDescription(BADGE);
  const screenshot = async (name: string) => {
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    await writeFile(`${OUT}/${name}.png`, shot.data);
  };

  if (television) {
    // A TV keeps pouring sand, which its badge shows.
    await expect(badge).toBeVisible({ timeout: SLOW });
    await screenshot("badge-tv");
    expect(await readPrefs()).not.toContain('name="tool"');
    return;
  }

  // A phone has no tool in hand: the plain menu icon, and a tap does nothing.
  await expect(device.getByDescription("Tank menu")).toBeVisible();
  await expect(badge).not.toBeVisible();
  await tapAt({ x: Math.round(surface.width / 2), y: Math.round(surface.height * 0.4) });
  await new Promise((resolve) => setTimeout(resolve, 1500));
  expect((await logcat(started)).main).not.toMatch(/ I DeskTank\s*: touch: (?:poured|scooped)/);
  expect(await readPrefs()).not.toContain('name="tool"');

  // Pick the scoop and leave the app at once, before the main thread can draw the
  // badge: the choice must be saved without the Activity still being resumed.
  const layout = await openPalette(device, false);
  const picked = await logcatTime();
  await tapAt(paletteSlot(layout, "tabs", 0));
  await tapAt(paletteSlot(await nextLayout(picked), "items", 1));
  await key("HOME");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<string name="tool">tool:scoop</string>');
  expect((await logcat(picked)).main).toMatch(selectedLog("scoop"));

  // It is in hand after the app restarts, and its face shows beside the menu button.
  await shell("am", "force-stop", PACKAGE);
  started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForFirstFrame("App", started, 120_000);
  await expect(badge).toBeVisible({ timeout: SLOW });
  await screenshot("badge-scoop");

  // A tap on the badge puts it down: the plain menu icon returns, a tap on the tank
  // does nothing and the hand is saved.
  await badge.tap();
  await expect(badge).not.toBeVisible({ timeout: SLOW });
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<string name="tool">tool:hand</string>');
  await screenshot("badge-put-down");
  const idle = await logcatTime();
  await tapAt({ x: Math.round(surface.width / 2), y: Math.round(surface.height * 0.4) });
  await new Promise((resolve) => setTimeout(resolve, 1500));
  expect((await logcat(idle)).main).not.toMatch(/ I DeskTank\s*: touch: (?:poured|scooped)/);
  expect(await recordedFatals(logStart)).toEqual([]);
});

const radiusLog = (radius: number | string) =>
  new RegExp(` I DeskTank\\s*: brush: radius (${radius})$`, "gm");
const radiusPref = (radius: number | string) => new RegExp(`<int name="brush_radius" value="(${radius})" />`);

test("the palette's size row sizes the brush and the size is saved", async ({ device }) => {
  const television = await isTelevision();
  // A new install: the brush has its default radius (3) and nothing is saved.
  await shell("am", "force-stop", PACKAGE);
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  let started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForFirstFrame("App", started, 120_000);
  expect(await readPrefs()).not.toContain('name="brush_radius"');

  // The size row (smaller, current size, larger) sits under the items of a
  // painting tool. A TV pours sand; a phone has no tool in hand, so pick the
  // scoop first (the Tools tab's second item).
  let layout = await openPalette(device, television);
  if (!television) {
    expect(layout.size).toBe(false);
    const picked = await logcatTime();
    await tapAt(paletteSlot(layout, "tabs", 0));
    await tapAt(paletteSlot(await nextLayout(picked), "items", 1));
    await expect(device.getByDescription("Tank menu")).toBeVisible();
    layout = await openPalette(device, false, "MENU");
  }
  expect(layout.size).toBe(true);
  const shot = await device.takeScreenshot();
  if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
  await writeFile(`${OUT}/palette-size-row.png`, shot.data);

  // A remote's focus: down from the items onto the size row, then to its last
  // slot. Steps then move it along the row.
  const [smaller, current, larger] = [0, 1, 2];
  let focus = larger;
  if (television) {
    await key("DPAD_DOWN", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT");
  }
  // Presses a size slot and waits for the brush radius it logs and saves.
  const step = async (slot: number, radius: number) => {
    const since = await logcatTime();
    if (television) {
      const move = slot > focus ? "DPAD_RIGHT" : "DPAD_LEFT";
      await key(...Array<string>(Math.abs(slot - focus)).fill(move), "DPAD_CENTER");
      focus = slot;
    } else {
      await tapAt(paletteSlot(layout, "size", slot));
    }
    await expect.poll(async () => (await logcat(since)).main, { timeout: SLOW }).toMatch(radiusLog(radius));
    await expect.poll(() => readPrefs(), { timeout: SLOW }).toMatch(radiusPref(radius));
  };
  // The ladder is 0 1 2 3 4 6 8 12 16 24: Larger takes 3 to 4, Smaller back
  // down to 2, the middle slot resets to 3, then Larger goes on to 6.
  await step(larger, 4);
  await step(smaller, 3);
  await step(smaller, 2);
  await step(current, 3);
  await step(larger, 4);
  await step(larger, 6);
  expect(await recordedFatals(logStart)).toEqual([]);

  // The saved size is used after a restart: Larger from 6 goes on to 8, not
  // from the default 3 to 4.
  await shell("am", "force-stop", PACKAGE);
  started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  const surface = await waitForFirstFrame("App", started, 120_000);
  layout = await openPalette(device, television, "MENU");
  expect(layout.size).toBe(true);
  focus = larger;
  if (television) await key("DPAD_DOWN", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT");
  await step(larger, 8);
  await key("BACK");

  // A single finger still strokes (a scoop erases only what is there, so any count). (The two-finger pinch is
  // covered by the unit tests: Tapsmith's pinch is not a real two-pointer
  // gesture on the emulator, so it can't drive it.)
  if (!television) {
    await expect(device.getByDescription("Tank menu")).toBeVisible();
    const swiped = await logcatTime();
    const y = String(Math.round(surface.height * 0.4));
    const x = (fraction: number) => String(Math.round(surface.width * fraction));
    await shell("input", "touchscreen", "swipe", x(0.35), y, x(0.65), y, "350");
    await expect.poll(async () => (await logcat(swiped)).main, { timeout: SLOW })
      .toMatch(/ I DeskTank\s*: touch: (?:poured|scooped) \d+ cells/);
  }
  expect(await recordedFatals(logStart)).toEqual([]);
});

test("Settings opens from the palette's gear slot and its toggles persist", async ({ device }) => {
  const television = await isTelevision();
  // A fresh start, so there is a first frame to wait for.
  await shell("am", "force-stop", PACKAGE);
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForFirstFrame("App", started, 30_000);
  const layout = await openPalette(device, television, "MENU");
  let gear: string;
  if (television) {
    // Up to the tabs, right to the end of the row: the gear.
    await key("DPAD_UP", "DPAD_UP", "DPAD_UP");
    await key(...Array<string>(layout.tabs + 2).fill("DPAD_RIGHT"));
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    await writeFile(`${OUT}/palette-gear-focus.png`, shot.data);
    gear = await logcatTime();
    await key("DPAD_CENTER");
  } else {
    gear = await logcatTime();
    await tapAt(paletteSlot(layout, "tabs", layout.tabs));
  }
  await waitForLog(gear, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const initial = await captureSettings(device, "settings", ({ focusY }) => focusY !== undefined);
  const moved = await logcatTime();
  await key("DPAD_DOWN"); // UI size
  if (!television) await key("DPAD_DOWN"); // Orientation is available on phones.
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_DOWN"); // New tank, Rendering backend, Easy mode
  await waitForLog(moved, settingsLine("focus easy_mode"), SLOW, "the focus on Easy mode");
  const focused = await captureSettings(device, "settings-easy-focus", ({ focusY }) =>
    focusY !== undefined && initial.focusY !== undefined && focusY > initial.focusY,
  );
  if (television) {
    await key("DPAD_CENTER");
  } else {
    if (focused.focusY === undefined) throw new Error("no focused Easy mode row");
    // Our screenshot supplies the row, and the surface size supplies the input coordinates.
    const surface = await waitForFirstFrame("App", started, 15_000);
    await shell("input", "tap", String(Math.floor(surface.width / 2)),
      String(Math.floor(focused.focusY * surface.height / focused.imageHeight)));
  }
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="easy_mode" value="true"');

  if (television) await key("BACK");
  else await shell("input", "tap", "10", "10");
  await expect(device.getByDescription("Tank menu")).toBeVisible({ timeout: SLOW });
  await shell("am", "force-stop", PACKAGE);
  const reopened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  await waitForLog(reopened, settingsLine("focus scale"), SLOW, "the settings window reopened on Scale");
  await captureSettings(device, "settings-reopened");
  expect(await readPrefs()).toContain('<boolean name="easy_mode" value="true"');
  await key("DPAD_DOWN"); // UI size
  if (!television) await key("DPAD_DOWN");
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_DOWN", "ENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="easy_mode" value="false"');

  // Skip Simulation. Lighting starts on Solar sweep, so one press moves it to Fixed.
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<string name="lighting">fixed</string>');
  await key("DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="oled" value="true"');
  await key("DPAD_DOWN", "DPAD_CENTER", "DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs("dream"), { timeout: SLOW }).toContain('<boolean name="tour" value="false"');
  await expect.poll(() => readPrefs("dream"), { timeout: SLOW }).toContain('<boolean name="tour_card" value="true"');
  await key("DPAD_UP", "DPAD_UP", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="oled" value="false"');
  expect(await recordedFatals(logStart)).toEqual([]);
});

test("Simulation steps between Simple and Full with the D-pad and touch", async ({ device }) => {
  const television = await isTelevision();
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const opened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  const surface = await waitForFirstFrame("App", opened, SLOW);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const initial = television
    ? undefined
    : await captureSettings(device, "simulation-start", ({ focusY }) => focusY !== undefined);

  await key("DPAD_DOWN"); // UI size
  if (!television) await key("DPAD_DOWN"); // Orientation
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_DOWN", "DPAD_DOWN"); // New tank, backend, Easy mode, Simulation
  await waitForLog(opened, settingsLine("focus ecosystem_mode"), SLOW, "the focus on Simulation");
  const modeIs = async (mode: "simple" | "full") => {
    await expect.poll(() => readPrefs(), { timeout: SLOW })
      .toContain(`<string name="ecosystem_mode">${mode}</string>`);
  };

  await key("DPAD_RIGHT");
  await modeIs("full");
  await key("DPAD_LEFT");
  await modeIs("simple");

  if (initial !== undefined) {
    const focused = await captureSettings(device, "simulation-focus", ({ focusY }) =>
      focusY !== undefined && initial.focusY !== undefined && focusY > initial.focusY,
    );
    if (focused.focusY === undefined) throw new Error("no focused Simulation row");
    await tapAt({
      x: Math.floor(surface.width / 2),
      y: Math.floor(focused.focusY * surface.height / focused.imageHeight),
    });
    await modeIs("full");
  }
  expect(await recordedFatals(opened)).toEqual([]);
});

test("Debug settings cycle the field overlay and save both overlays", async ({ device }) => {
  const television = await isTelevision();
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const open = async () => {
    const since = await logcatTime();
    expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
      .toContain("Status: ok");
    await waitForLog(since, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
    return since;
  };
  const opened = await open();
  const initial = await captureSettings(device, "debug-settings-start", ({ focusY }) => focusY !== undefined);

  // Up wraps from Scale to the last interactive row.
  const ruler = await logcatTime();
  await key("DPAD_UP");
  await waitForLog(ruler, settingsLine("focus ruler"), SLOW, "the focus on Ruler overlay");
  if (television) {
    await key("DPAD_CENTER");
  } else {
    const focused = await captureSettings(device, "debug-settings-ruler", ({ focusY }) =>
      focusY !== undefined && initial.focusY !== undefined && focusY > initial.focusY,
    );
    if (focused.focusY === undefined) throw new Error("no focused Ruler overlay row");
    const surface = await waitForFirstFrame("App", opened, SLOW);
    await tapAt({
      x: Math.floor(surface.width / 2),
      y: Math.floor(focused.focusY * surface.height / focused.imageHeight),
    });
  }
  const rulerOn = '<boolean name="ruler" value="true"';
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain(rulerOn);

  const field = await logcatTime();
  await key("DPAD_UP");
  await waitForLog(field, settingsLine("focus field_overlay"), SLOW, "the focus on Field overlay");
  // From the default Off, Left wraps to Water flow and Right wraps back to Off.
  const savedField = (name: string) => `<string name="field_overlay">${name}</string>`;
  await key("DPAD_LEFT");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain(savedField("flow"));
  for (const name of ["", "nutrient", "co2", "light"]) {
    await key("DPAD_RIGHT");
    await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain(savedField(name));
  }
  expect(await readPrefs()).not.toMatch(/name="pending_(?:scale|preset)"/);

  await shell("am", "force-stop", PACKAGE);
  await open();
  const prefs = await readPrefs();
  expect(prefs).toContain(savedField("light"));
  expect(prefs).toContain(rulerOn);
  expect(await recordedFatals(opened)).toEqual([]);
});

test("Dream settings opens over the tank and saves scale and backend for the next start", async ({ device }) => {
  const television = await isTelevision();
  const launchSettings = async () => {
    expect(await shell("am", "start", "-W", "-n", SETTINGS_ACTIVITY)).toContain("Status: ok");
  };
  await shell("am", "force-stop", PACKAGE);
  const opened = await logcatTime();
  await launchSettings();
  await waitForFirstFrame("App", opened, 30_000);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const list = await captureSettings(device, "settings-from-dream");
  const isConfirm = (window: SettingsWindow) => windowHeight(window) < windowHeight(list);
  const isList = (window: SettingsWindow) => windowHeight(window) === windowHeight(list);

  await key("DPAD_LEFT");
  await captureSettings(device, "scale-confirm", isConfirm);
  await key("BACK");
  await captureSettings(device, "scale-canceled", isList);
  expect(await readPrefs()).not.toContain("pending_scale");

  const chooseSix = async () => {
    await key("DPAD_LEFT");
    await captureSettings(device, "scale-confirm", isConfirm);
    await key("DPAD_LEFT", "DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
    await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="pending_scale" value="6"');
  };
  await chooseSix();

  // Selecting the applied scale drops a queued replacement.
  await key("DPAD_RIGHT");
  await captureSettings(device, "scale-confirm-8", isConfirm);
  await key("DPAD_RIGHT");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).not.toContain("pending_scale");

  await chooseSix();
  await key("DPAD_DOWN"); // UI size
  if (!television) await key("DPAD_DOWN");
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_RIGHT");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<string name="backend">vulkan</string>');

  await shell("am", "force-stop", PACKAGE);
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForFirstFrame("App", started, 30_000);
  const lines = (await logcat(started)).main.split("\n");
  expect(lines.find((line) => line.includes("first frame") && line.includes("host App")))
    .toMatch(/first frame \d+x\d+ \S+ at 6x,/);
  expect(lines.find((line) => line.includes("adapter: backend=")))
    .toContain('preference=Some("vulkan")');
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="scale" value="6"');
  expect(await readPrefs()).not.toContain("pending_scale");

  // The Dream's trampoline pauses the running tank and resumes it with the
  // window. The host applies the pause after the frame it is drawing, saves
  // the tank, and redraws it all, so on a slow emulator the window is a few
  // frames away; the log says when the host has it.
  const warm = await logcatTime();
  await launchSettings();
  await waitForLog(warm, settingsLine("focus scale"), SLOW, "the settings window opened over the running tank");
  await captureSettings(device, "settings-from-dream-warm");
  // Home closes the window in the host, and the Activity reopens it on return.
  const home = await logcatTime();
  await key("HOME");
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForLog(
    home,
    inOrder(settingsLine("close"), settingsLine("open")),
    SLOW,
    "the settings window closed by Home and reopened on return",
  );
  await captureSettings(device, "settings-resumed");
  expect(await recordedFatals(opened)).toEqual([]);
});

test("confirming an in-app scale change replaces the tank while the Activity stays resumed", async ({ device }) => {
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const opened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  await waitForFirstFrame("App", opened, 30_000);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const list = await captureSettings(device, "scale-live-settings");
  const isConfirm = (window: SettingsWindow) => windowHeight(window) < windowHeight(list);
  const isList = (window: SettingsWindow) => windowHeight(window) === windowHeight(list);

  await key("DPAD_LEFT");
  await captureSettings(device, "scale-live-confirm", isConfirm);
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
  await captureSettings(device, "scale-live-canceled", isList);
  expect(await readPrefs()).not.toMatch(/name="(?:pending_(?:scale|preset)|scale)"/);

  await key("DPAD_LEFT");
  await captureSettings(device, "scale-live-confirm", isConfirm);
  const confirmed = await logcatTime();
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="scale" value="8"');
  expect(await readPrefs()).not.toContain("pending_scale");
  await waitForLog(confirmed, / I DeskTank\s*: new tank: .*\/main-\d+\.dtank/,
    SLOW, "the replacement tank saved");
  expect(await shell("run-as", PACKAGE, "find", "files/tanks", "-name", "*.dtank"))
    .toMatch(/before-scale-change-\d+\.dtank/);
  expect((await logcat(confirmed)).main).not.toMatch(/ I DeskTank\s*: host: Stopped/);
  await key("BACK");
  await expect(device.getByDescription("Tank menu")).toBeVisible({ timeout: SLOW });
  await expect.poll(async () => {
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    const image = decodePng(shot.data);
    const { water, sand } = tankShares(image);
    return settingsWindow(image) === undefined && water >= 0.5 && sand >= 0.1;
  }, { timeout: SLOW }).toBe(true);
  expect(await recordedFatals(opened)).toEqual([]);
});

test("Settings UI size steps the HUD at once with no confirmation and is saved", async ({ device }) => {
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const opened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  await waitForFirstFrame("App", opened, 30_000);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const list = await captureSettings(device, "ui-size-settings");
  const isList = (window: SettingsWindow) => windowHeight(window) === windowHeight(list);
  expect(await readPrefs()).not.toContain("ui_size");

  // The row sits under Scale and a step applies straight away: the list stays
  // (no "Start a new tank?" view) and the choice is saved.
  const focused = await logcatTime();
  await key("DPAD_DOWN");
  await waitForLog(focused, settingsLine("focus ui_size"), SLOW, "the focus on UI size");
  await key("DPAD_RIGHT");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="ui_size" value="2"');
  await captureSettings(device, "ui-size-large", isList);
  expect(await readPrefs()).not.toMatch(/name="pending_(?:scale|preset)"/);

  // Left twice reaches Small; once back is the usual size again.
  await key("DPAD_LEFT", "DPAD_LEFT");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="ui_size" value="0"');
  await key("DPAD_RIGHT");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="ui_size" value="1"');
  expect(await recordedFatals(opened)).toEqual([]);
});

test("phone Settings confirms tank rotation and restores the saved orientation", async ({ device }) => {
  test.skip(await isTelevision(), "Orientation is available on phones");
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const launch = async (since: string) => {
    expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
      .toContain("Status: ok");
    await waitForLog(since, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
    return waitForFirstFrame("App", since, 30_000);
  };
  const opened = await logcatTime();
  const wide = await launch(opened);
  expect(wide.width).toBeGreaterThan(wide.height);
  const list = await captureSettings(device, "orientation-landscape");
  const isConfirm = (window: SettingsWindow) => windowHeight(window) < windowHeight(list);
  const isList = (window: SettingsWindow) => windowHeight(window) === windowHeight(list);
  const focused = await logcatTime();
  await key("DPAD_DOWN", "DPAD_DOWN"); // UI size, Orientation
  await waitForLog(focused, settingsLine("focus orientation"), SLOW, "the focus on Orientation");

  const canceled = await logcatTime();
  await key("DPAD_RIGHT");
  await captureSettings(device, "orientation-confirm", isConfirm);
  await key("BACK");
  await captureSettings(device, "orientation-canceled", isList);
  expect((await logcat(canceled)).main).not.toMatch(/tank backup: .*before-shape-change/);

  // Back reopens the settings list on Scale.
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_RIGHT");
  await captureSettings(device, "orientation-confirm", isConfirm);
  const portrait = await logcatTime();
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
  const tallFrame = await waitForFirstFrame("App", portrait, 30_000);
  expect(tallFrame.height).toBeGreaterThan(tallFrame.width);
  expect(await shell("run-as", PACKAGE, "find", "files/tanks", "-name", "*.dtank"))
    .toMatch(/before-shape-change-\d+\.dtank/);

  await shell("am", "force-stop", PACKAGE);
  const restarted = await logcatTime();
  const restored = await launch(restarted);
  expect(restored.height).toBeGreaterThan(restored.width);
  const portraitList = await captureSettings(device, "orientation-portrait");
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_LEFT");
  await captureSettings(device, "orientation-confirm-wide",
    (window) => windowHeight(window) < windowHeight(portraitList));
  const landscape = await logcatTime();
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
  const wideFrame = await waitForFirstFrame("App", landscape, 30_000);
  expect(wideFrame.width).toBeGreaterThan(wideFrame.height);
  expect(await recordedFatals(opened)).toEqual([]);
});

// The New tank picker tests below wait on the host's log, not on screenshots:
// a CI TV emulator draws a frame every 3 to 4 s and shows it later still, so
// each screenshot poll costs tens of seconds. Phones need one capture per row
// they tap, since a touch has to find the row; a D-pad needs none.
interface Picker {
  television: boolean;
  opened: string;
  tapRow: (window: SettingsWindow) => Promise<void>;
  confirmRow: () => Promise<SettingsWindow>;
  cycle: () => Promise<void>;
}

async function openNewTankPicker(device: Device): Promise<Picker> {
  const television = await isTelevision();
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const opened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  const surface = await waitForFirstFrame("App", opened, 30_000);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const list = television
    ? undefined
    : await captureSettings(device, "preset-settings-list", ({ focusY }) => focusY !== undefined);
  const tapRow = async (window: SettingsWindow) => {
    if (window.focusY === undefined) throw new Error("no focused row to tap");
    await shell(
      "input",
      "tap",
      String(Math.floor(surface.width / 2)),
      String(Math.floor(window.focusY * surface.height / window.imageHeight)),
    );
  };
  const confirmRow = () => captureSettings(device, "preset-picker", (window) =>
    list !== undefined && windowHeight(window) < windowHeight(list) && window.focusY !== undefined);

  const moved = await logcatTime();
  await key("DPAD_DOWN"); // UI size
  if (!television) await key("DPAD_DOWN");
  await key("DPAD_DOWN");
  await waitForLog(moved, settingsLine("focus new_tank"), SLOW, "the focus on New tank");
  if (television) {
    await key("DPAD_CENTER");
  } else {
    const entry = await captureSettings(device, "new-tank-entry", ({ focusY }) =>
      focusY !== undefined && list?.focusY !== undefined && focusY > list.focusY);
    await tapRow(entry);
  }
  await waitForLog(moved, settingsLine("focus preset"), SLOW, "the New tank picker opened on Preset");
  let presetRow: SettingsWindow | undefined;
  if (!television) presetRow = await confirmRow();
  // A touch or the D-pad moves the Preset row on by one.
  const cycle = async () => {
    if (television) await key("DPAD_RIGHT");
    else if (presetRow) await tapRow(presetRow);
  };
  return { television, opened, tapRow, confirmRow, cycle };
}

// Picks Nature in the open picker (it opens on Empty) and confirms, resolving
// with the generated tank's size once the host has saved it.
async function startNatureTank(device: Device, picker: Picker): Promise<string> {
  await picker.cycle();
  // Step through Iwagumi, Dutch, Artificial, Empty and back to Nature.
  await key("DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT");
  const startFocus = await logcatTime();
  await key("DPAD_DOWN");
  await waitForLog(startFocus, settingsLine("focus start"), SLOW, "the focus on Start new tank");
  const confirmed = await logcatTime();
  if (picker.television) {
    await key("DPAD_CENTER");
  } else {
    const startRow = await captureSettings(device, "preset-nature-start", ({ focusY }) => focusY !== undefined);
    await picker.tapRow(startRow);
  }
  await waitForLog(confirmed, / I DeskTank\s*: tank preset: nature \(\d+x\d+ cells\)/,
    SLOW, "the Nature preset generated");
  await waitForLog(confirmed, / I DeskTank\s*: new tank: .*\/main-\d+\.dtank/,
    SLOW, "the Nature preset saved");
  const match = / I DeskTank\s*: tank preset: nature \((\d+x\d+) cells\)/.exec((await logcat(confirmed)).main);
  expect(match).not.toBeNull();
  return match![1];
}

const hasPlants = (image: ReturnType<typeof decodePng>) => {
  let green = 0;
  let total = 0;
  for (let y = 0; y < image.height; y += 4) {
    for (let x = 0; x < image.width; x += 4) {
      const o = (y * image.width + x) * 4;
      const [r, g, b] = [image.rgba[o], image.rgba[o + 1], image.rgba[o + 2]];
      total++;
      if (g >= r + 15 && g >= b + 15) green++;
    }
  }
  return total > 0 && green / total > 0.002;
};

const showsNature = async (device: Device, file: string | undefined) => {
  const shot = await device.takeScreenshot();
  if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
  if (file) await writeFile(`${OUT}/${file}.png`, shot.data);
  const image = decodePng(shot.data);
  const { water, sand } = tankShares(image);
  return water >= 0.3 && sand < 0.05 && hasPlants(image)
    ? "nature"
    : `water ${water.toFixed(3)}, sand ${sand.toFixed(3)}, plants ${hasPlants(image)}`;
};

// Tapsmith runs a test body for the longest of 3x the action timeout and a
// describe's `test.use({ timeout })`, so the scope's value must exceed 180 s
// to matter. Each test stays well inside the default; this is headroom for the
// slowest CI runs.
test.describe("New tank with a preset", () => {
  test.use({ timeout: 300_000 });

  test("Settings New tank Back keeps the tank and takes no backup", async ({ device }) => {
    const picker = await openNewTankPicker(device);
    await picker.cycle();
    const canceled = await logcatTime();
    await key("BACK");
    // Back closes the picker, and Settings opens again on Scale.
    await waitForLog(canceled, settingsLine("open"), SLOW, "Settings reopened after Back");
    const { main } = await logcat(picker.opened);
    expect(main).not.toMatch(/tank backup: .*before-preset-change/);
    expect(main).not.toMatch(/tank preset:/);
    expect(await recordedFatals(picker.opened)).toEqual([]);
  });

  test("Settings New tank picks Nature at the current scale and shape", async ({ device }) => {
    const picker = await openNewTankPicker(device);
    await startNatureTank(device, picker);
    expect(await shell("run-as", PACKAGE, "find", "files/tanks", "-name", "*.dtank"))
      .toMatch(/before-preset-change-\d+\.dtank/);
    expect(await readPrefs()).not.toMatch(/name="(?:pending_(?:scale|preset)|scale)"/);

    await key("BACK");
    await expect(device.getByDescription("Tank menu")).toBeVisible({ timeout: SLOW });
    await expect.poll(() => showsNature(device, "preset-nature-tank"), { timeout: SLOW }).toBe("nature");
    expect(await recordedFatals(picker.opened)).toEqual([]);
  });

  test("a Nature tank from New tank persists on reopen", async ({ device }) => {
    const picker = await openNewTankPicker(device);
    const cells = await startNatureTank(device, picker);
    await key("BACK");
    await waitForLog(picker.opened, settingsLine("close"), SLOW, "Settings closed");

    // Reopening keeps the exact Nature grid and layout instead of a stocked sand tank.
    await shell("am", "force-stop", PACKAGE);
    const relaunched = await logcatTime();
    expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
    await waitForFirstFrame("App", relaunched, 30_000);
    await waitForLog(relaunched, new RegExp(` I DeskTank\\s*: loaded tank ${cells} cells`),
      SLOW, "the Nature tank reloaded at its original dimensions");
    await expect.poll(() => showsNature(device, undefined), { timeout: SLOW }).toBe("nature");
    expect(await recordedFatals(picker.opened)).toEqual([]);
  });

  // An empty tank draws no more frames once it shows, and a slow CI display
  // can lag the last frames behind it for good, so a screenshot is no proof
  // here: the host's log and the saved tank are.
  test("Settings New tank with Empty clears the tank at the current scale and shape", async ({ device }) => {
    const picker = await openNewTankPicker(device);
    const replaced = await logcatTime();
    await key("DPAD_DOWN");
    await waitForLog(replaced, settingsLine("focus start"), SLOW, "the focus on Start new tank");
    if (picker.television) {
      await key("DPAD_CENTER");
    } else {
      const startRow = await captureSettings(device, "preset-empty-start", ({ focusY }) => focusY !== undefined);
      await picker.tapRow(startRow);
    }
    await waitForLog(replaced, / I DeskTank\s*: tank preset: empty \(\d+x\d+ cells\)/,
      SLOW, "the Empty preset generated");
    await waitForLog(replaced, / I DeskTank\s*: new tank: .*\/main-\d+\.dtank/,
      SLOW, "the Empty tank saved");
    const { main } = await logcat(replaced);
    // A stocked tank saves at tens of KiB; nothing but water, a few (the
    // saved light field varies along each row with the side light, #647).
    const size = / I DeskTank\s*: new tank: .*\/main-\d+\.dtank \((\d+) KiB/.exec(main);
    expect(size).not.toBeNull();
    expect(Number(size![1])).toBeLessThan(12);
    expect(await shell("run-as", PACKAGE, "find", "files/tanks", "-name", "*.dtank"))
      .toMatch(/before-preset-change-\d+\.dtank/);

    await key("BACK");
    await waitForLog(replaced, settingsLine("close"), SLOW, "Settings closed");
    await expect(device.getByDescription("Tank menu")).toBeVisible({ timeout: SLOW });
    expect(await recordedFatals(picker.opened)).toEqual([]);
  });
});

test("Scale and Orientation confirmations can apply a preset in one replacement", async ({ device }) => {
  const television = await isTelevision();
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const opened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  await waitForFirstFrame("App", opened, 30_000);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
  const list = await captureSettings(device, "confirm-preset-list");
  const isConfirm = (window: SettingsWindow) => windowHeight(window) < windowHeight(list);

  // Change Scale to 8x and step Preset from Starter -> Empty -> Nature -> Iwagumi.
  await key("DPAD_LEFT");
  await captureSettings(device, "confirm-scale-iwagumi", isConfirm);
  const scalePreset = await logcatTime();
  await key("DPAD_DOWN");
  await waitForLog(scalePreset, settingsLine("focus preset"), SLOW, "Preset focus in Scale confirmation");
  await key("DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT");
  const scaleConfirm = await logcatTime();
  await key("DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<int name="scale" value="8"');
  await waitForLog(scaleConfirm, / I DeskTank\s*: tank preset: iwagumi \(\d+x\d+ cells\)/,
    SLOW, "Iwagumi applied with Scale");
  const scaleLog = (await logcat(scaleConfirm)).main;
  expect(scaleLog.match(/tank backup: .*before-scale-change/g)?.length).toBe(1);
  expect(scaleLog).not.toMatch(/tank backup: .*before-preset-change/);
  expect(scaleLog.match(/new tank: .*\/main-\d+\.dtank/g)?.length).toBe(1);

  if (!television) {
    // Change Orientation to Portrait and step Preset from Starter -> Empty -> Nature -> Iwagumi -> Dutch.
    const orientConfirm = await logcatTime();
    await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_RIGHT"); // UI size, Orientation
    await captureSettings(device, "confirm-orient-dutch", isConfirm);
    const orientPreset = await logcatTime();
    await key("DPAD_DOWN");
    await waitForLog(orientPreset, settingsLine("focus preset"), SLOW, "Preset focus in Orientation confirmation");
    await key("DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT");
    await key("DPAD_DOWN", "DPAD_CENTER");
    const tallFrame = await waitForFirstFrame("App", orientConfirm, 30_000);
    expect(tallFrame.height).toBeGreaterThan(tallFrame.width);
    const orientLog = (await logcat(orientConfirm)).main;
    expect(orientLog.match(/tank preset: dutch \(\d+x\d+ cells\)/g)?.length).toBe(1);
    expect(orientLog.match(/tank backup: .*before-shape-change/g)?.length).toBe(1);
    expect(orientLog.match(/new tank: .*\/main-\d+\.dtank/g)?.length).toBe(1);
  }
  expect(await recordedFatals(opened)).toEqual([]);
});
