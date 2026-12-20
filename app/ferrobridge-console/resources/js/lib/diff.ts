// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** One line of a diff: kept, only in the expected text, or only in the output. */
export type DiffLine = { mark: ' ' | '-' | '+'; text: string };

/** JSON `text` laid out two spaces deep, in the order the bridge sent its keys; text that is no JSON as it is. */
export function pretty(text: string): string {
    try {
        return JSON.stringify(JSON.parse(text), null, 2);
    } catch {
        return text;
    }
}

/** `value` with every object's keys sorted, so two documents that differ only in key order lay out alike. */
function sorted(value: unknown): unknown {
    if (Array.isArray(value)) {
        return value.map(sorted);
    }
    if (value !== null && typeof value === 'object') {
        return Object.fromEntries(
            Object.entries(value as Record<string, unknown>)
                .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
                .map(([key, inner]) => [key, sorted(inner)]),
        );
    }
    return value;
}

/** JSON `text` laid out with its keys sorted, for a diff; text that is no JSON as it is. */
function canonical(text: string): string[] {
    try {
        return JSON.stringify(sorted(JSON.parse(text)), null, 2).split('\n');
    } catch {
        return text.split('\n');
    }
}

/** The line diff of `expected` against `output`, by their longest common subsequence of lines. */
export function diffLines(expected: string, output: string): DiffLine[] {
    const a = canonical(expected);
    const b = canonical(output);
    const width = b.length + 1;
    const common = new Uint32Array((a.length + 1) * width);
    const at = (i: number, j: number): number => common[i * width + j] ?? 0;
    for (let i = a.length - 1; i >= 0; i -= 1) {
        for (let j = b.length - 1; j >= 0; j -= 1) {
            common[i * width + j] = a[i] === b[j] ? at(i + 1, j + 1) + 1 : Math.max(at(i + 1, j), at(i, j + 1));
        }
    }
    const lines: DiffLine[] = [];
    let i = 0;
    let j = 0;
    while (i < a.length && j < b.length) {
        if (a[i] === b[j]) {
            lines.push({ mark: ' ', text: a[i] ?? '' });
            i += 1;
            j += 1;
        } else if (at(i + 1, j) >= at(i, j + 1)) {
            lines.push({ mark: '-', text: a[i] ?? '' });
            i += 1;
        } else {
            lines.push({ mark: '+', text: b[j] ?? '' });
            j += 1;
        }
    }
    for (; i < a.length; i += 1) {
        lines.push({ mark: '-', text: a[i] ?? '' });
    }
    for (; j < b.length; j += 1) {
        lines.push({ mark: '+', text: b[j] ?? '' });
    }
    return lines;
}

/** The lines of `text` as a block shows them, unmarked. */
export function plain(text: string): DiffLine[] {
    return pretty(text)
        .split('\n')
        .map((line) => ({ mark: ' ', text: line }));
}
