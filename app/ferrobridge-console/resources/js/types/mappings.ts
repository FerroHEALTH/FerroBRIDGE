// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The language of a mapping root (`operator::Language`). */
export type Language = 'fhirconnect' | 'omocl' | 'structuremap';

/** How the running load took a file (`operator::MappingState`). */
export type MappingState = 'running' | 'warnings' | 'errors' | 'unused';

/** One diagnostic of a load, a check or a save (`openehr_mapping_core::diagnostic::Diagnostic`). */
export type Diagnostic = {
    file: string;
    line: number | null;
    column: number | null;
    severity: 'error' | 'warning';
    code: string;
    message: string;
    mapping: string | null;
};

/** One mapping file as `GET /operator/mappings` lists it (`operator::Listed`). */
export type Listed = {
    path: string;
    language: Language;
    kind: string | null;
    sha256: string;
    owner: 'provisioned' | 'console';
    read_only: boolean;
    diagnostics: Diagnostic[];
    name?: string;
    state: MappingState;
    templates: string[];
    targets: string[];
    used_by: string[];
    records_today?: number;
    rows_last_run?: number;
};

/** How much one load read and compiled (`operator::Counts`). */
export type Counts = {
    fhirconnect_files: number;
    contexts: number;
    programs: number;
    templates: number;
    omocl_files: number;
};

/** The report of a check, a save, a reload, an import or an apply (`operator::LoadReport`). */
export type LoadReport = { clean: boolean; counts: Counts; diagnostics: Diagnostic[] };

/** The tab of the mappings page (`views::mappings::Tab`). */
export type MappingsTab = 'mappings' | 'omocl' | 'files' | 'diagnostics';

/** The mappings page (`views::mappings::MappingsPage`). */
export type MappingsPage = {
    tab: MappingsTab;
    files: Listed[];
    load: { clean: boolean; counts: Counts; diagnostics: Diagnostic[]; revision: string | null };
};

/** One file with its text (`views::mappings::MappingSource`). */
export type MappingSource = { file: Listed; source: string; revision: string | null };

/** What one step of a program does (`programs::Operation`). */
export type Operation = 'select' | 'read' | 'look-up' | 'set' | 'check' | 'write';

/** One step of a compiled program (`programs::Step`). */
export type Step = { operation: Operation; source?: string; target?: string; detail?: string; mapping?: string };

/** One file's compiled program (`programs::Program`). */
export type Program = {
    path: string;
    language: Language;
    name: string;
    templates: string[];
    targets: string[];
    used_by: string[];
    compiled: string;
    steps: Step[];
    facts: { reads: number; writes: number; lookups: number };
};

/** One file with its program (`views::mappings::MappingProgram`). */
export type MappingProgram = { file: Listed; program: Program | null; revision: string | null };

/** The editor's draft (`views::mappings::Draft`). */
export type Draft = { file: Listed | null; source: string; check: LoadReport | null };

/** What recorded a revision (`revisions::Origin`). */
export type Origin = 'baseline' | 'save' | 'apply' | 'import';

/** One revision as the listing names it (`revisions::RevisionSummary`). */
export type RevisionSummary = {
    id: string;
    parent: string | null;
    author: string;
    time: string;
    reason: string;
    origin: Origin;
    applied: boolean;
    files: number;
};

/** How one file differs from the running revision (`views::mappings::ChangedFile`). */
export type ChangedFile = { path: string; change: 'added' | 'removed' | 'changed'; added: number; removed: number };

/** The versions page (`views::mappings::VersionsPage`). */
export type VersionsPage = {
    running: string | null;
    revisions: RevisionSummary[];
    selected: { revision: RevisionSummary; source: string | null; changes: ChangedFile[] } | null;
};
