// A3 smoke tests for tank input, the tool menu and shared settings.
import { mkdir, writeFile } from "node:fs/promises";
import { afterAll, beforeAll, expect, test } from "tapsmith";
import {
  ACTIVITY,
  PACKAGE,
  SETTINGS_ACTIVITY,
  adb,
  decodePng,
  logcat,
  logcatTime,
  recordedFatals,
  shell,
  tankShares,
  waitForFirstFrame,
} from "./support.ts";

const OUT = "tapsmith-results/app";
let logStart: string;

beforeAll(async () => {
  await mkdir(OUT, { recursive: true });
  logStart = await logcatTime();
  // Start with a fresh tank, since this test paints into the shared save.
  expect(await shell("pm", "clear", PACKAGE)).toContain("Success");
});

afterAll(async () => {
  // Leave no changed settings (easy mode, 6× scale) or replaced tank for later tests.
  await shell("pm", "clear", PACKAGE);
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
  const key = async (name: string) => shell("input", "keyevent", name);
  const openMenu = async (remoteKey = "DPAD_CENTER") => {
    if (television) await key(remoteKey);
    else await device.getByDescription("Tank menu").tap();
    await expect(device.getByText("Tank tools", { exact: true })).toBeVisible();
  };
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
  const easyMode = device.getByText("Easy mode", { exact: true });
  if (television) {
    await expect(device.getByText("Scale · Auto", { exact: true })).toBeFocused();
    await key("DPAD_DOWN");
    await key("DPAD_DOWN");
    await expect(easyMode).toBeFocused();
    await key("DPAD_CENTER");
  } else {
    await easyMode.tap();
  }
  await expect(easyMode).toBeChecked();

  await shell("am", "force-stop", PACKAGE);
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await openMenu();
  await settings.tap();
  await expect(easyMode).toBeChecked();
});

test("the Dream settings Activity can change scale and backend before the tank starts", async ({ device }) => {
  const launchSettings = async () => {
    expect(await shell("am", "start", "-W", "-n", SETTINGS_ACTIVITY)).toContain("Status: ok");
    await expect(device.getByText("Easy mode", { exact: true })).toBeVisible();
  };
  await shell("am", "force-stop", PACKAGE);
  await launchSettings();
  await device.getByText("Scale · Auto", { exact: true }).tap();
  await device.getByText("6×", { exact: true }).tap();
  await expect(device.getByText("Starts a new tank. The current one is kept as a backup.", { exact: true })).toBeVisible();
  await device.getByText("Start new tank", { exact: true }).tap();
  const pending = device.getByText("The new scale applies when the tank next opens.", { exact: true });
  await expect(pending).toBeVisible();
  await device.getByText("Rendering backend · Auto", { exact: true }).tap();
  await device.getByText("Vulkan", { exact: true }).tap();
  const vulkan = device.getByText("Rendering backend · Vulkan", { exact: true });
  await expect(vulkan).toBeVisible();

  await shell("am", "force-stop", PACKAGE);
  const started = await logcatTime();
  expect(await shell("am", "start", "-W", "-n", ACTIVITY)).toContain("Status: ok");
  await waitForFirstFrame("App", started, 30_000);
  const lines = (await logcat(started)).main.split("\n");
  expect(lines.find((line) => line.includes("first frame") && line.includes("host App")))
    .toMatch(/first frame \d+x\d+ \S+ at 6x,/);
  expect(lines.find((line) => line.includes("adapter: backend=")))
    .toContain('preference=Some("vulkan")');
  await launchSettings();
  await expect(device.getByText("Scale · 6×", { exact: true })).toBeVisible();
  await expect(pending).not.toBeVisible();
  await expect(vulkan).toBeVisible();
  // Leave the default backend for the Dream smoke tests.
  await vulkan.tap();
  await device.getByText("Auto", { exact: true }).tap();
  await expect(device.getByText("Rendering backend · Auto", { exact: true })).toBeVisible();
  expect(await recordedFatals(started)).toEqual([]);
});
