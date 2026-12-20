// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** How many requests the facade answered and refused (`ferrobridge_operator_api::facade::Requests`). */
export type Requests = { requests: number; refused: number };

/** One resource type the facade serves through mappings (`facade::ServedType`). */
export type ServedType = { type: string; mappings: string[] };

/** The facade's traffic (`facade::Facade`). */
export type Facade = {
    at: string;
    today: Requests;
    hours: { start: string; read: number; write: number }[];
    p95_ms: number | null;
    refusals: { status: number; code: string | null; count: number }[];
    resources: ServedType[];
};

/** Today's requests by SMART scope (`facade::Security`). */
export type Security = {
    at: string;
    scopes: { scope: string; requests: number; refused: number; clients: number }[];
    uncredited: Requests;
};

/** One resource type the facade declares (`capability::Resource`). */
export type CapabilityResource = {
    type: string;
    supported_profiles: number;
    interactions: string[];
    search_params: string[];
    operations: string[];
};

/** What the facade's `CapabilityStatement` declares (`capability::Capability`). */
export type Capability = { fhir_version: string | null; resources: CapabilityResource[] };
