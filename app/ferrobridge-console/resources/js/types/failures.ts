// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { RunSummary } from '@/types/runs';

/** The lane a failure happened in (`ferrobridge_operator_api::failures::Lane`). */
export type Lane = 'omop-etl' | 'fhir-facade' | 'hl7v2' | 'change-feed' | 'inbound' | 'patient-record';

/** Where a failure stands (`ferrobridge_operator_api::failures::State`). */
export type FailureState =
    | 'needs-mapping-change'
    | 'waiting-to-retry'
    | 'parked'
    | 'needs-decision'
    | 'resolved'
    | 'dismissed';

/** The tab of the queue a list shows (`views::failures::Tab`). */
export type Tab = 'open' | 'resolved' | 'dismissed';

/** One failure as the listing names it (`ferrobridge_operator_api::failures::FailureSummary`). */
export type FailureSummary = {
    id: number;
    lane: Lane;
    record: string;
    mapping?: string | null;
    reason_code: string;
    reason: string;
    first_seen: string;
    last_seen: string;
    tries: number;
    state: FailureState;
    assignee?: string | null;
    settled?: Entry | null;
    not_seen?: Entry | null;
};

/** What one step of a failure's history did (`ferrobridge_operator_api::failures::EntryKind`). */
export type EntryKind =
    | 'refused'
    | 'retry-requested'
    | 'resolved'
    | 'assigned'
    | 'dismissed'
    | 'noted'
    | 'not-seen'
    | 'names-an-allergen'
    | 'says-there-is-none'
    | 'same-patient'
    | 'has-one-patient';

/** One step of a failure's history (`ferrobridge_operator_api::failures::Entry`). */
export type Entry = { at: string; kind: EntryKind; by?: string | null; detail?: string | null };

/** A composition with an allergy whose allergen came in words (`ferrobridge_operator_api::failures::Asked`). */
export type Asked = { composition: string; ehr: string; says?: Says | null };

/** What a person says of the words of an allergy (`ferrobridge_operator_api::failures::Says`). */
export type Says = 'names-an-allergen' | 'says-there-is-none';

/** The messages that wait behind an open failure (`ferrobridge_operator_api::failures::Behind`). */
export type Behind = { messages: number; deaths: number; deaths_gone: number; merges: number };

/** The two numbers of the merge a failure is about (`ferrobridge_operator_api::failures::Merge`). */
export type Merge = {
    from: string;
    into: string;
    into_applied_since: boolean;
    /** Whether the bridge compares nobody, so that a retry states the merge as it was read. */
    needs_confirmation: boolean;
    /** How often something came about the number that goes on. */
    changes: number;
};

/** One failure whole (`ferrobridge_operator_api::failures::Failure`). */
export type Failure = FailureSummary & {
    place: { table?: string | null; column?: string | null; element?: string | null };
    composition?: string | null;
    run?: string | null;
    history: Entry[];
    similar: number[];
    asks?: Asked[];
    waiting: number;
    merge?: Merge | null;
    behind?: Behind | null;
    /** When the bridge sends it again by itself, while the patient index keeps it. */
    sent_again_at?: string | null;
    /** Whether results under its number are held since it was dismissed, until somebody says that it has one patient. */
    holds_results?: boolean;
};

/** An operator a failure may be assigned to (`views::failures::Assignee`). */
export type Assignee = { subject: string; name: string | null };

/** A tab of the failures list (`views::failures::FailuresPage`). */
export type FailuresPage = {
    tab: Tab;
    rows: FailureSummary[];
    total: number;
    counts: { open: number; resolved: number; dismissed: number };
    filters: {
        lane: Lane | null;
        state: FailureState | null;
        mapping: string | null;
        page: number;
        size: 25 | 50 | 100;
    };
    mappings: string[];
    assignees: Assignee[];
    /** The newest ETL run, which the page without an open failure names. */
    last_run: RunSummary | null;
};

/** Why a registered patient is one to look at (`ferrobridge_operator_api::inbound::NoticeKind`). */
export type NoticeKind = 'given-name' | 'birth-date' | 'patient' | 'number' | 'link' | 'last-day';

/** One patient to look at (`ferrobridge_operator_api::inbound::NoticedPatient`). */
export type NoticedPatient = {
    source: string;
    tenant: string;
    entity: string;
    kinds: NoticeKind[];
    seen_at: string;
};

/** The patients to look at (`ferrobridge_operator_api::inbound::PatientsToLookAt`). */
export type PatientsToLookAt = {
    counts: { source: string; kind: NoticeKind; patients: number }[];
    patients: NoticedPatient[];
};
