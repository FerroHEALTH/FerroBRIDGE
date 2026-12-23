// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** What a run read (`ferrobridge_operator_api::etl::RunKind`). */
export type RunKind = 'compositions' | 'fhir';

/** How a run ended, as the list's State facet names it (`views::runs::RunState`). */
export type RunState = 'finished' | 'refusals';

/** The compositions a run read, committed, skipped and refused. */
export type Compositions = { read: number; committed: number; skipped: number; refused: number };

/** One run of the listing (`ferrobridge_operator_api::etl::RunSummary`). */
export type RunSummary = {
    id: string;
    kind: RunKind;
    started: string;
    finished: string;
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
    bars: { id: string; started: string; rows: number; refused: number }[];
    filters: { state: RunState | null; kind: RunKind | null; page: number };
};

/** One run whole (`ferrobridge_operator_api::etl::Run`). */
export type Run = {
    id: string;
    kind: RunKind;
    started: string;
    finished: string;
    compositions: Compositions;
    rows: Record<string, number>;
    concept_zero: number;
    refusals: {
        composition: string | null;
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
