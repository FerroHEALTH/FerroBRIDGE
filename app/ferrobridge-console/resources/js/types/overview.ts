// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** Records mapped, refused and delivered (`ferrobridge_operator_api::overview::Counts`). */
export type Counts = { mapped: number; refused: number; delivered: number };

/** What an item that needs the operator is about. */
export type AttentionKind = 'mapping' | 'change-feed' | 'run' | 'version' | 'connection';

/** The state of an item that needs the operator. */
export type AttentionState = 'errors' | 'warnings' | 'parked' | 'refusals' | 'waiting' | 'degraded' | 'down';

/** The bridge's overview document (`GET /operator/overview`). */
export type Overview = {
    at: string;
    today: Counts;
    yesterday: Counts | null;
    lanes: { lane: 'fhir' | 'omop' | 'hl7v2' | 'change-feed'; counts: Counts }[];
    hours: { start: string; fhir: number; omop: number }[];
    mappings: { fhirconnect: number; omocl: number; errors: number; warnings: number };
    connections: { up: number; total: number; checked: string };
    attention: {
        kind: AttentionKind;
        state: AttentionState;
        subject: string;
        count: number;
        since: string | null;
        resource: string;
    }[];
};

/** One lane this deployment configures (`views::overview::Lane`). */
export type Lane = { name: string; enabled: boolean; listen: string | null; up: boolean | null };

/** The failures the bridge's queue holds open (`views::overview::OpenFailures`). */
export type OpenFailures = { open: number; newest: string | null };
