// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Button,
    DataTable,
    DataTableFacet,
    EmptyState,
    PageHeader,
    PageTabs,
    StatusBadge,
    useFormat,
    type DataTableColumn,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { CircleCheckIcon, CircleOffIcon, RotateCcwIcon, UserPlusIcon, XIcon } from 'lucide-react';
import { useState } from 'react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import {
    AssignDialog,
    SettleDialog,
    assigneeName,
    failureLabel,
    isMessageGone,
    isUnstored,
    stateTones,
} from '@/lib/failures';
import { runState } from '@/lib/runs';
import type { FailureState, FailureSummary, FailuresPage, Lane, Tab } from '@/types/failures';

type Filters = FailuresPage['filters'];

const lanes: readonly Lane[] = ['omop-etl', 'fhir-facade', 'hl7v2', 'change-feed', 'inbound', 'patient-record'];
const openStates: readonly FailureState[] = ['needs-mapping-change', 'waiting-to-retry', 'parked', 'needs-decision'];

/** The address of `tab` with `filters`. */
function address(tab: Tab, filters: Filters): [string, Record<string, string>] {
    return [
        '/failures',
        {
            ...(tab === 'open' ? {} : { tab }),
            ...(filters.lane ? { lane: filters.lane } : {}),
            ...(tab === 'open' && filters.state ? { state: filters.state } : {}),
            ...(filters.mapping ? { mapping: filters.mapping } : {}),
            page: String(filters.page),
            size: String(filters.size),
        },
    ];
}

/** The actions on the selected failures: Retry as the primary, Assign and Dismiss beside it. */
function SelectionActions({
    ids,
    page,
    onDone,
}: Readonly<{ ids: readonly number[]; page: FailuresPage; onDone: () => void }>) {
    const unstored = page.rows.some((row) => ids.includes(row.id) && isUnstored(row));
    const t = useConsoleMessages().failures;
    const [open, setOpen] = useState<'retry' | 'assign' | 'dismiss' | null>(null);
    const toggle = (action: 'retry' | 'assign' | 'dismiss') => (next: boolean) => setOpen(next ? action : null);
    return (
        <>
            <Button size="sm" onClick={() => setOpen('retry')}>
                <RotateCcwIcon aria-hidden="true" />
                {t.retry}
            </Button>
            <Button size="sm" variant="outline" onClick={() => setOpen('assign')}>
                <UserPlusIcon aria-hidden="true" />
                {t.assign}
            </Button>
            <Button size="sm" variant="outline" className="text-destructive" onClick={() => setOpen('dismiss')}>
                <XIcon aria-hidden="true" />
                {t.dismiss}
            </Button>
            <SettleDialog
                action="retry"
                ids={ids}
                open={open === 'retry'}
                onOpenChange={toggle('retry')}
                onDone={onDone}
            />
            <AssignDialog
                ids={ids}
                assignees={page.assignees}
                open={open === 'assign'}
                onOpenChange={toggle('assign')}
                onDone={onDone}
            />
            <SettleDialog
                action={!unstored ? 'dismiss' : ids.length === 1 ? 'settled' : 'some-unstored'}
                ids={ids}
                open={open === 'dismiss'}
                onOpenChange={toggle('dismiss')}
                onDone={onDone}
            />
        </>
    );
}

/** The failures queue: every record a lane could not map or deliver, by tab, newest seen first. */
export default function FailuresIndex({ queue }: Readonly<{ queue: FailuresPage | null }>) {
    const { failures: t, runs } = useConsoleMessages();
    const format = useFormat();
    const [chosen, setChosen] = useState<ReadonlySet<number>>(new Set());
    const tab = queue?.tab ?? 'open';
    setLayoutProps({
        crumbs: tab === 'open' ? [{ title: t.title }] : [{ title: t.title, href: '/failures' }, { title: t.tabs[tab] }],
    });

    if (queue === null) {
        return (
            <>
                <Head title={t.title} />
                <PageHeader title={t.title} description={t.description} />
                <EmptyState icon={<CircleOffIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            </>
        );
    }

    const { filters, counts } = queue;
    const visit = (next: Partial<Filters>) => {
        const [href, query] = address(tab, { ...filters, ...next });
        router.get(href, query, { preserveState: true });
    };
    const selected = queue.rows.filter((row) => chosen.has(row.id)).map((row) => row.id);
    const openColumns: DataTableColumn<FailureSummary>[] = [
        {
            id: 'first-seen',
            header: t.firstSeen,
            enableSorting: false,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => format.moment(row.original.first_seen),
        },
        {
            id: 'last-seen',
            header: t.lastSeen,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => format.moment(row.original.last_seen),
        },
        {
            id: 'tries',
            header: () => <span className="block text-right">{t.tries}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => (
                <span className="block text-right tabular-nums">{format.number(row.original.tries)}</span>
            ),
        },
        {
            id: 'assignee',
            header: t.assignee,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => (row.original.assignee ? assigneeName(row.original.assignee, queue.assignees) : ''),
        },
        {
            id: 'state',
            header: t.state,
            enableSorting: false,
            cell: ({ row }) => (
                <StatusBadge
                    tone={stateTones[row.original.state]}
                    className="max-sm:h-auto max-sm:text-left max-sm:whitespace-normal max-sm:wrap-normal"
                >
                    {t.states[row.original.state]}
                </StatusBadge>
            ),
        },
    ];
    const settledColumns: DataTableColumn<FailureSummary>[] =
        tab === 'open'
            ? []
            : [
                  {
                      id: 'settled-by',
                      header: t.settledBy[tab],
                      enableSorting: false,
                      meta: { phone: 'under' },
                      cell: ({ row }) => {
                          const settled = row.original.settled;
                          return [settled?.by ? assigneeName(settled.by, queue.assignees) : null, settled?.detail]
                              .filter(Boolean)
                              .join(', ');
                      },
                  },
                  {
                      id: 'settled-at',
                      header: t.settledAt,
                      enableSorting: false,
                      meta: { oneLine: true, phone: 'under' },
                      cell: ({ row }) =>
                          row.original.settled ? <span>{format.moment(row.original.settled.at)}</span> : '',
                  },
              ];
    const columns: DataTableColumn<FailureSummary>[] = [
        {
            id: 'failure',
            header: t.failure,
            enableSorting: false,
            cell: ({ row }) => (
                <div className="flex flex-col sm:min-w-56 gap-0.5">
                    <AppLink
                        href={`/failures/${row.original.id}`}
                        className="font-medium underline-offset-4 hover:underline"
                    >
                        {row.original.reason}
                    </AppLink>
                    <span className="font-mono text-xs text-muted-foreground">
                        {failureLabel(row.original.id)} ·{' '}
                        {isMessageGone(row.original) ? t.messageGone : <Names text={row.original.record} />}
                    </span>
                    {row.original.not_seen ? <span className="text-xs text-muted-foreground">{t.notSeen}</span> : null}
                </div>
            ),
        },
        {
            id: 'lane',
            header: t.lane,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => t.lanes[row.original.lane],
        },
        {
            id: 'mapping',
            header: t.mapping,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) =>
                row.original.mapping ? (
                    <span className="font-mono text-xs">
                        <Names text={row.original.mapping} />
                    </span>
                ) : (
                    ''
                ),
        },
        ...(tab === 'open' ? openColumns : settledColumns),
    ];
    const filtered = filters.lane !== null || filters.state !== null || filters.mapping !== null;

    return (
        <>
            <Head title={tab === 'open' ? t.title : `${t.title}: ${t.tabs[tab]}`} />
            <PageHeader title={t.title} description={t.description} />
            <PageTabs
                label={t.tabsLabel}
                tabs={[
                    ...(['open', 'resolved', 'dismissed'] as const).map((each) => ({
                        title: t.tabs[each],
                        href: each === 'open' ? '/failures' : `/failures?tab=${each}`,
                        isActive: each === tab,
                        count: format.number(counts[each]),
                    })),
                    { title: t.patients.tab, href: '/failures/patients', isActive: false },
                ]}
            />
            <DataTable
                caption={t.caption(format.number(queue.total))}
                columns={columns}
                rows={queue.rows}
                rowId={(row) => String(row.id)}
                page={{ index: filters.page - 1, size: filters.size, total: queue.total }}
                sorting={[]}
                onSortingChange={() => undefined}
                onPageChange={({ index, size }) => {
                    setChosen(new Set());
                    visit({ page: size === filters.size ? index + 1 : 1, size });
                }}
                optionalColumns={['last-seen', 'assignee']}
                rowActions={(row) => [{ id: 'open', label: t.open, href: `/failures/${row.id}` }]}
                empty={
                    <div className="flex flex-col items-center gap-2 py-8 text-center">
                        <CircleCheckIcon aria-hidden="true" className="size-6 text-muted-foreground" />
                        <p className="font-medium">{filtered ? t.none : t.empty[tab]}</p>
                        {filtered ? null : <p className="text-sm text-muted-foreground">{t.emptyLine[tab]}</p>}
                        {!filtered && tab === 'open' && queue.last_run ? (
                            <p className="text-sm">
                                {t.lastRun(
                                    runs.states[runState(queue.last_run)],
                                    format.moment(queue.last_run.started),
                                )}{' '}
                                <AppLink href={`/runs/${queue.last_run.id}`} className="underline underline-offset-4">
                                    {t.openRun}
                                </AppLink>
                            </p>
                        ) : null}
                    </div>
                }
                filters={
                    <div className="flex flex-wrap items-center gap-2">
                        <DataTableFacet
                            title={t.lane}
                            options={lanes.map((lane) => ({ value: lane, label: t.lanes[lane] }))}
                            selected={filters.lane ? [filters.lane] : []}
                            onChange={(picked) => visit({ lane: (picked.at(-1) as Lane) ?? null, page: 1 })}
                            clearLabel={t.clear}
                        />
                        {queue.mappings.length > 0 || filters.mapping ? (
                            <DataTableFacet
                                title={t.mapping}
                                options={queue.mappings.map((mapping) => ({ value: mapping, label: mapping }))}
                                selected={filters.mapping ? [filters.mapping] : []}
                                onChange={(picked) => visit({ mapping: picked.at(-1) ?? null, page: 1 })}
                                clearLabel={t.clear}
                            />
                        ) : null}
                        {tab === 'open' ? (
                            <DataTableFacet
                                title={t.state}
                                options={openStates.map((state) => ({ value: state, label: t.states[state] }))}
                                selected={filters.state ? [filters.state] : []}
                                onChange={(picked) =>
                                    visit({ state: (picked.at(-1) as FailureState) ?? null, page: 1 })
                                }
                                clearLabel={t.clear}
                            />
                        ) : null}
                    </div>
                }
                selection={
                    tab === 'open'
                        ? {
                              selected: selected.map(String),
                              onChange: (ids) => setChosen(new Set(ids.map(Number))),
                              label: (row) => t.selectRow(failureLabel(row.id)),
                              actions: (
                                  <SelectionActions ids={selected} page={queue} onDone={() => setChosen(new Set())} />
                              ),
                          }
                        : undefined
                }
            />
        </>
    );
}
