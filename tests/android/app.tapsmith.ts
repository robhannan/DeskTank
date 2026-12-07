// A3 smoke tests for tank input, the tool menu and shared settings.
import { mkdir, writeFile } from "node:fs/promises";
import { afterAll, beforeAll, expect, test, type Device } from "tapsmith";
import {
  ACTIVITY,
  PACKAGE,
  SETTINGS_ACTIVITY,
  adb,
  decodePng,
  logcat,
  logcatTime,
  readPrefs,
  recordedFatals,
  settingsWindow,
  shell,
  type SettingsWindow,
  tankShares,
  waitForFirstFrame,
} from "./support.ts";

const OUT = "tapsmith-results/app";
let logStart: string;

const key = (...names: string[]) => shell("input", "keyevent", ...names);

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
  }, { timeout: 15_000 }).toBe(true);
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

test("the menu selects a tool and opens settings by touch or remote", async ({ device }) => {
  const television = (await shell("pm", "list", "features")).split("\n")
    .includes("feature:android.software.leanback");
  const openMenu = async (remoteKey = "DPAD_CENTER") => {
    if (television) await key(remoteKey);
    else await device.getByDescription("Tank menu").tap();
    await expect(device.getByText("Tank tools", { exact: true })).toBeVisible();
  };
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await openMenu();
  await expect(device.getByText("Active tool · Sand", { exact: true })).toBeVisible();

  const scoop = device.getByText("Scoop", { exact: true });
  if (television) {
    await key("DPAD_DOWN");
    await expect(scoop).toBeFocused();
    await key("DPAD_CENTER");
  } else {
    await scoop.tap();
  }
  await expect(device.getByText("Tank tools", { exact: true })).not.toBeVisible();
  await openMenu();
  await expect(device.getByText("Active tool · Scoop", { exact: true })).toBeVisible();
  await expect(scoop).toBeChecked();

  await key("BACK");
  await expect(device.getByText("Tank tools", { exact: true })).not.toBeVisible();
  await openMenu("MENU");
  const settings = device.getByText("Settings", { exact: true });
  if (television) {
    await expect(settings).toBeFocused();
    await key("DPAD_CENTER");
  } else {
    await settings.tap();
  }
  const initial = await captureSettings(device, "settings", ({ focusY }) => focusY !== undefined);
  await key("DPAD_DOWN", "DPAD_DOWN");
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
  await expect.poll(() => readPrefs()).toContain('<boolean name="easy_mode" value="true"');

  if (television) await key("BACK");
  else await shell("input", "tap", "10", "10");
  await expect(device.getByDescription("Tank menu")).toBeVisible();
  await shell("am", "force-stop", PACKAGE);
  expect(await shell("am", "start", "-W", "-n", ACTIVITY, "--ez", "open_settings", "true"))
    .toContain("Status: ok");
  await captureSettings(device, "settings-reopened");
  expect(await readPrefs()).toContain('<boolean name="easy_mode" value="true"');
  await key("DPAD_DOWN", "DPAD_DOWN", "ENTER");
  await expect.poll(() => readPrefs()).toContain('<boolean name="easy_mode" value="false"');

  await key("DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs()).toContain('<boolean name="oled" value="true"');
  await key("DPAD_DOWN", "DPAD_CENTER", "DPAD_DOWN", "DPAD_CENTER");
  await expect.poll(() => readPrefs("dream")).toContain('<boolean name="tour" value="false"');
  await expect.poll(() => readPrefs("dream")).toContain('<boolean name="tour_card" value="true"');
  await key("DPAD_UP", "DPAD_UP", "DPAD_CENTER");
  await expect.poll(() => readPrefs()).toContain('<boolean name="oled" value="false"');
  expect(await recordedFatals(logStart)).toEqual([]);
});

test("Dream settings opens over the tank and saves scale and backend for the next start", async ({ device }) => {
  const launchSettings = async () => {
    expect(await shell("am", "start", "-W", "-n", SETTINGS_ACTIVITY)).toContain("Status: ok");
  };
  await shell("am", "force-stop", PACKAGE);
  const opened = await logcatTime();
  await launchSettings();
  await waitForFirstFrame("App", opened, 30_000);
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
    await key("DPAD_LEFT", "DPAD_DOWN", "DPAD_CENTER");
    await expect.poll(() => readPrefs()).toContain('<int name="pending_scale" value="6"');
  };
  await chooseSix();

  // Selecting the applied scale drops a queued replacement.
  await key("DPAD_RIGHT");
  await captureSettings(device, "scale-confirm-8", isConfirm);
  await key("DPAD_RIGHT");
  await expect.poll(() => readPrefs()).not.toContain("pending_scale");

  await chooseSix();
  await key("DPAD_DOWN", "DPAD_RIGHT");
  await expect.poll(() => readPrefs()).toContain('<string name="backend">vulkan</string>');

  await shell("am", "force-stop", PACKAGE);
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForFirstFrame("App", started, 30_000);
  const lines = (await logcat(started)).main.split("\n");
  expect(lines.find((line) => line.includes("first frame") && line.includes("host App")))
    .toMatch(/first frame \d+x\d+ \S+ at 6x,/);
  expect(lines.find((line) => line.includes("adapter: backend=")))
    .toContain('preference=Some("vulkan")');
  await expect.poll(() => readPrefs()).toContain('<int name="scale" value="6"');
  expect(await readPrefs()).not.toContain("pending_scale");

  await launchSettings();
  await captureSettings(device, "settings-from-dream-warm");
  await key("HOME");
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await captureSettings(device, "settings-resumed");
  expect(await recordedFatals(opened)).toEqual([]);
});
