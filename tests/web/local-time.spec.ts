import { expect, test, type Page } from "@playwright/test";
import { callTank, open, setHidden, watchErrors } from "./support.ts";

test.use({ timezoneId: "Asia/Kolkata" });

async function openWithPausedClock(page: Page) {
  // Start the test at 22:00 in the browser, 16:30 UTC.
  await page.clock.install({ time: new Date("2025-01-01T16:00:00Z") });
  await page.clock.pauseAt(new Date("2025-01-01T16:30:00Z"));
  await open(page, "?backend=webgl2");
}

test("the tank follows local time at startup, each minute and on resume", async ({ page }) => {
  const errors = watchErrors(page);
  const minute = () => callTank(page, "timeOfDay");
  await openWithPausedClock(page);
  expect(await minute()).toBe(22 * 60);

  await page.clock.fastForward("01:00");
  await page.clock.runFor(100);
  expect(await minute()).toBe(22 * 60 + 1);

  await setHidden(page, true);
  await page.clock.fastForward("01:00");
  expect(await minute()).toBe(22 * 60 + 1);
  await setHidden(page, false);
  await page.clock.runFor(100);
  expect(await minute()).toBe(22 * 60 + 2);

  await page.getByRole("button", { name: "Pause" }).dispatchEvent("click");
  await page.clock.fastForward("01:00");
  expect(await minute()).toBe(22 * 60 + 2);
  await page.getByRole("button", { name: "Play" }).dispatchEvent("click");
  await page.clock.runFor(100);
  expect(await minute()).toBe(22 * 60 + 3);
  expect(errors).toEqual([]);
});

test("a faster simulated day keeps its own time on resume", async ({ page }) => {
  const minute = () => callTank(page, "timeOfDay");
  await page.addInitScript(() => {
    localStorage.setItem("desktank.settings.v1", JSON.stringify({ timeRatio: 60 }));
  });
  await openWithPausedClock(page);
  await page.clock.runFor(1_500);
  expect(await minute()).toBeGreaterThan(22 * 60);

  await setHidden(page, true);
  const pausedMinute = await minute();
  await page.clock.fastForward("01:00:00");
  await setHidden(page, false);
  await page.clock.runFor(1_500);
  const resumedMinute = await minute();
  expect(resumedMinute).toBeGreaterThan(pausedMinute);
  expect(resumedMinute).toBeLessThan(pausedMinute + 10);
});
