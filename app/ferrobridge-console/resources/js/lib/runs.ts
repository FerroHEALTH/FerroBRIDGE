// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Tone } from '@ferrohealth/ui';

import type { Progress, RunState } from '@/types/runs';

/** Where a run stands: how far it came, and with refusals when it finished and refused a record. */
export function runState(run: Readonly<{ progress: Progress; refusals: number | readonly unknown[] }>): RunState {
    if (run.progress !== 'finished') {
        return run.progress;
    }
    const refused = typeof run.refusals === 'number' ? run.refusals : run.refusals.length;
    return refused > 0 ? 'refusals' : 'finished';
}

/** The tone each state of a run takes. */
export const runTones: Record<RunState, Tone> = {
    finished: 'ok',
    refusals: 'warn',
    running: 'info',
    broken_off: 'bad',
    never_ended: 'bad',
};

/** A run id as a list shows it: its first eight characters. */
export function shortId(id: string): string {
    return id.slice(0, 8);
}

/** How long a run took, written by `duration`; empty for a run with no end. */
export function took(
    run: Readonly<{ started: string; finished?: string | null }>,
    duration: (seconds: number) => string,
): string {
    const seconds = (Date.parse(run.finished ?? '') - Date.parse(run.started)) / 1000;
    return Number.isFinite(seconds) && seconds >= 0 ? duration(seconds) : '';
}
