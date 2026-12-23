// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { diffLines, type DiffLine } from '@/lib/diff';

/** A text of a mapping file with its digest, as the bridge served the two together. */
export type Version = { sha256: string; source: string };

/**
 * The version the running file holds now, when it is not the one the draft was started from, else
 * `null`. The page reloads its props after a check and after a refused save, so the newest version is
 * what they carry; what the draft was started from is kept apart and moves only by the reader's choice.
 */
export function newerThan(base: Version | null, now: Version | null): Version | null {
    return base !== null && now !== null && now.sha256 !== base.sha256 ? now : null;
}

/** The most cells the comparison of two texts takes; a longer pair is shown apart. */
const MOST_CELLS = 4_000_000;

/** The newest text against the draft, line by line; `null` for a pair too long to compare in the page. */
export function against(newest: string, draft: string): DiffLine[] | null {
    const cells = newest.split('\n').length * draft.split('\n').length;
    return cells > MOST_CELLS ? null : diffLines(newest, draft);
}
