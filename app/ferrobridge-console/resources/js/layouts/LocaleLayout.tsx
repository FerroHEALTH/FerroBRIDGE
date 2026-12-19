// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { I18nProvider } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

/** The browser's own time zone, which every date the console writes follows. */
const browserZone = Intl.DateTimeFormat().resolvedOptions().timeZone;

/** Gives every page the language the server chose for it, and writes dates in the browser's zone. */
export function LocaleLayout({ children }: Readonly<{ children: ReactNode }>) {
    const { locale } = usePage().props;
    return (
        <I18nProvider locale={locale ?? 'en'} timeZone={browserZone} dateFormat="medium">
            {children}
        </I18nProvider>
    );
}
