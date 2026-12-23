// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { against, newerThan, type Version } from './draft';

const opened: Version = { sha256: 'a'.repeat(64), source: 'grammar: opened\n' };
const theirs: Version = { sha256: 'b'.repeat(64), source: 'grammar: theirs\n' };

describe('the version a draft was started from', () => {
    it('is up to date while the file is the one that was opened', () => {
        expect(newerThan(opened, { ...opened })).toBeNull();
    });

    it('stays behind however often the page reloads, until the reader chooses', () => {
        const afterACheck = newerThan(opened, theirs);
        const afterARefusedSave = newerThan(opened, theirs);
        expect(afterACheck).toEqual(theirs);
        expect(afterARefusedSave).toEqual(theirs);
        expect(newerThan(theirs, theirs)).toBeNull();
    });

    it('is behind again when the file changes once more after a choice', () => {
        const again: Version = { sha256: 'c'.repeat(64), source: 'grammar: again\n' };
        expect(newerThan(theirs, again)).toEqual(again);
    });

    it('has nothing to be behind for a new file', () => {
        expect(newerThan(null, null)).toBeNull();
    });
});

describe('the newest text against the draft', () => {
    it('marks what each side alone holds', () => {
        expect(against('a\nb\n', 'a\nc\n')).toEqual([
            { mark: ' ', text: 'a' },
            { mark: '-', text: 'b' },
            { mark: '+', text: 'c' },
            { mark: ' ', text: '' },
        ]);
    });

    it('leaves a pair too long to compare to be shown apart', () => {
        const long = 'x\n'.repeat(3000);
        expect(against(long, long)).toBeNull();
    });
});
