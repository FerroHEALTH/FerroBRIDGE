// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ChartCard,
    NeedsAttention,
    PageHeader,
    StatCards,
    StatusBadge,
    buttonVariants,
    useFormat,
    useLocale,
    type AttentionItem,
    type Stat,
    type Tone,
} from '@ferrohealth/ui';
import { Head, setLayoutProps } from '@inertiajs/react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { shortId } from '@/lib/runs';
import type { AttentionState, Lane, Overview as OverviewDocument } from '@/types/overview';

type Words = ReturnType<typeof useConsoleMessages>;

/** The tone of each state an item can be in. */
const tones: Record<AttentionState, Tone> = {
    errors: 'bad',
    down: 'bad',
    warnings: 'warn',
    parked: 'warn',
    refusals: 'warn',
    degraded: 'warn',
    waiting: 'info',
};

/** The console page of an operator resource the bridge names. */
function pageOf(resource: string): string {
    const path = resource.replace(/^\/operator/, '');
    if (path.startsWith('/etl/runs/')) {
        return path.replace('/etl/runs/', '/runs/');
    }
    if (path.startsWith('/mappings')) {
        return '/mappings';
    }
    if (path.startsWith('/revisions')) {
        return '/versions';
    }
    if (path.startsWith('/events')) {
        return '/connections/change-feed';
    }
    return '/connections';
}

/** One item of the bridge's attention list as the list draws it. */
function attentionItem(
    item: OverviewDocument['attention'][number],
    index: number,
    t: Words,
    moment: (iso: string) => string,
): AttentionItem {
    const o = t.overview;
    const subject =
        item.kind === 'connection'
            ? (t.checks[item.subject] ?? item.subject)
            : item.kind === 'run'
              ? shortId(item.subject)
              : item.subject;
    const kind = o.kinds[item.kind];
    return {
        id: `${item.kind}-${item.subject}-${index}`,
        title: o.items[item.state](subject, item.count),
        meta: item.since ? `${kind}, ${o.since(moment(item.since))}` : kind,
        tone: tones[item.state],
        state: o.states[item.state],
        href: pageOf(item.resource),
    };
}

/** One lane's state: off, its listener up or down, or on. */
function laneState(lane: Lane, words: Words['laneStates']): { tone: Tone; word: string } {
    if (!lane.enabled) {
        return { tone: 'neutral', word: words.off };
    }
    if (lane.up === false) {
        return { tone: 'bad', word: words.down };
    }
    return { tone: 'ok', word: lane.up ? words.up : words.on };
}

/** The hours the chart offers, the first the default. */
const periods = [24, 12, 6] as const;

/** The overview: what needs the operator, the lanes, the day's records and the records mapped per hour. */
export default function Overview({
    overview,
    lanes,
    failures,
}: Readonly<{ overview: OverviewDocument; lanes: Lane[]; failures: number | null }>) {
    const t = useConsoleMessages();
    const o = t.overview;
    const format = useFormat();
    const locale = useLocale();
    const [hours, setHours] = useState<number>(24);
    setLayoutProps({ crumbs: [{ title: o.title }] });
    const { mappings, connections, today, yesterday } = overview;
    const attention = overview.attention.map((item, index) => attentionItem(item, index, t, format.moment));
    const line = [
        attention.length > 0 ? o.attention(attention.length) : null,
        mappings.errors > 0 ? o.errors(mappings.errors) : o.compiles,
    ]
        .filter(Boolean)
        .join(' ');
    const shown = overview.hours.slice(-hours);
    const hour = new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' });
    const records: Stat = {
        id: 'records',
        label: o.recordsToday,
        value: format.number(today.mapped),
        line: o.recordsLine(format.number(today.refused)),
    };
    if (yesterday) {
        records.line = o.recordsAgainst(format.number(today.refused), format.number(yesterday.mapped));
    }
    if (yesterday && yesterday.mapped > 0 && today.mapped !== yesterday.mapped) {
        const change = Math.abs(today.mapped - yesterday.mapped) / yesterday.mapped;
        const percent = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(change * 100);
        records.trend =
            today.mapped > yesterday.mapped
                ? { direction: 'up', label: o.trendUp(percent) }
                : { direction: 'down', label: o.trendDown(percent) };
    }
    return (
        <>
            <Head title={o.title} />
            <PageHeader
                title={o.title}
                description={line}
                primary={
                    <AppLink href="/failures" className={buttonVariants()}>
                        {o.reviewFailures}
                    </AppLink>
                }
            />
            <div className="grid gap-4 lg:grid-cols-[3fr_2fr]">
                <NeedsAttention items={attention} title={o.needsAttention} />
                <Card>
                    <CardHeader>
                        <CardTitle>{o.lanes}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <ul className="divide-y">
                            {lanes.map((lane) => {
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
            </div>
            <StatCards
                stats={[
                    {
                        id: 'mappings',
                        label: o.mappingsRunning,
                        value: format.number(mappings.fhirconnect + mappings.omocl),
                        line: o.mappingsLine(format.number(mappings.fhirconnect), format.number(mappings.omocl)),
                    },
                    records,
                    ...(failures === null
                        ? []
                        : [{ id: 'failures', label: o.openFailures, value: format.number(failures) }]),
                    {
                        id: 'connections',
                        label: o.connectionsUp,
                        value: o.connectionsLine(format.number(connections.up), format.number(connections.total)),
                        line: o.checkedAt(format.time(connections.checked)),
                    },
                ]}
            />
            <ChartCard
                title={o.perHour}
                data={shown}
                xKey="start"
                series={[
                    { key: 'fhir', label: 'FHIR' },
                    { key: 'omop', label: 'OMOP' },
                ]}
                summary={o.perHourSummary(
                    hours,
                    format.number(shown.reduce((sum, point) => sum + point.fhir, 0)),
                    format.number(shown.reduce((sum, point) => sum + point.omop, 0)),
                )}
                periods={periods.map((count) => ({ value: String(count), label: o.hours(count) }))}
                period={String(hours)}
                onPeriodChange={(value) => setHours(Number(value))}
                formatX={(start) => hour.format(new Date(start))}
            />
        </>
    );
}
