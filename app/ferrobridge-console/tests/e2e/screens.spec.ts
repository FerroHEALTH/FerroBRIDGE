// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/** Saves the page as `screens/<project>/<name>.png` and holds it to WCAG 2.2 AA. */
async function capture(page: Page, name: string) {
    await page.waitForLoadState('networkidle');
    await page.screenshot({ path: `screens/${test.info().project.name}/${name}.png`, fullPage: true });
    const axe = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
    expect(axe.violations, `axe on ${name}`).toEqual([]);
}

/** Signs in through the test provider, which approves every request. */
async function signIn(page: Page) {
    await page.goto('/sign-in');
    await page.getByRole('link', { name: /FerroSMART/ }).click();
    await page.waitForURL('/');
}

test('the sign-in page', async ({ page }) => {
    await page.goto('/sign-in');
    await capture(page, 'sign-in');
});

test('the overview', async ({ page }) => {
    await signIn(page);
    await expect(page.getByRole('heading', { level: 1, name: 'Overview' })).toBeVisible();
    await capture(page, 'overview');
});

test('the runs', async ({ page }) => {
    await signIn(page);
    await page.goto('/runs');
    await expect(page.getByRole('heading', { level: 1, name: 'Runs' })).toBeVisible();
    await capture(page, 'runs');
});

test('a run', async ({ page }) => {
    await signIn(page);
    await page.goto('/runs/5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11');
    await expect(page.getByRole('heading', { level: 1, name: 'Run 5b0c2e94' })).toBeVisible();
    await capture(page, 'run');
});

test('the failures queue', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures');
    await expect(page.getByRole('heading', { level: 1, name: 'Failures' })).toBeVisible();
    await capture(page, 'failures');
});

test('the resolved failures', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures?tab=resolved');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Resolved' })).toBeVisible();
    await capture(page, 'failures-resolved');
});

test('the dismissed failures', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures?tab=dismissed');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Dismissed' })).toBeVisible();
    await capture(page, 'failures-dismissed');
});

test('a retry of the selected failures tells how many it reached', async ({ page }) => {
    // With reduced motion the toast appears without its fade, so the screen shows it whole.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await signIn(page);
    await page.goto('/failures');
    for (const failure of ['F-3102', 'F-3095', 'F-3090']) {
        await page.getByRole('checkbox', { name: `Select ${failure}` }).click();
    }
    await page.getByRole('group', { name: '3 selected' }).getByRole('button', { name: 'Retry' }).click();
    const dialog = page.getByRole('alertdialog');
    await dialog.getByLabel('Reason').fill('Terminology server is back');
    await dialog.getByRole('button', { name: 'Retry' }).click();
    await expect(page.getByText('Retry asked for 3 failures. Their lanes run them again.')).toBeVisible();
    await expect(page.locator('[data-sonner-toast][data-mounted="true"]')).toBeVisible();
    await capture(page, 'failures-toast');
});

test('a failure', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3108');
    await expect(
        page.getByRole('heading', { level: 1, name: 'unit_concept_id is required and the record has no unit' }),
    ).toBeVisible();
    await capture(page, 'failure');
});

test('the not-found page, signed in', async ({ page }) => {
    await signIn(page);
    await page.goto('/no-such-page');
    await capture(page, 'not-found');
});

test('the not-found page, signed out', async ({ page }) => {
    await page.goto('/no-such-page');
    await capture(page, 'not-found-guest');
});

test('the sign-in stopped page', async ({ page }) => {
    await page.goto('/auth/callback?code=synthetic-code&state=synthetic-state');
    await capture(page, 'sign-in-stopped');
});

test('the session-expired page', async ({ page }) => {
    await page.goto('/session-expired');
    await capture(page, 'session-expired');
});

test('the sign-out lands on the signed-out page', async ({ page }, info) => {
    await signIn(page);
    if (info.project.name === 'phone') {
        // The phone shell lists the user's items flat in the opened menu.
        await page.getByRole('button', { name: 'Open the menu' }).click();
        await page.getByRole('dialog').getByRole('button', { name: 'Log out' }).click();
    } else {
        await page
            .getByRole('button', { name: /Bridge operator/ })
            .last()
            .click();
        await page.getByRole('menuitem', { name: 'Log out' }).click();
    }
    await page.waitForURL('/signed-out');
    await capture(page, 'signed-out');
});

test('no response is stored by a cache', async ({ page }) => {
    const answer = await page.goto('/sign-in');
    expect(answer?.headers()['cache-control']).toBe('no-store');
});
