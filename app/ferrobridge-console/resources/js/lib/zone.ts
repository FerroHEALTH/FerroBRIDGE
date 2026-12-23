// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The browser's own time zone, which dates follow while the operator chose none. */
export const browserZone = Intl.DateTimeFormat().resolvedOptions().timeZone;

/** The time zone every page shows times in: the operator's own choice, else the browser's. */
export function shownZone(preferences: Readonly<{ timeZone: string | null }> | null | undefined): string {
    return preferences?.timeZone ?? browserZone;
}
