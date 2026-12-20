// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Button,
    Checkbox,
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

import { useConsoleMessages } from '@/lang';
import { AssignDialog, SettleDialog, assigneeName, failureLabel, stateTones } from '@/lib/failures';
import type { FailureState, FailureSummary, FailuresPage, Lane, Tab } from '@/types/failures';

type Filters = FailuresPage['filters'];

const lanes: readonly Lane[] = ['omop-etl', 'fhir-facade', 'hl7v2', 'change-feed', 'inbound'];
const openStates: readonly FailureState[] = ['needs-mapping-change', 'waiting-to-retry', 'parked'];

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
function Selection({
    ids,
    page,
    onDone,
}: Readonly<{ ids: readonly number[]; page: FailuresPage; onDone: () => void }>) {
    const t = useConsoleMessages().failures;
    const format = useFormat();
    const [open, setOpen] = useState<'retry' | 'assign' | 'dismiss' | null>(null);
    const toggle = (action: 'retry' | 'assign' | 'dismiss') => (next: boolean) => setOpen(next ? action : null);
    return (
        <div
            className="flex flex-wrap items-center gap-2"
            role="group"
            aria-label={t.selected(format.number(ids.length))}
        >
            <span className="text-sm font-medium tabular-nums">{t.selected(format.number(ids.length))}</span>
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
                action="dismiss"
                ids={ids}
                open={open === 'dismiss'}
                onOpenChange={toggle('dismiss')}
                onDone={onDone}
            />
        </div>
    );
}

/** The failures queue: every record a lane could not map or deliver, by tab, newest seen first. */
export default function FailuresIndex({ queue }: Readonly<{ queue: FailuresPage | null }>) {
    const t = useConsoleMessages().failures;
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
    const choose = (ids: readonly number[], on: boolean) => {
        const next = new Set(chosen);
        for (const id of ids) {
            if (on) {
                next.add(id);
            } else {
                next.delete(id);
            }
        }
        setChosen(next);
    };
    const pageIds = queue.rows.map((row) => row.id);
    const allChosen = pageIds.length > 0 && selected.length === pageIds.length;

    const selectColumn: DataTableColumn<FailureSummary> = {
        id: 'select',
        header: () => (
            <Checkbox
                aria-label={t.selectPage}
                checked={allChosen}
                indeterminate={selected.length > 0 && !allChosen}
                onCheckedChange={(on) => choose(pageIds, on)}
            />
        ),
        enableSorting: false,
        cell: ({ row }) => (
            <Checkbox
                aria-label={t.selectRow(failureLabel(row.original.id))}
                checked={chosen.has(row.original.id)}
                onCheckedChange={(on) => choose([row.original.id], on)}
            />
        ),
    };
    const openColumns: DataTableColumn<FailureSummary>[] = [
        {
            id: 'first-seen',
            header: t.firstSeen,
            enableSorting: false,
            cell: ({ row }) => <span className="whitespace-nowrap">{format.moment(row.original.first_seen)}</span>,
        },
        {
            id: 'last-seen',
            header: t.lastSeen,
            enableSorting: false,
            cell: ({ row }) => <span className="whitespace-nowrap">{format.moment(row.original.last_seen)}</span>,
        },
        {
            id: 'tries',
            header: () => <span className="block text-right">{t.tries}</span>,
            enableSorting: false,
            cell: ({ row }) => (
                <span className="block text-right tabular-nums">{format.number(row.original.tries)}</span>
            ),
        },
        {
            id: 'assignee',
            header: t.assignee,
            enableSorting: false,
            cell: ({ row }) => (row.original.assignee ? assigneeName(row.original.assignee, queue.assignees) : ''),
        },
        {
            id: 'state',
            header: t.state,
            enableSorting: false,
            cell: ({ row }) => (
                <StatusBadge tone={stateTones[row.original.state]}>{t.states[row.original.state]}</StatusBadge>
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
                      cell: ({ row }) =>
                          row.original.settled ? (
                              <span className="whitespace-nowrap">{format.moment(row.original.settled.at)}</span>
                          ) : (
                              ''
                          ),
                  },
              ];
    const columns: DataTableColumn<FailureSummary>[] = [
        ...(tab === 'open' ? [selectColumn] : []),
        {
            id: 'failure',
            header: t.failure,
            enableSorting: false,
            cell: ({ row }) => (
                <div className="flex min-w-0 flex-col gap-0.5">
                    <AppLink
                        href={`/failures/${row.original.id}`}
                        className="font-medium underline-offset-4 hover:underline"
                    >
                        {row.original.reason}
                    </AppLink>
                    <span className="font-mono text-xs text-muted-foreground">
                        {failureLabel(row.original.id)} · {row.original.record}
                    </span>
                </div>
            ),
        },
        { id: 'lane', header: t.lane, enableSorting: false, cell: ({ row }) => t.lanes[row.original.lane] },
        {
            id: 'mapping',
            header: t.mapping,
            enableSorting: false,
            cell: ({ row }) => <span className="font-mono text-xs">{row.original.mapping ?? ''}</span>,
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
                tabs={(['open', 'resolved', 'dismissed'] as const).map((each) => ({
                    title: t.tabs[each],
                    href: each === 'open' ? '/failures' : `/failures?tab=${each}`,
                    isActive: each === tab,
                    count: format.number(counts[each]),
                }))}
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
                        {selected.length > 0 ? (
                            <Selection ids={selected} page={queue} onDone={() => setChosen(new Set())} />
                        ) : null}
                    </div>
                }
            />
        </>
    );
}
