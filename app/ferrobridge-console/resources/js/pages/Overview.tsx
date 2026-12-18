// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    NeedsAttention,
    PageHeader,
    StatCards,
    StatusBadge,
    useFormat,
    type AttentionItem,
    type Tone,
} from '@ferrohealth/ui';
import { Head, setLayoutProps } from '@inertiajs/react';

import { useConsoleMessages } from '@/lang';
import type { Overview as OverviewDocument, State } from '@/types/overview';

/** A readiness state's tone. */
const tone: Record<State, Tone> = { up: 'ok', degraded: 'warn', down: 'bad' };

/** One lane's state: off, its listener up or down, or on. */
function laneState(
    lane: OverviewDocument['lanes'][number],
    words: ReturnType<typeof useConsoleMessages>['laneStates'],
): { tone: Tone; word: string } {
    if (!lane.enabled) {
        return { tone: 'neutral', word: words.off };
    }
    if (lane.up === false) {
        return { tone: 'bad', word: words.down };
    }
    return { tone: 'ok', word: lane.up ? words.up : words.on };
}

/** The overview: what needs the operator, the lanes, the running mappings and the connections. */
export default function Overview({ overview }: Readonly<{ overview: OverviewDocument }>) {
    const t = useConsoleMessages();
    const o = t.overview;
    const format = useFormat();
    setLayoutProps({ crumbs: [{ title: o.title }] });
    const { mappings, connections } = overview;
    const attention: AttentionItem[] = [
        ...connections.checks
            .filter((check) => check.state !== 'up')
            .map((check) => ({
                id: `check-${check.name}`,
                title: t.checks[check.name] ?? check.name,
                meta: o.connection,
                tone: tone[check.state],
                state: t.states[check.state],
                href: '/connections',
            })),
        ...(mappings.errors > 0
            ? [
                  {
                      id: 'mapping-errors',
                      title: o.mappingErrors(mappings.errors),
                      meta: o.mapping,
                      tone: 'bad' as const,
                      state: t.states.down,
                      href: '/mappings',
                  },
              ]
            : []),
        ...(mappings.warnings > 0
            ? [
                  {
                      id: 'mapping-warnings',
                      title: o.mappingWarnings(mappings.warnings),
                      meta: o.mapping,
                      tone: 'warn' as const,
                      state: t.states.degraded,
                      href: '/mappings',
                  },
              ]
            : []),
    ];
    const line = [
        attention.length > 0 ? o.attention(attention.length) : null,
        mappings.errors > 0 ? o.errors(mappings.errors) : o.compiles,
    ]
        .filter(Boolean)
        .join(' ');
    return (
        <>
            <Head title={o.title} />
            <PageHeader title={o.title} description={line} />
            <NeedsAttention items={attention} />
            <StatCards
                stats={[
                    {
                        id: 'mappings',
                        label: o.mappingsRunning,
                        value: format.number(mappings.fhirconnect + mappings.omocl),
                        line: o.mappingsLine(format.number(mappings.fhirconnect), format.number(mappings.omocl)),
                    },
                    {
                        id: 'connections',
                        label: o.connectionsUp,
                        value: o.connectionsLine(format.number(connections.up), format.number(connections.total)),
                    },
                ]}
            />
            <Card>
                <CardHeader>
                    <CardTitle>{o.lanes}</CardTitle>
                </CardHeader>
                <CardContent>
                    <ul className="divide-y">
                        {overview.lanes.map((lane) => {
                            const words = t.lanes[lane.name] ?? { name: lane.name, line: '' };
                            const state = laneState(lane, t.laneStates);
                            return (
                                <li key={lane.name} className="flex items-center gap-3 py-3">
                                    <div className="mr-auto flex min-w-0 flex-col">
                                        <span className="text-sm font-medium">{words.name}</span>
                                        <span className="text-sm text-muted-foreground">
                                            {lane.listen ? t.laneStates.listening(lane.listen) : words.line}
                                        </span>
                                    </div>
                                    <StatusBadge tone={state.tone}>{state.word}</StatusBadge>
                                </li>
                            );
                        })}
                    </ul>
                </CardContent>
            </Card>
        </>
    );
}
