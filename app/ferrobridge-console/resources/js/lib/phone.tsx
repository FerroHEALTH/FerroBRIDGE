// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/** The class of a plain table's column that a phone leaves out, as `DataTable`'s `meta.phone`. */
export const wide = 'hidden sm:table-cell';

/** The class of a plain table's first cell, which wraps on a phone to hold its `PhoneLine`. */
export const phoneFirst = 'max-sm:whitespace-normal';

/**
 * The columns a phone writes under a plain table's first cell, each named by its header for a
 * screen reader and joined by a dot, as `DataTable`'s `meta: { phone: 'under' }` writes them.
 */
export function PhoneLine({ cells }: Readonly<{ cells: readonly { label: string; value: ReactNode }[] }>) {
    const shown = cells.filter((cell) => cell.value !== null && cell.value !== '');
    if (shown.length === 0) {
        return null;
    }
    return (
        <div className="mt-0.5 text-xs whitespace-normal text-muted-foreground [overflow-wrap:anywhere] sm:hidden">
            {shown.map((cell, index) => (
                <span key={cell.label}>
                    {index > 0 ? <span aria-hidden="true"> · </span> : null}
                    <span className="sr-only">{cell.label}: </span>
                    {cell.value}
                </span>
            ))}
        </div>
    );
}
