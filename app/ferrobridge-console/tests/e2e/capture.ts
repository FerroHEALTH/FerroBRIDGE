// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/** Saves the page as `screens/<project>/<name>.png` and holds it to WCAG 2.2 AA. */
export async function capture(page: Page, name: string) {
    await page.waitForLoadState('networkidle');
    // A capture photographs past the screen at scroll 0, where the sticky phone action bar sits on
    // the first screen's edge, so a page with that bar is laid out in a screen as tall as itself.
    const screen = page.viewportSize();
    const tall = await page.evaluate(() => document.documentElement.scrollHeight);
    const stretch =
        screen !== null && tall > screen.height && (await page.locator('[data-slot="page-actions"]').isVisible());
    if (stretch && screen) {
        await page.setViewportSize({ width: screen.width, height: tall });
    }
    // A sheet or a dialog that still slides in is drawn where it comes to rest.
    await page.screenshot({
        path: `screens/${test.info().project.name}/${name}.png`,
        fullPage: true,
        animations: 'disabled',
    });
    if (stretch && screen) {
        await page.setViewportSize(screen);
    }
    const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
    expect(axe.violations, `axe on ${name}`).toEqual([]);
}

/** Signs in through the test provider, which approves every request. */
export async function signIn(page: Page) {
    await page.goto('/sign-in');
    await page.getByRole('link', { name: /FerroSMART/ }).click();
    await page.waitForURL('/');
}
