// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The CDM's counts (`ferrobridge_operator_api::omop::Omop`). */
export type Omop = {
    at: string;
    schema: string;
    server_version: string;
    rows: number;
    persons: number;
    concept_zero: number;
    tables_with_rows: number;
    last_run: { id: string; finished: string; rows: number } | null;
    release: string | null;
    concepts: number;
};

/** One table of the CDM schema (`omop::Table`). */
export type Table = {
    name: string;
    rows: number;
    last_run: number | null;
    concept_column: string | null;
    concept_zero: number | null;
};

/** Every table of the CDM schema (`omop::Tables`). */
export type Tables = { at: string; tables: Table[] };

/** The loaded vocabulary (`omop::Vocabulary`). */
export type Vocabulary = {
    at: string;
    release: string | null;
    concepts: number;
    vocabularies: { id: string; version: string | null; concepts: number }[];
};
