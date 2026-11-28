// Advanced building (#188): the setting, the always-visible layer indicator,
// its keys and buttons, and that it persists. The renderer's ghosting and
// hiding are checked by the offscreen render tests in crates/desktank-render.
import { expect, type Page, test } from "@playwright/test";
import { open, watchErrors } from "./support.ts";

const label = (page: Page) => page.locator("#building-label");
const band = (page: Page) => page.evaluate(() => window.desktank.tank.buildingBand());
const hides = (page: Page) => page.evaluate(() => window.desktank.tank.buildingHides());

test("advanced building shows the layer, steps it with keys and buttons, and persists", async ({ page }) => {
  test.slow(); // A reload and a WebGL2 tank.
  const errors = watchErrors(page);
  await open(page, "?backend=webgl2");

  // Off by default: no indicator, no active band, and its keys do nothing.
  await expect(page.locator("#building-bar")).toBeHidden();
  expect(await band(page)).toBeUndefined();
  await page.keyboard.press("PageDown");
  await page.keyboard.press("v");
  expect(await page.evaluate(() => window.desktank.settings)).toMatchObject({ building: false, buildingBand: 3, buildingFront: "ghost" });

  // On: the middle layer, front layers ghosted, shown 1-based (1 is the front glass).
  await page.getByRole("button", { name: "Settings" }).click();
  await page.locator("#set-building").check();
  await expect(page.locator("#building-bar")).toBeVisible();
  await expect(label(page)).toHaveText("Layer 4 of 8 · ghosted");
  expect(await band(page)).toBe(3);
  expect(await hides(page)).toBe(false);
  // Keys go to the page, not to the focused checkbox.
  await page.locator("#set-building").blur();

  // Page Down builds further back, Page Up nearer the front glass.
  await page.keyboard.press("PageDown");
  await expect(label(page)).toHaveText("Layer 5 of 8 · ghosted");
  expect(await band(page)).toBe(4);
  await page.keyboard.press("PageUp");
  await page.keyboard.press("PageUp");
  await expect(label(page)).toHaveText("Layer 3 of 8 · ghosted");
  expect(await band(page)).toBe(2);

  // The buttons do the same, and stop at the front and back glass.
  await page.getByRole("button", { name: "Nearer" }).click();
  await page.getByRole("button", { name: "Nearer" }).click();
  await expect(label(page)).toHaveText("Layer 1 of 8 · ghosted");
  await expect(page.getByRole("button", { name: "Nearer" })).toBeDisabled();
  await page.keyboard.press("PageUp");
  expect(await band(page)).toBe(0);
  for (let i = 0; i < 7; i++) await page.getByRole("button", { name: "Further" }).click();
  await expect(label(page)).toHaveText("Layer 8 of 8 · ghosted");
  await expect(page.getByRole("button", { name: "Further" })).toBeDisabled();
  expect(await band(page)).toBe(7);

  // V (or the button) switches the layers in front between ghosted and hidden.
  await page.keyboard.press("v");
  await expect(label(page)).toHaveText("Layer 8 of 8 · hidden");
  await expect(page.locator("#building-front")).toHaveText("Front: hidden");
  expect(await hides(page)).toBe(true);
  await page.getByRole("button", { name: "Nearer" }).click();
  await page.getByRole("button", { name: "Nearer" }).click();
  await page.getByRole("button", { name: "Nearer" }).click();

  // Layer 5 hidden is remembered across a reload.
  await expect(label(page)).toHaveText("Layer 5 of 8 · hidden");
  await page.reload();
  await expect(page.locator("body[data-ready]")).toBeAttached({ timeout: 30_000 });
  await expect(page.locator("#building-bar")).toBeVisible();
  await expect(label(page)).toHaveText("Layer 5 of 8 · hidden");
  expect(await band(page)).toBe(4);
  expect(await hides(page)).toBe(true);
  expect(await page.evaluate(() => window.desktank.settings)).toMatchObject({ building: true, buildingBand: 4, buildingFront: "hide" });

  // Off again: normal rendering and no indicator, the band remembered for next time.
  await page.getByRole("button", { name: "Settings" }).click();
  await page.locator("#set-building").uncheck();
  await expect(page.locator("#building-bar")).toBeHidden();
  expect(await band(page)).toBeUndefined();
  expect(await hides(page)).toBe(false);
  expect(await page.evaluate(() => window.desktank.settings)).toMatchObject({ building: false, buildingBand: 4 });

  // A stored band outside the tank falls back to the middle one.
  await page.evaluate(() => localStorage.setItem("desktank.settings.v1", JSON.stringify({ building: true, buildingBand: 99, buildingFront: "bogus" })));
  await page.reload();
  await expect(page.locator("body[data-ready]")).toBeAttached({ timeout: 30_000 });
  await expect(label(page)).toHaveText("Layer 4 of 8 · ghosted");
  expect(errors).toEqual([]);
});
