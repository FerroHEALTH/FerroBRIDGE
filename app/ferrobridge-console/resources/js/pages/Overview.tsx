// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    OverviewPage,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    buttonVariants,
    useFormat,
    useLocale,
    type AttentionItem,
    type OverviewStat,
    type Tone,
} from '@ferrohealth/ui';
import { Head, setLayoutProps } from '@inertiajs/react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { runState, runTones, shortId } from '@/lib/runs';
import type { AttentionState, Lane, OpenFailures, Overview as OverviewDocument } from '@/types/overview';
import type { RunSummary } from '@/types/runs';

type Words = ReturnType<typeof useConsoleMessages>;
type Format = ReturnType<typeof useFormat>;

/** The tone of each state an item can be in. */
const tones: Record<AttentionState, Tone> = {
    errors: 'bad',
    down: 'bad',
    warnings: 'warn',
    parked: 'warn',
    refusals: 'warn',
    'broken-off': 'bad',
    degraded: 'warn',
    'loses-values': 'bad',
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

/** One lane's state: off, its listener up or down, its parked events, or on. */
function laneState(lane: Lane, t: Words): { tone: Tone; word: string } {
    const words = t.laneStates;
    if (!lane.enabled) {
        return { tone: 'neutral', word: words.off };
    }
    if (lane.up === false) {
        return { tone: 'bad', word: words.down };
    }
    if ((lane.change_feed?.parked ?? 0) > 0) {
        return { tone: 'warn', word: t.overview.states.parked };
    }
    return { tone: 'ok', word: lane.up ? words.up : words.on };
}

/** The line under a lane's name: its listener, its change feed's consumers, or what it does. */
function laneLine(lane: Lane, t: Words): string {
    const words = t.laneStates;
    if (lane.listen) {
        return words.listening(lane.listen);
    }
    const feed = lane.change_feed;
    if (lane.enabled && feed) {
        return `${words.following(feed.following, feed.consumers)} · ${words.parked(feed.parked)}`;
    }
    return t.lanes[lane.name]?.line ?? '';
}

/** The hours the chart offers, the first the default. */
const periods = [24, 12, 6] as const;

/** The open failures as their stat card draws them, or the queue this bridge does not keep. */
function failuresStat(failures: OpenFailures | null, o: Words['overview'], format: Format): OverviewStat {
    if (failures === null) {
        return { id: 'failures', label: o.openFailures, value: o.failuresOff, line: o.failuresOffLine };
    }
    return {
        id: 'failures',
        label: o.openFailures,
        value: format.number(failures.open),
        line: failures.newest ? o.failuresNewest(format.moment(failures.newest)) : o.failuresNone,
    };
}

/** The records of today as their stat card draws them, against yesterday when the bridge kept it. */
function recordsStat(overview: OverviewDocument, o: Words['overview'], format: Format, locale: string): OverviewStat {
    const { today, yesterday } = overview;
    const records: OverviewStat = {
        id: 'records',
        label: o.recordsToday,
        value: format.number(today.mapped),
        line: yesterday
            ? o.recordsAgainst(format.number(today.refused), format.number(yesterday.mapped))
            : o.recordsLine(format.number(today.refused)),
    };
    if (yesterday && yesterday.mapped > 0 && today.mapped !== yesterday.mapped) {
        const change = Math.abs(today.mapped - yesterday.mapped) / yesterday.mapped;
        const percent = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(change * 100);
        records.trend =
            today.mapped > yesterday.mapped
                ? { direction: 'up', label: o.trendUp(percent) }
                : { direction: 'down', label: o.trendDown(percent) };
    }
    return records;
}

/** The FHIR facade, the OMOP ETL, the HL7 v2 listener and the change feed, each with its state and page. */
function LanesList({ lanes, t }: Readonly<{ lanes: Lane[]; t: Words }>) {
    return (
        <ul className="divide-y">
            {lanes.map((lane) => {
                const state = laneState(lane, t);
                return (
                    <li key={lane.name} className="flex items-center gap-3 py-3">
                        <div className="mr-auto flex min-w-0 flex-col">
                            <AppLink
                                href={lane.href}
                                className="text-sm font-medium text-link underline-offset-4 hover:underline"
                            >
                                {t.lanes[lane.name]?.name ?? lane.name}
                            </AppLink>
                            <span className="text-sm text-muted-foreground">{laneLine(lane, t)}</span>
                        </div>
                        <StatusBadge tone={state.tone}>{state.word}</StatusBadge>
                    </li>
                );
            })}
        </ul>
    );
}

/** The newest runs, each with when it started, the rows it wrote and how it ended. */
function RecentRuns({ runs, t, format }: Readonly<{ runs: RunSummary[]; t: Words; format: Format }>) {
    const r = t.runs;
    if (runs.length === 0) {
        return <p className="text-sm text-muted-foreground">{t.overview.noRuns}</p>;
    }
    return (
        <Table>
            <TableHeader>
                <TableRow>
                    <TableHead>{r.run}</TableHead>
                    <TableHead phone="under">{r.started}</TableHead>
                    <TableHead className="text-right">{r.rows}</TableHead>
                    <TableHead>{r.state}</TableHead>
                </TableRow>
            </TableHeader>
            <TableBody>
                {runs.map((run) => {
                    const state = runState(run);
                    return (
                        <TableRow key={run.id}>
                            <TableCell under={[{ label: r.started, value: format.moment(run.started) }]}>
                                <AppLink
                                    href={`/runs/${run.id}`}
                                    className="font-mono text-link underline-offset-4 hover:underline"
                                >
                                    {shortId(run.id)}
                                </AppLink>
                            </TableCell>
                            <TableCell oneLine phone="under">
                                {format.moment(run.started)}
                            </TableCell>
                            <TableCell oneLine className="text-right tabular-nums">
                                {run.progress === 'finished' ? format.number(run.rows) : ''}
                            </TableCell>
                            <TableCell oneLine>
                                <StatusBadge tone={runTones[state]}>{r.states[state]}</StatusBadge>
                            </TableCell>
                        </TableRow>
                    );
                })}
            </TableBody>
        </Table>
    );
}

/** The overview: four figures, what needs the operator, the records mapped per hour, the lanes and the newest runs. */
export default function Overview({
    overview,
    lanes,
    open_failures: failures,
    runs,
}: Readonly<{
    overview: OverviewDocument;
    lanes: Lane[];
    open_failures: OpenFailures | null;
    runs: RunSummary[] | null;
}>) {
    const t = useConsoleMessages();
    const o = t.overview;
    const format = useFormat();
    const locale = useLocale();
    const [hours, setHours] = useState<number>(24);
    setLayoutProps({ crumbs: [{ title: o.title }] });
    const { mappings, connections } = overview;
    const attention = overview.attention.map((item, index) => attentionItem(item, index, t, format.moment));
    const line = [
        attention.length > 0 ? o.attention(attention.length) : null,
        mappings.errors > 0 ? o.errors(mappings.errors) : o.compiles,
    ]
        .filter(Boolean)
        .join(' ');
    const shown = overview.hours.slice(-hours);
    return (
        <>
            <Head title={o.title} />
            <OverviewPage
                description={line}
                primary={
                    <AppLink href="/failures" className={buttonVariants()}>
                        {o.reviewFailures}
                    </AppLink>
                }
                stats={[
                    {
                        id: 'mappings',
                        label: o.mappingsRunning,
                        value: format.number(mappings.fhirconnect + mappings.omocl),
                        line: o.mappingsLine(format.number(mappings.fhirconnect), format.number(mappings.omocl)),
                    },
                    recordsStat(overview, o, format, locale),
                    failuresStat(failures, o, format),
                    {
                        id: 'connections',
                        label: o.connectionsUp,
                        value: o.connectionsLine(format.number(connections.up), format.number(connections.total)),
                        line: o.checkedAt(format.time(connections.checked)),
                    },
                ]}
                attention={{ items: attention, empty: o.quiet }}
                charts={[
                    {
                        title: o.perHour,
                        data: shown,
                        xKey: 'start',
                        series: [
                            { key: 'fhir', label: 'FHIR' },
                            { key: 'omop', label: 'OMOP' },
                            { key: 'hl7v2', label: 'HL7 v2' },
                        ],
                        summary: o.perHourSummary(
                            hours,
                            format.number(shown.reduce((sum, point) => sum + point.fhir, 0)),
                            format.number(shown.reduce((sum, point) => sum + point.omop, 0)),
                            format.number(shown.reduce((sum, point) => sum + point.hl7v2, 0)),
                        ),
                        periods: periods.map((count) => ({ value: String(count), label: o.hours(count) })),
                        period: String(hours),
                        onPeriodChange: (value) => setHours(Number(value)),
                        timeAxis: { tick: format.shortTime, point: format.moment },
                    },
                ]}
                details={{
                    status: { title: o.lanes, children: <LanesList lanes={lanes} t={t} /> },
                    table:
                        runs === null
                            ? undefined
                            : {
                                  title: o.recentRuns,
                                  link: { label: o.viewAllRuns, href: '/runs' },
                                  children: <RecentRuns runs={runs} t={t} format={format} />,
                              },
                }}
            />
        </>
    );
}
