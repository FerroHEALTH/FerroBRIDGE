// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { defineConfig, devices } from '@playwright/test';

import base from './playwright.config';

// The screens the family's website shows, at double resolution: the console of `playwright.config.ts`
// over the healthy fixtures of `examples/screens/site.rs`, run in CI only. The reviewer's screens
// stay over their own fixtures.
const site = { ...devices['Desktop Chrome'], viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 };

export default defineConfig({
    testDir: 'tests/site',
    outputDir: 'test-results/site',
    fullyParallel: false,
    workers: 1,
    forbidOnly: true,
    reporter: [['list']],
    use: base.use,
    projects: [
        { name: 'site', use: site },
        { name: 'site-dark', use: { ...site, colorScheme: 'dark' } },
    ],
    webServer: [base.webServer ?? []].flat().map((server) => ({ ...server, command: `${server.command} -- site` })),
});
