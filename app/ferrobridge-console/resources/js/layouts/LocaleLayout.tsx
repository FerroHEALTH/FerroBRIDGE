// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { I18nProvider, ThemeProvider, useRecentRequests } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { shownZone } from '@/lib/zone';

/**
 * Gives every page the language, time zone, date format and density the operator chose, and keeps
 * the page's request id for Help's diagnostic.
 */
export function LocaleLayout({ children }: Readonly<{ children: ReactNode }>) {
    const { locale, preferences, requestId } = usePage().props;
    useRecentRequests(requestId ?? null);
    return (
        <ThemeProvider density={preferences?.density}>
            <I18nProvider
                locale={locale ?? 'en'}
                timeZone={shownZone(preferences)}
                dateFormat={preferences?.dateFormat ?? 'medium'}
            >
                {children}
            </I18nProvider>
        </ThemeProvider>
    );
}
