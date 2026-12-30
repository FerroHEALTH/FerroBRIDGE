// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** What a connection reaches (`ferrobridge_operator_api::connections::Kind`). */
export type ConnectionKind =
    | 'cdr'
    | 'change-feed'
    | 'hl7v2-listener'
    | 'terminology'
    | 'identity-store'
    | 'patient-index'
    | 'omop-database'
    | 'state-store';

/** Which way records move over a connection (`connections::Direction`). */
export type Direction = 'read-write' | 'in' | 'out' | 'lookup';

/** What a check found (`connections::State`). */
export type CheckState = 'up' | 'degraded' | 'down';

/** One check of a connection (`connections::Check`), its detail left off (`views::connections::without_details`). */
export type Check = { at: string; state: CheckState; latency_ms: number };

/** One connection (`connections::Connection`). */
export type Connection = {
    id: string;
    kind: ConnectionKind;
    address?: string;
    direction: Direction;
    lanes: string[];
    section: string;
    checked?: Check;
};

/** One connection of the list with today's calls (`views::connections::ConnectionRow`). */
export type ConnectionRow = Connection & { today: number | null };

/** Today's calls of one operation (`connections::OperationCalls`). */
export type OperationCalls = { operation: string; calls: number; p95_ms: number; refused: number; lanes: string[] };

/** One connection whole (`connections::ConnectionDetail`). */
export type ConnectionDetail = { connection: Connection; checks: Check[]; calls: OperationCalls[] };

/** A secret, by reference alone (`configuration::SecretState`). */
export type SecretState = { state: 'set' } | { state: 'file'; path: string } | { state: 'unset' };

/** A value as the bridge runs on it (`configuration::Value`). */
export type ConfigValue =
    | { kind: 'string'; value: string }
    | { kind: 'integer'; value: number }
    | { kind: 'float'; value: number }
    | { kind: 'boolean'; value: boolean }
    | { kind: 'list'; value: ConfigValue[] }
    | { kind: 'table'; value: Record<string, ConfigValue> }
    | { kind: 'secret'; value: SecretState };

/** Where a value came from (`configuration::Source`). */
export type Source = 'file' | 'environment' | 'set' | 'default';

/** One key of the running configuration (`configuration::Entry`). */
export type Entry = { key: string; value: ConfigValue; source: Source };

/** The keys a page shows (`views::connections::Facts`). */
export type Facts = { file: string | null; entries: Entry[] };
