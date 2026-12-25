// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** Records mapped, refused and delivered (`ferrobridge_operator_api::overview::Counts`). */
export type Counts = { mapped: number; refused: number; delivered: number };

/** What an item that needs the operator is about. */
export type AttentionKind = 'mapping' | 'change-feed' | 'run' | 'version' | 'connection' | 'patient-feed';

/** The state of an item that needs the operator. */
export type AttentionState =
    | 'errors'
    | 'warnings'
    | 'parked'
    | 'refusals'
    | 'broken-off'
    | 'waiting'
    | 'degraded'
    | 'down'
    | 'loses-values';

/** The bridge's overview document (`GET /operator/overview`). */
export type Overview = {
    at: string;
    today: Counts;
    yesterday: Counts | null;
    lanes: { lane: 'fhir' | 'omop' | 'hl7v2' | 'change-feed'; counts: Counts }[];
    hours: { start: string; fhir: number; omop: number; hl7v2: number }[];
    mappings: { fhirconnect: number; omocl: number; errors: number; warnings: number };
    connections: { up: number; total: number; checked: string };
    change_feed: ChangeFeed | null;
    attention: {
        kind: AttentionKind;
        state: AttentionState;
        subject: string;
        count: number;
        since: string | null;
        resource: string;
    }[];
};

/** The change feed's consumers and the events they park (`ferrobridge_operator_api::overview::ChangeFeed`). */
export type ChangeFeed = { consumers: number; following: number; parked: number };

/** One lane the overview lists (`views::overview::Lane`). */
export type Lane = {
    name: 'facade' | 'etl' | 'hl7v2' | 'change-feed';
    enabled: boolean;
    listen: string | null;
    up: boolean | null;
    href: string;
    change_feed: ChangeFeed | null;
};

/** The failures the bridge's queue holds open (`views::overview::OpenFailures`). */
export type OpenFailures = { open: number; newest: string | null };
