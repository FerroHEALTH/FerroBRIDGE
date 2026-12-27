// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { TableUnder } from '@ferrohealth/ui';
import type { ReactNode } from 'react';

/**
 * A figure or a time a phone writes under a row's first cell, with its column's name before it.
 *
 * FerroUI writes `label` for a screen reader alone, so the name on the screen is kept from one.
 * `drawn` is the value as the screen shows it, `value` itself unless given.
 */
export function named(label: string, value: string, drawn: ReactNode = value): TableUnder {
    return {
        label,
        value:
            value === '' ? null : (
                <>
                    <span aria-hidden="true">{label}: </span>
                    {drawn}
                </>
            ),
    };
}
