// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** A readiness state, as `ferrohealth-health` writes it. */
export type State = 'up' | 'degraded' | 'down';

/** The overview's props (`views::overview::Overview`). */
export type Overview = {
    lanes: { name: string; enabled: boolean; listen: string | null; up: boolean | null }[];
    mappings: { fhirconnect: number; omocl: number; errors: number; warnings: number };
    connections: { up: number; total: number; checks: { name: string; state: State }[] };
};
