// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** Where a template of the running set came from (`templates::TemplateSource`). */
export type TemplateSource = 'cdr' | 'directory' | 'shipped';

/** How the load took a template (`templates::TemplateState`). */
export type TemplateState = 'compiled' | 'warnings' | 'errors' | 'unavailable' | 'waiting';

/** Why a shipped template waits for the CDR, and since when (`templates::Held`). */
export type Held = { reason: 'missing' | 'differs' | 'refused'; detail: string; since: string };

/** A mapping file that names a template, with its path when the set lists it (`views::templates::Naming`). */
export type Naming = { name: string; path: string | null; targets: string[] };

/** One template of the running set (`views::templates::Template`). */
export type Template = {
    id: string;
    source: TemplateSource | null;
    file: string | null;
    archetypes: string[];
    contexts: Naming[];
    mappings: Naming[];
    state: TemplateState;
    held: Held | null;
};
