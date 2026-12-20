// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Assignee } from '@/types/failures';

/** One operator action of the record (`audit::Entry`). */
export type AuditEntry = {
    id: number;
    at: string;
    actor: string;
    action: string;
    object: string;
    reason: string | null;
    status: number;
};

/** The filters the trail was read with (`views::audit::Filters`). */
export type AuditFilters = {
    days: { from: string; to: string } | null;
    actor: string | null;
    action: string | null;
    page: number;
    size: 25 | 50 | 100;
};

/** One page of the trail (`views::audit::AuditPage`). */
export type AuditPage = {
    rows: AuditEntry[];
    total: number;
    filters: AuditFilters;
    actors: Assignee[];
    actions: string[];
};
