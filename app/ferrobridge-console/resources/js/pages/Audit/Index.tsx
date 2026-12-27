// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    DataTable,
    DataTableDateRange,
    DataTableFacet,
    EmptyState,
    PageHeader,
    buttonVariants,
    useFormat,
    type DataTableColumn,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps, usePage } from '@inertiajs/react';
import { DownloadIcon, ShieldCheckIcon, ShieldOffIcon } from 'lucide-react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { assigneeName } from '@/lib/failures';
import { shownZone } from '@/lib/zone';
import type { AuditEntry, AuditFilters, AuditPage } from '@/types/audit';

/** The query of `filters` with its days in `zone`, as `/audit` and `/audit/export` read it. */
function query(filters: AuditFilters, zone: string, paged: boolean): Record<string, string> {
    return {
        ...(filters.days ? { from: filters.days.from, to: filters.days.to, zone } : {}),
        ...(filters.actor ? { actor: filters.actor } : {}),
        ...(filters.action ? { action: filters.action } : {}),
        ...(paged ? { page: String(filters.page), size: String(filters.size) } : {}),
    };
}

/** The action as the console words it, or the bridge's own name of an action it has no word for. */
function actionWord(action: string, words: Record<string, string | undefined>) {
    const word = words[action];
    return word ?? <code className="text-xs">{action}</code>;
}

/** The audit trail: every change an operator made and every sign-in, newest first. */
export default function AuditIndex({ trail }: Readonly<{ trail: AuditPage | null }>) {
    const t = useConsoleMessages().audit;
    const format = useFormat();
    const zone = shownZone(usePage().props.preferences);
    setLayoutProps({ crumbs: [{ title: t.title }] });

    if (trail === null) {
        return (
            <>
                <Head title={t.title} />
                <PageHeader title={t.title} description={t.description} />
                <EmptyState icon={<ShieldOffIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            </>
        );
    }

    const { filters } = trail;
    const visit = (next: Partial<AuditFilters>) =>
        router.get('/audit', query({ ...filters, ...next }, zone, true), { preserveState: true });
    const exported = new URLSearchParams(query(filters, zone, false)).toString();
    const columns: DataTableColumn<AuditEntry>[] = [
        {
            id: 'when',
            header: t.when,
            enableSorting: false,
            meta: { oneLine: true },
            cell: ({ row }) => <span className="tabular-nums">{format.moment(row.original.at)}</span>,
        },
        {
            id: 'actor',
            header: t.actor,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => assigneeName(row.original.actor, trail.actors),
        },
        {
            id: 'action',
            header: t.action,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => actionWord(row.original.action, t.actions),
        },
        {
            id: 'object',
            header: t.object,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) =>
                row.original.object ? (
                    <code className="text-xs sm:block sm:min-w-48">
                        <Names text={row.original.object} />
                    </code>
                ) : (
                    ''
                ),
        },
        {
            id: 'reason',
            header: t.reason,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => (
                <span className="text-muted-foreground sm:block sm:min-w-40">{row.original.reason ?? t.noReason}</span>
            ),
        },
    ];
    const filtered = filters.days !== null || filters.actor !== null || filters.action !== null;

    return (
        <>
            <Head title={t.title} />
            <PageHeader
                title={t.title}
                description={t.description}
                primary={
                    <a
                        href={exported ? `/audit/export?${exported}` : '/audit/export'}
                        className={buttonVariants({ variant: 'outline' })}
                        download
                    >
                        <DownloadIcon aria-hidden="true" />
                        {t.export}
                    </a>
                }
            />
            <DataTable
                caption={t.caption(format.number(trail.total))}
                columns={columns}
                rows={trail.rows}
                rowId={(row) => String(row.id)}
                page={{ index: filters.page - 1, size: filters.size, total: trail.total }}
                sorting={[]}
                onSortingChange={() => undefined}
                onPageChange={({ index, size }) => visit({ page: size === filters.size ? index + 1 : 1, size })}
                empty={
                    <div className="flex flex-col items-center gap-2 py-8 text-center">
                        <ShieldCheckIcon aria-hidden="true" className="size-6 text-muted-foreground" />
                        <p className="font-medium">{filtered ? t.none : t.empty}</p>
                        {filtered ? null : <p className="text-sm text-muted-foreground">{t.emptyLine}</p>}
                    </div>
                }
                filters={
                    <div className="flex flex-wrap items-center gap-2">
                        <DataTableFacet
                            title={t.actor}
                            options={trail.actors.map((actor) => ({
                                value: actor.subject,
                                label: assigneeName(actor.subject, trail.actors),
                            }))}
                            selected={filters.actor ? [filters.actor] : []}
                            onChange={(picked) => visit({ actor: picked.at(-1) ?? null, page: 1 })}
                            clearLabel={t.clear}
                        />
                        <DataTableFacet
                            title={t.action}
                            options={trail.actions.map((action) => ({
                                value: action,
                                label: t.actions[action] ?? action,
                            }))}
                            selected={filters.action ? [filters.action] : []}
                            onChange={(picked) => visit({ action: picked.at(-1) ?? null, page: 1 })}
                            clearLabel={t.clear}
                        />
                        <DataTableDateRange
                            title={t.days}
                            value={filters.days}
                            onChange={(days) => visit({ days, page: 1 })}
                            clearLabel={t.clear}
                        />
                    </div>
                }
            />
        </>
    );
}
