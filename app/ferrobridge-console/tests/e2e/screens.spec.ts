// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/** Saves the page as `screens/<project>/<name>.png` and holds it to WCAG 2.2 AA. */
async function capture(page: Page, name: string) {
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
async function signIn(page: Page) {
    await page.goto('/sign-in');
    await page.getByRole('link', { name: /FerroSMART/ }).click();
    await page.waitForURL('/');
}

/** Keeps Dutch as the language of the console, as its language menu does. */
async function inDutch(page: Page) {
    const status = await page.evaluate(async () => {
        const token = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content ?? '';
        const kept = await fetch('/language', {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json', 'X-CSRF-TOKEN': token },
            body: JSON.stringify({ locale: 'nl' }),
        });
        return kept.status;
    });
    expect(status).toBe(200);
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

test('a run that broke off', async ({ page }) => {
    await signIn(page);
    await page.goto('/runs/9a2c4e6b-8d0f-4a1b-8c3d-5e7f9a1b3c66');
    await expect(page.getByText('The CDR did not answer.')).toBeVisible();
    await expect(page.getByText('Rows written')).toHaveCount(0);
    await capture(page, 'run-broken-off');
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

test('the patients to look at, and those of one kind', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures');
    await page.getByRole('link', { name: 'Patients', exact: true }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Patients to look at' })).toBeVisible();
    await expect(page.getByText('The number can be of another person')).toBeVisible();
    await capture(page, 'failures-patients');
    await page.goto('/failures/patients?kind=number');
    await expect(page.getByText('northhosp-adt: 41,872')).toBeVisible();
    await capture(page, 'failures-patients-number');
    await page.goto('/failures/patients?kind=last-day');
    await expect(page.getByText('The last day of the number is over, and the index finds nobody by it')).toBeVisible();
    await expect(page.getByText('SYN-0046127')).toBeVisible();
    await capture(page, 'failures-patients-last-day');
});

test('a retry of the selected failures tells how many it reached', async ({ page }) => {
    // With reduced motion the toast appears without its fade, so the screen shows it whole.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await signIn(page);
    await page.goto('/failures');
    for (const failure of ['F-3102', 'F-3095', 'F-3090']) {
        await page.getByRole('checkbox', { name: `Select ${failure}` }).click();
    }
    const bar = page.locator('[data-slot="data-table-selection"]');
    await expect(bar).toContainText('3 selected');
    await bar.getByRole('button', { name: 'Retry' }).click();
    const dialog = page.getByRole('alertdialog');
    await dialog.getByLabel('Reason').fill('Terminology server is back');
    await dialog.getByRole('button', { name: 'Retry' }).click();
    await expect(page.getByText('Retry asked for 3 failures', { exact: true })).toBeVisible();
    await expect(page.getByText('Their lanes run them again.', { exact: true })).toBeVisible();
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

test('a composition in the record of another person', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3110');
    await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
    await capture(page, 'failure-misfiled');
    await page.getByRole('button', { name: 'Move to the right record' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByRole('button', { name: 'Move' })).toBeDisabled();
    await dialog.getByLabel('Reason').fill('Two persons after all');
    await expect(dialog.getByRole('button', { name: 'Move' })).toBeEnabled();
    await capture(page, 'failure-misfiled-move');
});

test('a composition whose patient number is another patient now is never offered for a move', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3121');
    await expect(
        page.getByRole('heading', { level: 1, name: "This patient number is another patient's now" }),
    ).toBeVisible();
    await expect(
        page.getByText('When it is of the patient in whose record it stands, close this entry.'),
    ).toBeVisible();
    await expect(page.getByRole('button', { name: 'Move to the right record' })).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
    await capture(page, 'failure-number-passed-on');
    await page.getByRole('button', { name: 'Close this entry' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeDisabled();
    await dialog.getByLabel('Reason').fill('Looked up: it is of this patient');
    await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeEnabled();
    await capture(page, 'failure-number-passed-on-close');
});

test('a message that is not stored says to have it sent again before its entry is closed', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3122');
    await expect(page.getByRole('heading', { level: 1, name: 'Nothing of this message is stored' })).toBeVisible();
    await expect(page.getByText('Then have the sender send it again')).toBeVisible();
    for (const name of ['Close this entry', 'Retry', 'Move to the right record']) {
        await expect(page.getByRole('button', { name })).toHaveCount(0);
    }
    await capture(page, 'failure-message-unstored');
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Close this entry' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByText('Close the entry only when the message was sent again')).toBeVisible();
    await expect(dialog.getByRole('button', { name: 'It is settled' })).toBeDisabled();
    await dialog.getByLabel('Reason').fill('Sent again as ADT-20261218-0140');
    await expect(dialog.getByRole('button', { name: 'It is settled' })).toBeEnabled();
    await capture(page, 'failure-message-unstored-close');
});

test('a selection with a message that is not stored asks whether it is settled', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures?lane=hl7v2');
    const bar = page.locator('[data-slot="data-table-selection"]');
    await page.getByRole('checkbox', { name: 'Select F-3122' }).click();
    await page.getByRole('checkbox', { name: 'Select F-3099' }).click();
    await bar.getByRole('button', { name: 'Dismiss' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByRole('heading', { name: 'Are these 2 settled?' })).toBeVisible();
    await expect(dialog.getByText('Of some of these messages nothing is stored')).toBeVisible();
    await expect(dialog.getByRole('button', { name: 'They are settled' })).toBeDisabled();
    await capture(page, 'failures-some-unstored-close');
});

test('a patient whom the source removed', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3115');
    await expect(page.getByText('The source told the removal of this patient.')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Retry' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Move to the right record' })).toHaveCount(0);
    await capture(page, 'failure-removed-at-source');
});

test('a refused registration with a merge behind it', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3117');
    await expect(page.getByText('2 later messages wait, 1 of them is a merge')).toBeVisible();
    await capture(page, 'failure-merge-behind');
});

test('a registration that waits for the answer in the patient index', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3119');
    await expect(
        page.getByRole('heading', { level: 1, name: 'Waits for the answer in the patient index' }),
    ).toBeVisible();
    await expect(page.getByText('The bridge sends it again by itself')).toBeVisible();
    await expect(page.getByRole('button', { name: 'One patient' })).toHaveCount(0);
    await expect(page.getByText('One of these messages says that the patient died.')).toBeVisible();
    await capture(page, 'failure-waits-for-the-index');
});

test('a dismissed question about a number that still holds results', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3123');
    await expect(page.getByText('Results under this number can still be held')).toBeVisible();
    await expect(page.getByText('Two persons: once the other one has a number of their own')).toBeVisible();
    await expect(page.getByText('One patient all the time: choose')).toBeVisible();
    await expect(page.getByRole('button', { name: 'They were one patient' })).toBeVisible();
    await capture(page, 'failure-dismissed-holds-results');
    const dialog = page.getByRole('alertdialog');
    const harm = dialog.getByText('results of the other person go into this patient’s record');
    await page.getByRole('button', { name: 'They were one patient' }).click();
    await expect(dialog.getByText('Were the two one patient?')).toBeVisible();
    await expect(harm).toBeVisible();
    await capture(page, 'failure-were-one-patient');
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await page.getByRole('button', { name: 'Other has own number' }).click();
    await expect(dialog.getByText('Does the other person have a number of their own?')).toBeVisible();
    await expect(harm).toBeVisible();
    await capture(page, 'failure-other-has-own-number');
    await dialog.getByRole('textbox').fill('Checked with the ward');
    const sent = page.waitForRequest((request) => request.url().endsWith('/failures/one-patient-now'));
    await dialog.getByRole('button', { name: 'They have their own number' }).click();
    expect((await sent).postDataJSON()).toEqual({
        ids: [3123],
        reason: 'Checked with the ward',
        because: 'other-has-own-number',
    });
});

test('why a number has one patient, in Dutch', async ({ page }) => {
    await signIn(page);
    await inDutch(page);
    await page.goto('/failures/3123');
    const dialog = page.getByRole('alertdialog');
    const harm = dialog.getByText('uitslagen van de andere persoon in het dossier van deze patiënt');
    for (const [button, name] of [
        ['Het was één patiënt', 'failure-were-one-patient-nl'],
        ['Ander heeft eigen nummer', 'failure-other-has-own-number-nl'],
    ] as const) {
        await page.getByRole('button', { name: button }).click();
        await expect(harm).toBeVisible();
        await capture(page, name);
        await page.keyboard.press('Escape');
        await expect(dialog).toBeHidden();
    }
});

test('two merges into each other', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3140');
    await expect(page.getByText('Dismiss the entry of the number that stays first')).toBeVisible();
    await capture(page, 'failure-merges-into-each-other');
});

test('a merge that waits for an operator', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3118');
    await expect(page.getByRole('heading', { level: 1, name: 'A merge of two patients waits' })).toBeVisible();
    await expect(page.getByText('Goes on under', { exact: true })).toBeVisible();
    await expect(page.getByText('Retry puts the two patients together.')).toBeVisible();
    await expect(page.getByText('Look whose the number it goes into is now')).toBeVisible();
    await capture(page, 'failure-merge-held');
    await page.getByRole('button', { name: 'Retry', exact: true }).first().click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByText('4711010', { exact: true })).toBeVisible();
    await dialog.getByLabel('Reason').fill('Both numbers looked up in the source');
    await expect(dialog.getByRole('button', { name: 'Put together' })).toBeDisabled();
    await dialog.getByRole('checkbox').click();
    await expect(dialog.getByRole('button', { name: 'Put together' })).toBeEnabled();
});

test('a retry from the list asks to compare the two numbers of a merge', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await signIn(page);
    await page.goto('/failures?lane=inbound');
    await page.getByRole('checkbox', { name: 'Select F-3118' }).click();
    await page.locator('[data-slot="data-table-selection"]').getByRole('button', { name: 'Retry' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByRole('heading', { name: 'Put these two patients together?' })).toBeVisible();
    await expect(dialog.getByText('4711010', { exact: true })).toBeVisible();
    await expect(dialog.getByText('4711009', { exact: true })).toBeVisible();
    await dialog.getByLabel('Reason').fill('Both numbers looked up in the source');
    await expect(dialog.getByRole('button', { name: 'Put together' })).toBeDisabled();
    await capture(page, 'failures-merge-confirm');
    await dialog.getByRole('checkbox', { name: 'I looked: both numbers are of one patient' }).click();
    const sent = page.waitForRequest((request) => request.url().endsWith('/failures/retry'));
    await dialog.getByRole('button', { name: 'Put together' }).click();
    expect((await sent).postDataJSON().confirmed).toMatchObject({ from: '4711010', into: '4711009', changes: 2 });
    await expect(page.getByText('Retry asked for 1 failure', { exact: true })).toBeVisible();
});

test('a message whose number is of another person', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3116');
    await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
    await capture(page, 'failure-another-person');
    await page.getByRole('button', { name: 'One patient' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByRole('button', { name: 'One patient' })).toBeDisabled();
    await dialog.getByLabel('Reason').fill('The registry corrected both');
    await expect(dialog.getByRole('button', { name: 'One patient' })).toBeEnabled();
    await capture(page, 'failure-another-person-same');
});

test('what a person says of an allergy that came in words', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await signIn(page);
    await page.goto('/failures/3112');
    await expect(page.getByRole('heading', { level: 1, name: 'An allergy came in words' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
    const answered = page.getByRole('group', { name: 'c6a9e3b2-4d5f-4e70-8182-93a4b5c6d7e8' });
    await expect(answered.getByRole('button')).toHaveText(['It names an allergen']);
    await capture(page, 'failure-allergy');
    const question = page.getByRole('group', { name: 'a4e7c1f0-2b3d-4c5e-8f60-718293a4b5c6' });
    await question.getByRole('button', { name: 'It says there is no allergy' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByText(/First delete this one composition from the record, and no other/)).toBeVisible();
    const keep = dialog.getByRole('button', { name: 'Keep the answer' });
    await expect(keep).toBeDisabled();
    await dialog.getByLabel('Reason').fill('Read in the record');
    await expect(keep).toBeEnabled();
    await capture(page, 'failure-allergy-answer');
    await keep.click();
    await expect(page.getByText(/^Nothing is recorded: the allergy still stands/)).toBeVisible();
    await capture(page, 'failure-allergy-still-stands');
    await question.getByRole('button', { name: 'It names an allergen' }).click();
    await dialog.getByLabel('Reason').fill('Read in the record');
    await keep.click();
    await expect(page.getByText('The answer is kept, and the entry is closed.')).toBeVisible();
});

test('an allergy in words beside another one', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3113');
    const open = page.getByRole('group', { name: 'e8cb05d4-6f71-4092-83a4-b5c6d7e8f90a' });
    await expect(open.getByRole('button')).toHaveCount(2);
    await expect(page.getByText(/closes the question for the other patients/)).toHaveCount(0);
    await capture(page, 'failure-allergy-beside');
});

test('words that no patient has any more', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/3114');
    await expect(page.getByText(/^The bridge finds no patient with these words now/)).toBeVisible();
    await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
    await expect(page.getByText('No longer kept')).toBeVisible();
    await expect(page.getByText('erased')).toHaveCount(0);
    await capture(page, 'failure-allergy-nobody');
});

test('what a person says of an allergy that came in words, in Dutch', async ({ page }) => {
    await signIn(page);
    await inDutch(page);
    await page.goto('/failures/3112');
    const heading = page.getByRole('heading', { level: 1, name: 'Een allergie kwam in woorden binnen' });
    await expect(heading).toBeVisible();
    await expect(page.getByRole('button', { name: 'Er staat dat er geen allergie is' })).toHaveCount(2);
    await capture(page, 'failure-allergy-nl');
});

test('the connections', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections');
    await expect(page.getByRole('heading', { level: 1, name: 'Connections' })).toBeVisible();
    await capture(page, 'connections');
});

test('the openEHR CDR', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/cdr');
    await expect(page.getByRole('heading', { level: 1, name: 'openEHR CDR' })).toBeVisible();
    await capture(page, 'connection-cdr');
});

test('the terminology server', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/terminology');
    await expect(page.getByRole('heading', { level: 1, name: 'Terminology server' })).toBeVisible();
    await capture(page, 'connection-terminology');
});

test('check now tells the check ran', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await signIn(page);
    await page.goto('/connections/cdr');
    await page.getByRole('button', { name: 'Check now' }).click();
    await expect(page.getByText('The check ran. Its result is at the top of the health checks.')).toBeVisible();
    await capture(page, 'connection-checked');
});

test('the FHIR server', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/fhir');
    await expect(page.getByRole('heading', { level: 1, name: 'FHIR server' })).toBeVisible();
    await capture(page, 'fhir');
});

test('the FHIR server capability', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/fhir/capability');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Capability' })).toBeVisible();
    await capture(page, 'fhir-capability');
});

test('the FHIR server security', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/fhir/security');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Security' })).toBeVisible();
    await capture(page, 'fhir-security');
});

test('the OMOP database', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/omop');
    await expect(page.getByRole('heading', { level: 1, name: 'OMOP database' })).toBeVisible();
    await capture(page, 'omop');
});

test('the OMOP tables', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/omop/tables');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Tables' })).toBeVisible();
    await capture(page, 'omop-tables');
});

test('the OMOP vocabulary', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/omop/vocabulary');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Vocabulary' })).toBeVisible();
    await capture(page, 'omop-vocabulary');
});

test('the HL7 v2 face', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/hl7v2');
    await expect(page.getByRole('heading', { level: 1, name: 'HL7 v2' })).toBeVisible();
    await capture(page, 'hl7v2');
});

test('the mappings', async ({ page }) => {
    await signIn(page);
    await page.goto('/mappings');
    await expect(page.getByRole('heading', { level: 1, name: 'Mappings' })).toBeVisible();
    await capture(page, 'mappings');
});

for (const [tab, label] of [
    ['omocl', 'OMOCL'],
    ['files', 'Files'],
    ['diagnostics', 'Diagnostics'],
]) {
    test(`the mappings ${tab} tab`, async ({ page }) => {
        await signIn(page);
        await page.goto(`/mappings/${tab}`);
        await expect(page.locator('a[aria-current="page"]', { hasText: label })).toBeVisible();
        await capture(page, `mappings-${tab}`);
    });
}

test('a mapping file', async ({ page }) => {
    await signIn(page);
    await page.goto('/mappings/source/omocl/body_temperature.yml');
    await expect(page.getByRole('heading', { level: 1, name: 'body_temperature' })).toBeVisible();
    await capture(page, 'mapping-source');
});

test('a mapping flow', async ({ page }, info) => {
    await signIn(page);
    await page.goto('/mappings/flow/omocl/body_temperature.yml');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Flow' })).toBeVisible();
    // Below 40 rem the outline stands in for the graph and lists every node.
    if (info.project.name === 'phone') {
        await expect(page.getByRole('treeitem')).toHaveCount(4);
    } else {
        await expect(page.locator('.react-flow__node')).toHaveCount(4);
    }
    // Nothing is picked at first, so the whole flow is in view with no details over it.
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await capture(page, 'mapping-flow');
    await page
        .locator('.react-flow__node')
        .filter({ hasText: 'body_temperature' })
        .or(page.getByRole('treeitem', { name: /body_temperature/ }))
        .filter({ visible: true })
        .first()
        .click();
    const details = page.getByRole('dialog', { name: 'body_temperature' });
    await expect(details).toBeFocused();
    await expect(details).toContainText('2 open issues');
    await capture(page, 'mapping-flow-node');
    await details.getByRole('button', { name: 'Close' }).click();
    await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('a mapping program', async ({ page }) => {
    await signIn(page);
    await page.goto('/mappings/program/omocl/body_temperature.yml');
    await expect(page.locator('a[aria-current="page"]', { hasText: 'Program' })).toBeVisible();
    await capture(page, 'mapping-program');
});

test('the mapping editor', async ({ page }) => {
    await signIn(page);
    await page.goto('/mappings/edit/omocl/body_temperature.yml');
    await expect(page.getByRole('heading', { level: 1, name: 'Edit body_temperature' })).toBeVisible();
    await capture(page, 'mapping-edit');
});

test('a file somebody else changed is never overwritten without a choice', async ({ page, context }) => {
    const address = '/mappings/edit/omocl/lab_result.yml';
    const save = (tab: Page) => tab.getByRole('button', { name: 'Save and reload' });
    await signIn(page);
    await page.goto(address);
    const draft = page.getByLabel('The draft');
    const opened = await draft.inputValue();
    const title = await page.getByText(/^Your draft, opened at/).innerText();

    // Saves `line` below the newest text in a tab of its own, as another person would.
    const theirs = async (line: string) => {
        const other = await context.newPage();
        await other.goto(address);
        const text = other.getByLabel('The draft');
        await text.fill(`${await text.inputValue()}${line}\n`);
        await other.getByLabel('Reason').fill('Their change');
        await save(other).click();
        await other.waitForURL('**/mappings/source/omocl/lab_result.yml');
        await other.close();
    };
    await draft.fill(`${opened}# mine\n`);
    await page.getByLabel('Reason').fill('My change');
    await theirs('# theirs');

    const newer = page.getByText('Someone saved a newer version');
    await save(page).click();
    await expect(newer).toBeVisible();
    await expect(page.getByRole('group', { name: 'Someone saved a newer version' })).toBeFocused();
    await expect(save(page)).toBeDisabled();
    await expect(draft).toHaveValue(`${opened}# mine\n`);
    await expect(page.getByText(title)).toBeVisible();
    await expect(page.getByLabel('The newest text against your draft')).toContainText('- # theirs');
    await expect(page.getByLabel('The newest text against your draft')).toContainText('+ # mine');
    await capture(page, 'mapping-edit-newer');

    // A check reloads the page with the newest digest and opens no way round the choice.
    await page.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('The set compiles with this draft')).toBeVisible();
    await expect(save(page)).toBeDisabled();

    // The choice holds for the version it was made on, and no later one.
    await page.getByRole('button', { name: 'Keep my draft' }).click();
    await expect(newer).toBeHidden();
    await theirs('# once more');
    await save(page).click();
    await expect(page.getByLabel('The newest text against your draft')).toContainText('- # once more');
    await expect(save(page)).toBeDisabled();

    await page.getByRole('button', { name: 'Start from the newest text' }).click();
    await expect(draft).toHaveValue(`${opened}# theirs\n# once more\n`);
    await draft.fill(opened);
    await save(page).click();
    await page.waitForURL('**/mappings/source/omocl/lab_result.yml');
});

test('the audit trail', async ({ page }) => {
    await signIn(page);
    await page.goto('/audit');
    await expect(page.getByRole('heading', { level: 1, name: 'Audit trail' })).toBeVisible();
    await expect(page.getByText('214 events')).toBeAttached();
    await capture(page, 'audit');
});

test('the preferences', async ({ page }) => {
    await signIn(page);
    await page.goto('/preferences');
    await expect(page.getByRole('heading', { level: 1, name: 'Preferences' })).toBeVisible();
    await capture(page, 'preferences');
});

test('the help page states the console and the bridge', async ({ page }) => {
    await signIn(page);
    await page.goto('/help');
    await expect(page.getByText('FHIRconnect').first()).toBeAttached();
    await capture(page, 'help');
});

test('the templates', async ({ page }) => {
    await signIn(page);
    await page.goto('/templates');
    await expect(page.getByRole('heading', { level: 1, name: 'Templates' })).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'acme.allergies.v1' })).toBeVisible();
    await page.getByRole('button', { name: 'acme.vital_signs.v1' }).click();
    await expect(page.getByRole('heading', { level: 2, name: 'acme.vital_signs.v1' })).toBeVisible();
    await capture(page, 'templates');
});

test('a test of a saved case against its expected output', async ({ page }) => {
    await signIn(page);
    await page.goto('/test?case=c-101');
    await expect(page.getByRole('heading', { level: 1, name: 'Test a mapping' })).toBeVisible();
    await page.getByRole('button', { name: 'Run test' }).click();
    await expect(page.getByText(/lines? differs?/).first()).toBeVisible();
    await page.getByRole('radio', { name: 'Diff against expected' }).click();
    await capture(page, 'test');
});

test('a saved test case is deleted after a confirmation', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await signIn(page);
    await page.goto('/test?case=c-101');
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Delete test case…' }).click();
    const dialog = page.getByRole('alertdialog');
    await expect(dialog.getByText('Delete the test case "Fever in Celsius"?')).toBeVisible();
    await capture(page, 'test-case-delete');
    await dialog.getByRole('button', { name: 'Delete test case' }).click();
    await expect(page.getByText('The test case is deleted.')).toBeVisible();
    await expect(page).toHaveURL(/\/test$/);
});

test('an OMOP dry run that refuses a row', async ({ page }) => {
    await signIn(page);
    await page.goto('/test/to-omop?case=c-102');
    await page.getByRole('button', { name: 'Run test' }).click();
    await expect(page.getByRole('heading', { level: 3, name: /Rows for measurement/ })).toBeVisible();
    await capture(page, 'test-omop');
});

test('a FHIR resource mapped to a FLAT composition', async ({ page }) => {
    await signIn(page);
    await page.goto('/test/to-openehr');
    await page.getByLabel('FHIR resource').fill('{"resourceType":"Observation","status":"final"}');
    await page.getByRole('radio', { name: 'FLAT' }).click();
    await page.getByRole('button', { name: 'Run test' }).click();
    await expect(page.getByText('Mapped', { exact: true })).toBeVisible();
    await capture(page, 'test-inbound');
});

test('a resource validated against a profile', async ({ page }) => {
    await signIn(page);
    await page.goto('/test/validate');
    await page.getByLabel('FHIR resource').fill('{"resourceType":"Patient","birthDate":"1970-13-01"}');
    await page.getByRole('button', { name: 'Run test' }).click();
    await expect(page.getByText('Patient.birthDate')).toBeVisible();
    await capture(page, 'test-validate');
});

test('an HL7 v2 message run through the face', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/hl7v2');
    await page.getByRole('link', { name: 'Test a message' }).click();
    await expect(page).toHaveURL(/\/test\/hl7v2$/);
    await page
        .getByLabel('HL7 v2 message')
        .fill(
            'MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20261219104500||ORU^R01^ORU_R01|SYN-1|P|2.5.1\nPID|1||synthetic-0001^^^&2.999.1&ISO^MR\nOBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L',
        );
    await page.getByRole('button', { name: 'Run test' }).click();
    await expect(page.getByText('Mapped', { exact: true })).toBeVisible();
    await expect(page.getByText('synthetic-lab')).toBeVisible();
    await capture(page, 'test-hl7v2');
});

test('the versions', async ({ page }) => {
    await signIn(page);
    await page.goto('/versions');
    await expect(page.getByRole('heading', { level: 1, name: 'Versions' })).toBeVisible();
    await capture(page, 'versions');
});

test('a revision exports as a ZIP', async ({ page }) => {
    await signIn(page);
    await page.goto('/versions/14');
    const download = page.waitForEvent('download');
    await page.getByRole('link', { name: 'Export as ZIP' }).click();
    expect((await download).suggestedFilename()).toBe('ferrobridge-mappings-14.zip');
});

test('the import sheet', async ({ page }) => {
    await signIn(page);
    await page.goto('/versions?import');
    await expect(page.getByRole('dialog').getByText('Import a mapping set')).toBeVisible();
    await capture(page, 'versions-import');
});

test('the change feed', async ({ page }) => {
    await signIn(page);
    await page.goto('/connections/change-feed');
    await expect(page.getByRole('heading', { level: 1, name: 'Change feed' })).toBeVisible();
    await capture(page, 'change-feed');
});

for (const [tab, href, heading] of [
    ['general', '/settings', 'General'],
    ['users', '/settings/users', 'Users and roles'],
    ['notifications', '/settings/notifications', 'Notifications'],
    ['logging', '/settings/logging', 'Logging'],
] as const) {
    test(`the settings ${tab} tab`, async ({ page }) => {
        await signIn(page);
        await page.goto(href);
        await expect(page.getByRole('heading', { level: 1, name: 'Settings' })).toBeVisible();
        await expect(page.locator('a[aria-current="page"]', { hasText: heading })).toBeVisible();
        await capture(page, `settings-${tab}`);
    });
}

/** Every page that draws a list or a table, over the fixtures of `examples/screens/`. */
const LISTS = [
    '/',
    '/runs',
    '/runs/5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11',
    '/failures',
    '/failures?tab=resolved',
    '/failures/patients',
    '/failures?tab=dismissed',
    '/mappings',
    '/mappings/omocl',
    '/mappings/files',
    '/mappings/diagnostics',
    '/templates',
    '/connections',
    '/connections/cdr',
    '/connections/terminology',
    '/connections/fhir',
    '/connections/fhir/capability',
    '/connections/fhir/security',
    '/connections/omop',
    '/connections/omop/tables',
    '/connections/omop/vocabulary',
    '/connections/hl7v2',
    '/connections/change-feed',
    '/versions',
    '/audit',
    '/settings/users',
];

for (const path of LISTS) {
    test(`every table of ${path} fits the screen, its last column and row menu included`, async ({ page }) => {
        await signIn(page);
        await page.goto(path);
        await expect(page.getByRole('table').first()).toBeVisible();
        const width = page.viewportSize()?.width ?? 0;
        for (const table of await page.getByRole('table').all()) {
            const last = table.getByRole('row').nth(1).getByRole('cell').last();
            const box = await last.boundingBox();
            expect(box, 'the last cell of the first row is drawn').not.toBeNull();
            expect((box?.x ?? width) + (box?.width ?? 0)).toBeLessThanOrEqual(width);
            expect(await table.evaluate((node) => node.scrollWidth <= (node.parentElement?.clientWidth ?? 0))).toBe(
                true,
            );
        }
    });

    test(`no phone line of ${path} joins an empty part`, async ({ page }) => {
        await signIn(page);
        await page.goto(path);
        await expect(page.getByRole('table').first()).toBeVisible();
        const blank = await page
            .locator('[data-slot="table-under-value"]:not(:empty)')
            .evaluateAll((values) => values.filter((value) => value.textContent?.trim() === '').length);
        expect(blank, 'parts that are drawn and say nothing').toBe(0);
    });

    test(`every figure in a phone line of ${path} has its name`, async ({ page }) => {
        await signIn(page);
        await page.goto(path);
        await expect(page.getByRole('table').first()).toBeVisible();
        const bare = await page
            .locator('[data-slot="table-under-value"]:not(:empty)')
            .evaluateAll((values) =>
                values
                    .map((value) => value.textContent?.trim() ?? '')
                    .filter((text) => /^[\d\s.,:%()]+(ms)?$/.test(text)),
            );
        expect(bare, 'figures that stand with no name').toEqual([]);
    });
}

test('a sign-in the bridge no longer accepts leads to signing in again', async ({ page }) => {
    await signIn(page);
    await page.goto('/failures/401');
    await expect(page.locator('#main').getByText('The bridge no longer accepts your sign-in')).toBeVisible();
    await expect(
        page.locator('form', { has: page.getByRole('button', { name: 'Sign out and in again' }) }),
    ).toHaveAttribute('action', '/logout');
    await capture(page, 'sign-in-refused');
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
