// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from '@playwright/test';

import { capture, signIn } from '../e2e/capture';

/** Each flow of `examples/screens/site.rs`: its file, its nodes and what it writes. */
const FLOWS = [
    { name: 'site-mapping-fhir', file: 'fhirconnect/vital_signs.context.yml', nodes: 6, target: 'Observation' },
    { name: 'site-mapping-omop', file: 'omocl/body_temperature.yml', nodes: 4, target: 'measurement' },
];

for (const { name, file, nodes, target } of FLOWS) {
    test(`${name}: a healthy flow, whole`, async ({ page }) => {
        await signIn(page);
        await page.goto(`/mappings/flow/${file}`);
        const graph = page.getByRole('figure');
        const parts = graph.locator('.react-flow__node');
        await expect(parts).toHaveCount(nodes);
        await expect(parts.filter({ hasText: target })).toBeVisible();
        await expect(graph.getByText(/Needs attention|Load error/)).toHaveCount(0);
        await expect(page.getByText('Bridge degraded')).toHaveCount(0);
        // The picture shows the way through only when no part of it runs past the edge of the graph.
        const box = await graph.boundingBox();
        for (const part of await parts.all()) {
            const card = await part.boundingBox();
            const title = await part.innerText();
            expect(card && box, `${title} is drawn`).toBeTruthy();
            if (!card || !box) continue;
            expect(card.x, `${title} stands inside on the left`).toBeGreaterThanOrEqual(box.x);
            expect(card.y, `${title} stands inside at the top`).toBeGreaterThanOrEqual(box.y);
            expect(card.x + card.width, `${title} stands inside on the right`).toBeLessThanOrEqual(box.x + box.width);
            expect(card.y + card.height, `${title} stands inside at the foot`).toBeLessThanOrEqual(box.y + box.height);
        }
        await capture(page, name);
    });
}
