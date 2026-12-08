// The UI size zooms the DOM palette (web/style.css `.palette-box`): at a
// phone's 320 CSS px even the longest swatch label must wrap rather than
// widen the page, so it never scrolls sideways. Set SHOTS=<dir> to write
// screenshots there.
import { expect, test } from "@playwright/test";
import { choose, open, watchErrors } from "./support.ts";

test.use({ viewport: { width: 320, height: 640 } });

const shots = process.env.SHOTS;

for (const uiSize of ["small", "normal", "large", "extra-large"]) {
  test(`${uiSize} UI size keeps the page from scrolling sideways at 320px`, async ({ page }) => {
    const errors = watchErrors(page);
    await page.addInitScript((uiSize) => {
      localStorage.setItem("desktank.settings.v1", JSON.stringify({ uiSize }));
    }, uiSize);
    await open(page, "?backend=webgl2");
    expect(await page.evaluate(() => window.desktank.settings.uiSize)).toBe(uiSize);

    // Build → Devices → Under-gravel filter is the longest swatch label.
    await choose(page, "Under-gravel filter");
    const widths = () =>
      page.evaluate(() => ({ scroll: document.scrollingElement!.scrollWidth, inner: window.innerWidth }));
    const { scroll, inner } = await widths();
    expect(scroll, "page width").toBeLessThanOrEqual(inner);

    // Every open palette swatch stays inside the viewport too.
    const outside = await page.evaluate(() =>
      [...document.querySelectorAll<HTMLElement>("#palette .swatch")]
        .filter((b) => !b.hidden && b.getBoundingClientRect().right > window.innerWidth + 0.5)
        .map((b) => b.textContent),
    );
    expect(outside, "swatches past the right edge").toEqual([]);
    if (shots) await page.screenshot({ path: `${shots}/web-320-${uiSize}.png` });
    expect(errors).toEqual([]);
  });
}
