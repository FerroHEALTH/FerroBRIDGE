// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Button,
    ChartCard,
    DataTable,
    DataTableFacet,
    EmptyState,
    PageHeader,
    StatusBadge,
    useFormat,
    useLocale,
    type DataTableColumn,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { ClockIcon, PlayIcon } from 'lucide-react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { runState, shortId, took } from '@/lib/runs';
import type { RunKind, RunState, RunSummary, RunsPage } from '@/types/runs';

type Filters = RunsPage['filters'];

const kinds: readonly RunKind[] = ['compositions', 'fhir'];
const states: readonly RunState[] = ['finished', 'refusals'];

/** Run now: starts a run on the bridge, which goes back to this list with a notice. */
function RunNow() {
    const t = useConsoleMessages().runs;
    const [starting, setStarting] = useState(false);
    return (
        <Button
            disabled={starting}
            onClick={() =>
                router.post('/runs', {}, { onStart: () => setStarting(true), onFinish: () => setStarting(false) })
            }
        >
            <PlayIcon aria-hidden="true" />
            {t.runNow}
        </Button>
    );
}

/** The OMOP ETL runs the bridge keeps, newest first, with their rows and refusals per run. */
export default function RunsIndex({ runs }: Readonly<{ runs: RunsPage | null }>) {
    const t = useConsoleMessages();
    const r = t.runs;
    const format = useFormat();
    const locale = useLocale();
    setLayoutProps({ crumbs: [{ title: r.title }] });

    if (runs === null) {
        return (
            <>
                <Head title={r.title} />
                <PageHeader title={r.title} description={r.description} />
                <EmptyState icon={<ClockIcon aria-hidden="true" />} title={r.off} description={r.offLine} />
            </>
        );
    }
    if (runs.bars.length === 0) {
        return (
            <>
                <Head title={r.title} />
                <PageHeader title={r.title} description={r.description} primary={<RunNow />} />
                <EmptyState
                    icon={<ClockIcon aria-hidden="true" />}
                    title={r.empty}
                    description={r.emptyLine}
                    action={<RunNow />}
                />
            </>
        );
    }

    const { filters } = runs;
    const visit = (next: Partial<Filters>) => {
        const wanted = { ...filters, ...next };
        router.get(
            '/runs',
            { state: wanted.state ?? '', kind: wanted.kind ?? '', page: String(wanted.page) },
            { preserveState: true },
        );
    };
    const last = runs.bars.at(-1);
    const decimal = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
    const averageRows = format.number(Math.round(runs.bars.reduce((sum, bar) => sum + bar.rows, 0) / runs.bars.length));
    const averageRefused = decimal.format(runs.bars.reduce((sum, bar) => sum + bar.refused, 0) / runs.bars.length);

    const columns: DataTableColumn<RunSummary>[] = [
        {
            id: 'run',
            header: r.run,
            enableSorting: false,
            meta: { oneLine: true },
            cell: ({ row }) => (
                <AppLink href={`/runs/${row.original.id}`} className="font-mono underline">
                    {shortId(row.original.id)}
                </AppLink>
            ),
        },
        {
            id: 'kind',
            header: r.kind,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => r.kinds[row.original.kind],
        },
        {
            id: 'started',
            header: r.started,
            enableSorting: false,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => format.moment(row.original.started),
        },
        {
            id: 'took',
            header: r.took,
            enableSorting: false,
            meta: { phone: 'hide' },
            cell: ({ row }) => took(row.original, format.duration),
        },
        {
            id: 'read',
            header: () => <span className="block text-right">{r.read}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => (
                <span className="block text-right tabular-nums">{format.number(row.original.compositions.read)}</span>
            ),
        },
        {
            id: 'rows',
            header: () => <span className="block text-right">{r.rows}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => (
                <span className="block text-right tabular-nums">{format.number(row.original.rows)}</span>
            ),
        },
        {
            id: 'refused',
            header: () => <span className="block text-right">{r.refused}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => (
                <span className="block text-right tabular-nums">{format.number(row.original.refusals)}</span>
            ),
        },
        {
            id: 'state',
            header: r.state,
            enableSorting: false,
            meta: { oneLine: true },
            cell: ({ row }) => {
                const state = runState(row.original);
                return <StatusBadge tone={state === 'refusals' ? 'warn' : 'ok'}>{r.states[state]}</StatusBadge>;
            },
        },
    ];

    return (
        <>
            <Head title={r.title} />
            <PageHeader
                title={r.title}
                description={last ? r.lastRun(last.refused) : r.description}
                primary={<RunNow />}
            />
            <ChartCard
                title={r.perRun}
                description={r.average(averageRows, averageRefused)}
                kind="stacked-bars"
                data={runs.bars}
                xKey="started"
                series={[
                    { key: 'rows', label: r.rows },
                    { key: 'refused', label: r.refused },
                ]}
                summary={r.perRunSummary(runs.bars.length, averageRows, averageRefused)}
                timeAxis={{ tick: format.dayMonth, point: format.moment }}
            />
            <DataTable
                caption={r.caption(format.number(runs.total))}
                columns={columns}
                rows={runs.rows}
                rowId={(row) => row.id}
                page={{ index: filters.page - 1, size: 25, total: runs.total }}
                sorting={[]}
                onSortingChange={() => undefined}
                onPageChange={({ index }) => visit({ page: index + 1 })}
                rowActions={(row) => [{ id: 'open', label: r.open, href: `/runs/${row.id}` }]}
                empty={
                    <div className="flex flex-col items-center gap-2 py-8 text-center">
                        <ClockIcon aria-hidden="true" className="size-6 text-muted-foreground" />
                        <p className="font-medium">{r.none}</p>
                    </div>
                }
                filters={
                    <div className="flex flex-wrap items-center gap-2">
                        <DataTableFacet
                            title={r.state}
                            options={states.map((state) => ({ value: state, label: r.states[state] }))}
                            selected={filters.state ? [filters.state] : []}
                            onChange={(selected) => visit({ state: (selected.at(-1) as RunState) ?? null, page: 1 })}
                            clearLabel={r.clear}
                        />
                        <DataTableFacet
                            title={r.kind}
                            options={kinds.map((kind) => ({ value: kind, label: r.kinds[kind] }))}
                            selected={filters.kind ? [filters.kind] : []}
                            onChange={(selected) => visit({ kind: (selected.at(-1) as RunKind) ?? null, page: 1 })}
                            clearLabel={r.clear}
                        />
                    </div>
                }
            />
        </>
    );
}
