import { expect, test } from "@playwright/test";
import { callTank, open, setHidden, watchErrors } from "./support.ts";

test.use({ timezoneId: "Asia/Kolkata" });

test("the tank follows local time at startup, each minute and on resume", async ({ page }) => {
  const errors = watchErrors(page);
  const minute = () => callTank(page, "timeOfDay");
  // 22:00 in the browser, 16:30 UTC.
  await page.clock.install({ time: new Date("2025-01-01T16:30:00Z") });
  await open(page, "?backend=webgl2");
  expect(await minute()).toBe(22 * 60);

  await page.clock.fastForward("01:00");
  await expect.poll(minute).toBe(22 * 60 + 1);

  await setHidden(page, true);
  await page.clock.fastForward("01:00");
  expect(await minute()).toBe(22 * 60 + 1);
  await setHidden(page, false);
  await expect.poll(minute).toBe(22 * 60 + 2);

  await page.getByRole("button", { name: "Pause" }).click();
  await page.clock.fastForward("01:00");
  expect(await minute()).toBe(22 * 60 + 2);
  await page.getByRole("button", { name: "Play" }).click();
  await expect.poll(minute).toBe(22 * 60 + 3);
  expect(errors).toEqual([]);
});

test("a faster simulated day keeps its own time on resume", async ({ page }) => {
  const minute = () => callTank(page, "timeOfDay");
  await page.addInitScript(() => {
    localStorage.setItem("desktank.settings.v1", JSON.stringify({ timeRatio: 60 }));
  });
  await page.clock.install({ time: new Date("2025-01-01T16:30:00Z") });
  await open(page, "?backend=webgl2");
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
