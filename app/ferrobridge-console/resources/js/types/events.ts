// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** How far a consumer has finished in one stream (`ferrobridge_operator_api::events::Position`). */
export type Position = { stream: string; at: string; versions_at_instant?: number | null };

/** Where a consumer stands (`events::State`). */
export type ConsumerState = 'starting' | 'standby' | 'following' | 'stalled' | 'switched_off';

/** One event a consumer parked (`events::Parked`). */
export type Parked = {
    id: number;
    position: Position;
    contribution_id?: string | null;
    ehr_id?: string | null;
    erasure: boolean;
    versions: { kind: string; change_type: string; template_id?: string | null }[];
    cause: string;
    attempts: number;
    at: string;
    replay_requested: boolean;
    decision?: { decision: 'retry' | 'discard'; by: string; reason: string } | null;
};

/** One consumer of the change feed (`events::Consumer`). */
export type Consumer = {
    name: string;
    source: 'aql' | 'ferroehr';
    reader: string;
    positions: Position[];
    state: ConsumerState;
    published: number;
    last_published?: string | null;
    last_error?: { at: string; cause: string } | null;
    parked: Parked[];
};

/** The change feed's consumers and topology (`events::Events`). */
export type Events = {
    consumers: Consumer[];
    topology: { exchange: string; routing_key: string; queues: { name: string; binding: string }[] } | null;
};
