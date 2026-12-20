// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Badge, Button, DefinitionList, type Tone } from '@ferrohealth/ui';
import { router } from '@inertiajs/react';
import { RefreshCwIcon } from 'lucide-react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import type { CheckState, ConfigValue, ConnectionKind, Entry } from '@/types/connections';

type Words = ReturnType<typeof useConsoleMessages>;

/** The tone each state a check found takes. */
export const checkTones: Record<CheckState, Tone> = { up: 'ok', degraded: 'warn', down: 'bad' };

/** The console page of a connection: the OMOP database has its own, every other the common one. */
export function connectionPage(kind: ConnectionKind, id: string): string {
    return kind === 'omop-database' ? '/connections/omop' : `/connections/${encodeURIComponent(id)}`;
}

/** The text of a configuration value: a secret by its state alone, never a value. */
export function valueText(value: ConfigValue, t: Words['connection']): string {
    switch (value.kind) {
        case 'string':
            return value.value;
        case 'integer':
        case 'float':
            return String(value.value);
        case 'boolean':
            return value.value ? t.yes : t.no;
        case 'list':
            return value.value.map((item) => valueText(item, t)).join(', ');
        case 'table':
            return Object.entries(value.value)
                .map(([key, item]) => `${key} = ${valueText(item, t)}`)
                .join(', ');
        case 'secret':
            switch (value.value.state) {
                case 'set':
                    return t.secret.set;
                case 'file':
                    return t.secret.file(value.value.path);
                case 'unset':
                    return t.secret.unset;
            }
    }
}

/** Keys of the running configuration as facts: the key, its value and where the value came from. */
export function ConfigFacts({ entries, empty }: Readonly<{ entries: readonly Entry[]; empty: string }>) {
    const t = useConsoleMessages().connection;
    if (entries.length === 0) {
        return <p className="text-sm text-muted-foreground">{empty}</p>;
    }
    return (
        <DefinitionList
            items={entries.map((entry) => ({
                id: entry.key,
                label: entry.key,
                value: <span className="font-mono break-all">{valueText(entry.value, t)}</span>,
                aside: <Badge variant="outline">{t.sources[entry.source]}</Badge>,
            }))}
        />
    );
}

/** Check now: runs the bridge's check of the connection `id`, which goes back to its page with a notice. */
export function CheckNow({ id }: Readonly<{ id: string }>) {
    const t = useConsoleMessages().connection;
    const [checking, setChecking] = useState(false);
    return (
        <Button
            disabled={checking}
            onClick={() =>
                router.post(
                    `/connections/${encodeURIComponent(id)}/check`,
                    {},
                    { onStart: () => setChecking(true), onFinish: () => setChecking(false) },
                )
            }
        >
            <RefreshCwIcon aria-hidden="true" />
            {checking ? t.checking : t.checkNow}
        </Button>
    );
}
