// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { TableUnder } from '@ferrohealth/ui';

/**
 * A figure or a time a phone writes under a row's first cell, with its column's name before it.
 *
 * FerroUI writes `label` for a screen reader alone, so the name on the screen is kept from one.
 */
export function named(label: string, value: string): TableUnder {
    return {
        label,
        value:
            value === '' ? null : (
                <>
                    <span aria-hidden="true">{label}: </span>
                    {value}
                </>
            ),
    };
}
