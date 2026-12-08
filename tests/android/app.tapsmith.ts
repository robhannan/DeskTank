// A3 smoke tests for tank input, the tool menu and shared settings.
import { mkdir, writeFile } from "node:fs/promises";
import { afterAll, beforeAll, expect, test, type Device } from "tapsmith";
import {
  ACTIVITY,
  PACKAGE,
  SETTINGS_ACTIVITY,
  adb,
  decodePng,
  inOrder,
  logcat,
  lastPaletteLayout,
  logcatTime,
  paletteSlot,
  type PaletteLayout,
  readPrefs,
  recordedFatals,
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
  // Start with a fresh tank, since this test paints into the shared save.
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
});

afterAll(async () => {
  // Leave no changed preferences or replaced tank for later tests.
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const { crash, main } = await logcat(logStart);
  await writeFile(`${OUT}/logcat.txt`, main);
  await writeFile(`${OUT}/logcat-crash.txt`, crash);
});

test("the Activity draws, pours with touch and saves on Back", async ({ device }) => {
  const start = await shell(
    "am", "start", "-W", "-a", "android.intent.action.MAIN",
    "-c", "android.intent.category.LAUNCHER", "-n", ACTIVITY,
  );
  expect(start).toContain("Status: ok");
  const { width, height } = await waitForFirstFrame("App", logStart, 120_000);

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

  // Use the surface size for input, since screencap can be at panel resolution.
  const x = (fraction: number) => String(Math.round(width * fraction));
  const y = String(Math.round(height * 0.38));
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
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  const surface = await waitForFirstFrame("App", started, 30_000);
  const button = device.getByDescription("Tank menu");

  // It opens on the selection: the sand tab (with sub-tabs) and its item.
  let layout = await openPalette(device, television);
  expect(layout.subs).toBeGreaterThan(0);
  expect(layout.tabs).toBeGreaterThan(5);
  expect(layout.scale).toBeGreaterThanOrEqual(television ? 4 : 8);
  const picked = await logcatTime();
  if (television) {
    // The focus starts on the selected item; up to the tabs, left to the
    // tools tab, OK opens it, down into it, OK picks the scoop.
    await key("DPAD_UP", "DPAD_UP", "DPAD_UP");
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    await writeFile(`${OUT}/palette-focus.png`, shot.data);
    await key(...Array<string>(12).fill("DPAD_LEFT"));
    await key("DPAD_CENTER");
    await nextLayout(picked);
    await key("DPAD_DOWN", "DPAD_CENTER");
  } else {
    await tapAt(paletteSlot(layout, "tabs", 0));
    layout = await nextLayout(picked);
    await tapAt(paletteSlot(layout, "items", 0));
  }
  await expect.poll(async () => (await logcat(picked)).main, { timeout: 15_000 })
    .toMatch(selectedLog("scoop"));
  // A tool is ready to use: the palette closes.
  await expect(button).toBeVisible();

  // Reopened, it is on the tools tab (no sub-tabs, five tools).
  layout = await openPalette(device, television, "MENU");
  expect([layout.subs, layout.items]).toEqual([0, 5]);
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
  if (!television) await key("DPAD_DOWN");
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_DOWN", "ENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="easy_mode" value="false"');

  await key("DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="oled" value="true"');
  await key("DPAD_DOWN", "DPAD_CENTER", "DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs("dream"), { timeout: SLOW }).toContain('<boolean name="tour" value="false"');
  await expect.poll(() => readPrefs("dream"), { timeout: SLOW }).toContain('<boolean name="tour_card" value="true"');
  await key("DPAD_UP", "DPAD_UP", "DPAD_CENTER");
  await expect.poll(() => readPrefs(), { timeout: SLOW }).toContain('<boolean name="oled" value="false"');
  expect(await recordedFatals(logStart)).toEqual([]);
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
  await key("DPAD_DOWN");
  await waitForLog(focused, settingsLine("focus orientation"), SLOW, "the focus on Orientation");

  const canceled = await logcatTime();
  await key("DPAD_RIGHT");
  await captureSettings(device, "orientation-confirm", isConfirm);
  await key("BACK");
  await captureSettings(device, "orientation-canceled", isList);
  expect((await logcat(canceled)).main).not.toMatch(/tank backup: .*before-shape-change/);

  // Back reopens the settings list on Scale.
  await key("DPAD_DOWN", "DPAD_RIGHT");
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
  await key("DPAD_DOWN", "DPAD_LEFT");
  await captureSettings(device, "orientation-confirm-wide",
    (window) => windowHeight(window) < windowHeight(portraitList));
  const landscape = await logcatTime();
  await key("DPAD_DOWN", "DPAD_DOWN", "DPAD_CENTER");
  const wideFrame = await waitForFirstFrame("App", landscape, 30_000);
  expect(wideFrame.width).toBeGreaterThan(wideFrame.height);
  expect(await recordedFatals(opened)).toEqual([]);
});

// Two app starts and several confirm screens take over 3 min on the CI TV
// emulator (~3 s a frame), so this test gets twice the default budget.
test.describe("New tank with a preset", () => {
  test.use({ timeout: 120_000 });

  test("Settings New tank picks a preset at the current scale and shape and persists on reopen", async ({ device }) => {
    const television = await isTelevision();
    expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
    const opened = await logcatTime();
    expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
      .toContain("Status: ok");
    const surface = await waitForFirstFrame("App", opened, 30_000);
    await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");
    const list = await captureSettings(device, "preset-settings-list", ({ focusY }) => focusY !== undefined);
    const isConfirm = (window: SettingsWindow) => windowHeight(window) < windowHeight(list);
    const isList = (window: SettingsWindow) => windowHeight(window) === windowHeight(list);

    const tapRow = async (window: SettingsWindow) => {
      if (window.focusY === undefined) throw new Error("no focused row to tap");
      await shell(
        "input",
        "tap",
        String(Math.floor(surface.width / 2)),
        String(Math.floor(window.focusY * surface.height / window.imageHeight)),
      );
    };

    const focusNewTank = async () => {
      const moved = await logcatTime();
      if (!television) await key("DPAD_DOWN");
      await key("DPAD_DOWN");
      await waitForLog(moved, settingsLine("focus new_tank"), SLOW, "the focus on New tank");
      return captureSettings(
        device,
        "new-tank-entry",
        ({ focusY }) => focusY !== undefined && list.focusY !== undefined && focusY > list.focusY,
      );
    };

    const entryRow = await focusNewTank();
    const canceled = await logcatTime();
    if (television) await key("DPAD_CENTER");
    else await tapRow(entryRow);
    await waitForLog(canceled, settingsLine("focus preset"), SLOW, "the New tank picker opened on Preset");
    await captureSettings(device, "preset-empty-confirm", isConfirm);

    // Cycling to Nature and pressing Back preserves the existing tank with no backup.
    await key("DPAD_RIGHT");
    await captureSettings(device, "preset-nature-confirm", isConfirm);
    await key("BACK");
    await captureSettings(device, "preset-canceled", isList);
    expect((await logcat(canceled)).main).not.toMatch(/tank backup: .*before-preset-change/);
    expect((await logcat(canceled)).main).not.toMatch(/tank preset:/);

    // Reopen New tank, pick Nature (touch tap on phones, D-pad on TV) and confirm.
    const entryAgain = await focusNewTank();
    const reopened = await logcatTime();
    if (television) await key("DPAD_CENTER");
    else await tapRow(entryAgain);
    await waitForLog(reopened, settingsLine("focus preset"), SLOW, "the New tank picker reopened on Preset");
    const presetRow = await captureSettings(device, "preset-reopened-empty", (window) =>
      isConfirm(window) && window.focusY !== undefined,
    );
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

    if (television) await key("DPAD_RIGHT");
    else await tapRow(presetRow);
    // Step through Iwagumi, Dutch, Artificial, Empty and back to Nature.
    await key("DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT", "DPAD_RIGHT");
    const startFocus = await logcatTime();
    await key("DPAD_DOWN");
    await waitForLog(startFocus, settingsLine("focus start"), SLOW, "the focus on Start new tank");
    const startRow = await captureSettings(device, "preset-nature-start", ({ focusY }) =>
      focusY !== undefined && presetRow.focusY !== undefined && focusY > presetRow.focusY,
    );

    const confirmed = await logcatTime();
    if (television) await key("DPAD_CENTER");
    else await tapRow(startRow);
    await waitForLog(confirmed, / I DeskTank\s*: tank preset: nature \(\d+x\d+ cells\)/,
      SLOW, "the Nature preset generated");
    await waitForLog(confirmed, / I DeskTank\s*: new tank: .*\/main-\d+\.dtank/,
      SLOW, "the Nature preset saved");
    const presetMatch = / I DeskTank\s*: tank preset: nature \((\d+x\d+) cells\)/.exec((await logcat(confirmed)).main);
    expect(presetMatch).not.toBeNull();
    const cells = presetMatch![1];
    expect(await shell("run-as", PACKAGE, "find", "files/tanks", "-name", "*.dtank"))
      .toMatch(/before-preset-change-\d+\.dtank/);
    expect(await readPrefs()).not.toMatch(/name="(?:pending_(?:scale|preset)|scale)"/);

    await key("BACK");
    await expect(device.getByDescription("Tank menu")).toBeVisible({ timeout: SLOW });
    await expect.poll(async () => {
      const shot = await device.takeScreenshot();
      if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
      await writeFile(`${OUT}/preset-nature-tank.png`, shot.data);
      const image = decodePng(shot.data);
      const { water, sand } = tankShares(image);
      return water >= 0.3 && sand < 0.05 && hasPlants(image)
        ? "nature"
        : `water ${water.toFixed(3)}, sand ${sand.toFixed(3)}, plants ${hasPlants(image)}`;
    }, { timeout: SLOW }).toBe("nature");

    // Persistence on reopen keeps the exact Nature grid and layout instead of the stocked sand tank.
    await shell("am", "force-stop", PACKAGE);
    const relaunched = await logcatTime();
    expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
    await waitForFirstFrame("App", relaunched, 30_000);
    await waitForLog(relaunched, new RegExp(` I DeskTank\\s*: loaded tank ${cells} cells`),
      SLOW, "the Nature tank reloaded at its original dimensions");
    await expect.poll(async () => {
      const shot = await device.takeScreenshot();
      if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
      const image = decodePng(shot.data);
      const { water, sand } = tankShares(image);
      return water >= 0.3 && sand < 0.05 && hasPlants(image)
        ? "persisted"
        : `water ${water.toFixed(3)}, sand ${sand.toFixed(3)}, plants ${hasPlants(image)}`;
    }, { timeout: SLOW }).toBe("persisted");

    expect(await recordedFatals(opened)).toEqual([]);
  });
});

// Split from the Nature test so each stays inside the slow CI emulator's test timeout.
test("Settings New tank with Empty clears the tank at the current scale and shape", async ({ device }) => {
  const television = await isTelevision();
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
  const opened = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  await waitForFirstFrame("App", opened, 30_000);
  await waitForLog(opened, settingsLine("focus scale"), SLOW, "the settings window opened on Scale");

  const moved = await logcatTime();
  if (!television) await key("DPAD_DOWN");
  await key("DPAD_DOWN");
  await waitForLog(moved, settingsLine("focus new_tank"), SLOW, "the focus on New tank");
  const emptyPicked = await logcatTime();
  await key("DPAD_CENTER");
  await waitForLog(emptyPicked, settingsLine("focus preset"), SLOW, "New tank opened on Empty");
  await key("DPAD_DOWN", "DPAD_CENTER");
  await waitForLog(emptyPicked, / I DeskTank\s*: tank preset: empty \(\d+x\d+ cells\)/,
    SLOW, "the Empty preset generated");
  await key("BACK");
  await expect(device.getByDescription("Tank menu")).toBeVisible({ timeout: SLOW });
  await expect.poll(async () => {
    const shot = await device.takeScreenshot();
    if (!shot.success) throw new Error(`screenshot failed: ${shot.errorMessage}`);
    await writeFile(`${OUT}/preset-empty-tank.png`, shot.data);
    const { water, sand } = tankShares(decodePng(shot.data));
    return water >= 0.8 && sand === 0 ? "empty" : `water ${water.toFixed(3)}, sand ${sand.toFixed(3)}`;
  }, { timeout: SLOW }).toBe("empty");
  expect(await recordedFatals(opened)).toEqual([]);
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
    await key("DPAD_DOWN", "DPAD_RIGHT");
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
