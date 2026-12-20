// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** A FerroHEALTH product the site runs, for the product switcher. */
export type Sibling = { id: string; name: string; url: string };

/** The bridge's state as the top bar's pill names it (`views::status::Status`). */
export type BridgeStatus = 'up' | 'degraded' | 'down' | 'unreachable';

/** The operator's display choices, kept in this browser (`preferences::Preferences`). */
export type Preferences = {
    language: 'en' | 'nl' | null;
    density: 'comfortable' | 'compact';
    dateFormat: 'medium' | 'iso' | 'short';
    timeZone: string | null;
    singleKeyShortcuts: boolean;
};

/** The props every page shares (`HandleInertiaRequests::share`). Optional: an error page may lack one. */
export type SharedProps = {
    locale: 'en' | 'nl';
    preferences: Preferences;
    site: { organisation: string; profile_url?: string; products: Sibling[] };
    operator: { name: string | null } | null;
    session: { secondsLeft: number } | null;
    status: BridgeStatus | null;
    failures: number | null;
    notice: string | null;
    noticeCount: number | null;
    requestId: string | null;
};

import type { Crumb } from '@ferrohealth/ui';

/** What a page tells the console frame: its place in the breadcrumb. */
export type FrameProps = { crumbs: Crumb[] };

declare module '@inertiajs/core' {
    export interface InertiaConfig {
        sharedPageProps: SharedProps;
        layoutProps: FrameProps;
    }
}
