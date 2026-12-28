// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** What a run read (`ferrobridge_operator_api::etl::RunKind`). */
export type RunKind = 'compositions' | 'fhir';

/** How far a run came, as the list's State facet names it (`ferrobridge_operator_api::etl::RunState`). */
export type RunState = 'finished' | 'refusals' | 'running' | 'broken_off' | 'never_ended';

/** How far the bridge recorded a run (`ferrobridge_operator_api::etl::Progress`). */
export type Progress = 'running' | 'finished' | 'broken_off' | 'never_ended';

/** What stopped a run (`ferrobridge_operator_api::etl::Stop`). */
export type Stop = 'cdr' | 'cdm' | 'terminology' | 'settings' | 'checks' | 'lease';

/** The compositions a run read, committed, skipped and refused. */
export type Compositions = { read: number; committed: number; skipped: number; refused: number };

/** One run of the listing (`ferrobridge_operator_api::etl::RunSummary`). */
export type RunSummary = {
    id: string;
    kind: RunKind;
    started: string;
    progress: Progress;
    stopped?: Stop | null;
    finished?: string | null;
    compositions: Compositions;
    rows: number;
    refusals: number;
    removed: number;
    retries?: string | null;
};

/** The runs list's props (`views::runs::RunsPage`). */
export type RunsPage = {
    rows: RunSummary[];
    total: number;
    /** The newest run, however it ended; none before the first. */
    last: RunSummary | null;
    bars: { id: string; started: string; rows: number; refused: number }[];
    filters: { state: RunState | null; kind: RunKind | null; page: number };
};

/** One run whole (`ferrobridge_operator_api::etl::Run`). */
export type Run = {
    id: string;
    kind: RunKind;
    started: string;
    progress: Progress;
    stopped?: Stop | null;
    finished?: string | null;
    compositions: Compositions;
    rows: Record<string, number>;
    concept_zero: number;
    /** The records it left out, by reason; absent when it left none out. */
    left_out?: Record<string, number>;
    refusals: {
        composition: string | null;
        /** The FHIR resource an `etl fhir` run refused, as `type/id` or its place in the input. */
        resource?: string | null;
        mapping: string | null;
        table: string | null;
        column: string | null;
        element: string | null;
        reason: string;
    }[];
    deletions: {
        mode: 'swept' | 'skipped_incremental' | 'skipped_retry';
        checked: number;
        extant: number;
        extant_unqueried: string[];
        removed: string[];
        kept: string[];
        unknown: string[];
        rows: Record<string, number>;
    };
    versions?: { software: string; cdm: string; vocabulary?: string | null; guide?: string | null } | null;
    retries?: string | null;
};
