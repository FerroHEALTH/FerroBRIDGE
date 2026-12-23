// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import inertia from '@inertiajs/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { defineConfig, lazyPlugins } from 'vite-plus';

export default defineConfig({
    lint: {
        ignorePatterns: ['public/**', 'storage/**', 'target/**'],
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
    },
    // The Playwright journeys under tests/e2e run apart, with `npm run test:e2e`, in CI only.
    test: { include: ['resources/js/**/*.test.{ts,tsx}'] },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: ['**/*.md', 'resources/views/**', 'public/**', 'storage/**', 'target/**', '*.toml'],
    },
    plugins: lazyPlugins(() => [
        laravel({ input: 'resources/js/app.tsx', refresh: ['resources/views/**'], detectTls: false }),
        // No server-side rendering: the image carries no Node runtime (docs/architecture.md section 12.1).
        inertia({ ssr: false }),
        react(),
        tailwindcss(),
    ]),
    server: { host: 'localhost', watch: { ignored: ['**/storage/**', '**/target/**'] } },
});
