// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** Today's messages of one type (`ferrobridge_operator_api::hl7v2::MessageType`). */
export type MessageType = { type: string | null; accepted: number; refused: number; last: string | null };

/** Today's messages since local midnight (`hl7v2::Today`). */
export type Today = { at: string; messages: number; refused: number; types: MessageType[] };

/** The kind of a concept map, from the first word of its id (`hl7v2::Kind`). */
export type MapKind = 'message' | 'segment' | 'datatype' | 'table' | 'other';

/** Where a concept map came from (`hl7v2::Origin`). */
export type MapOrigin = 'guide' | 'supplement' | 'override';

/** One concept map the face runs (`hl7v2::ConceptMap`). */
export type ConceptMap = {
    id: string;
    url: string;
    title: string | null;
    kind: MapKind;
    origin: MapOrigin;
    ends: { source: string; target: string }[];
    rows: number;
    messages: number;
};

/** The face's concept maps (`hl7v2::ConceptMaps`). */
export type ConceptMaps = { counted_since: string; maps: ConceptMap[] };
