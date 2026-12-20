// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The direction a test runs in (`test_cases::Direction`). */
export type Direction = 'to-fhir' | 'to-openehr' | 'to-omop' | 'validate';

/** One saved test case as the listing names it (`test_cases::Summary`). */
export type CaseSummary = {
    id: string;
    name: string;
    direction: Direction;
    target: string;
    author: string;
    created: string;
};

/** One issue of an `OperationOutcome` (`samples::Issue`). */
export type Issue = { severity: string; code: string; diagnostics?: string; expression?: string[] };

/** An R4 `OperationOutcome` as the console reads it (`samples::Outcome`). */
export type Outcome = { resourceType: string; issue: Issue[] };

/** What one column of a dry-run row holds (`samples::Cell`). */
export type Cell = { kind: 'value'; value: string } | { kind: 'reference'; value: string };

/** The OMOP dry run (`samples::DryRun`). */
export type DryRun = {
    template: string;
    tables: { table: string; rows: { mapping: string; cells: Record<string, Cell> }[] }[];
    refusals: { mapping?: string; table?: string; column?: string; element?: string; reason: string }[];
};

/** What a run answered (`views::test_pages::Answer`). */
export type Answer =
    | { kind: 'mapped' }
    | { kind: 'dry-run'; detail: DryRun }
    | { kind: 'validated'; detail: Outcome }
    | { kind: 'refused'; detail: Outcome }
    | { kind: 'bad-sample' }
    | { kind: 'not-served' };

/** The last run of a tab (`views::test_pages::Ran`). */
export type Ran = {
    direction: Direction;
    target: string;
    case: string | null;
    answer: Answer;
    output: string | null;
    matches: boolean | null;
};

/** The sample a tab opened with (`views::test_pages::Sample`). */
export type Sample = { case: string | null; target: string; text: string; expected: string | null };

/** One test page (`views::test_pages::TestPage`). */
export type TestPage = {
    tab: Direction;
    targets: string[];
    cases: CaseSummary[] | null;
    sample: Sample | null;
    no_example: string | null;
    ran: Ran | null;
};

/** One error an acknowledgment carries (`hl7v2::AckError`). */
export type AckError = { location: string | null; code: string; text: string };

/** The dry run of one HL7 v2 message (`views::test_pages::Hl7v2Transformed`). */
export type Hl7v2Transformed = {
    message_type: string | null;
    structure: string | null;
    version: string | null;
    source: string | null;
    refused: { code: 'AE' | 'AR'; errors: AckError[] } | null;
    outcomes: Record<string, number>;
    bundle: string | null;
};

/** What the HL7 v2 dry run answered (`views::test_pages::Hl7v2Ran`). */
export type Hl7v2Ran = { kind: 'transformed'; detail: Hl7v2Transformed } | { kind: 'bad-sample' };

/** The HL7 v2 to FHIR tab (`views::test_pages::Hl7v2Test`). */
export type Hl7v2Test = { face: boolean; ran: Hl7v2Ran | null };
