// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    DataTable,
    DataTableFacet,
    EmptyState,
    PageHeader,
    PageTabs,
    useFormat,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { CircleCheckIcon, CircleOffIcon, InfoIcon } from 'lucide-react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { Names } from '@/lib/names';
import type { NoticeKind, NoticedPatient, PatientsToLookAt } from '@/types/failures';

const kinds: readonly NoticeKind[] = ['given-name', 'birth-date', 'patient', 'number', 'link', 'last-day'];

/** The registered patients an operator looks at: who can be another person, or one kind alone. */
export default function FailuresPatients({
    patients,
    kind,
}: Readonly<{ patients: PatientsToLookAt | null; kind: NoticeKind | null }>) {
    const { failures: f } = useConsoleMessages();
    const t = f.patients;
    const format = useFormat();
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    setLayoutProps({ crumbs: [{ title: f.title, href: '/failures' }, { title: t.tab }] });

    if (patients === null) {
        return (
            <>
                <Head title={t.title} />
                <PageHeader title={t.title} description={t.description} />
                <EmptyState icon={<CircleOffIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            </>
        );
    }

    const counted = (one: NoticeKind) =>
        patients.counts.filter((count) => count.kind === one).reduce((sum, count) => sum + count.patients, 0);
    const sources = patients.counts.filter((count) => count.kind === kind);
    const columns: DataTableColumn<NoticedPatient>[] = [
        {
            id: 'patient',
            header: t.patient,
            enableSorting: false,
            cell: ({ row }) => (
                <div className="flex flex-col gap-0.5 font-mono sm:min-w-56">
                    <span className="font-medium">
                        <Names text={row.original.entity} />
                    </span>
                    <span className="text-xs text-muted-foreground">
                        <Names text={row.original.tenant} />
                    </span>
                </div>
            ),
        },
        {
            id: 'why',
            header: t.why,
            enableSorting: false,
            cell: ({ row }) => row.original.kinds.map((one) => t.kinds[one]).join(', '),
        },
        {
            id: 'source',
            header: t.source,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => <Names text={row.original.source} />,
        },
        {
            id: 'seen-at',
            header: t.seenAt,
            enableSorting: false,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => format.moment(row.original.seen_at),
        },
    ];
    const start = page.index * page.size;
    return (
        <>
            <Head title={t.title} />
            <PageHeader title={t.title} description={t.description} />
            <PageTabs
                label={f.tabsLabel}
                tabs={[
                    ...(['open', 'resolved', 'dismissed'] as const).map((each) => ({
                        title: f.tabs[each],
                        href: each === 'open' ? '/failures' : `/failures?tab=${each}`,
                        isActive: false,
                    })),
                    { title: t.tab, href: '/failures/patients', isActive: true },
                ]}
            />
            <Alert>
                <InfoIcon aria-hidden="true" />
                <AlertTitle>{t.meaning[kind ?? 'another'].title}</AlertTitle>
                <AlertDescription>
                    <p>{t.meaning[kind ?? 'another'].todo}</p>
                    {sources.length > 0 ? (
                        <p>
                            {sources.map((count) => t.ofSource(count.source, format.number(count.patients))).join(', ')}
                        </p>
                    ) : null}
                </AlertDescription>
            </Alert>
            <DataTable
                caption={t.caption(format.number(patients.patients.length))}
                columns={columns}
                rows={patients.patients.slice(start, start + page.size)}
                rowId={(row) => `${row.source}/${row.tenant}/${row.entity}`}
                page={{ ...page, total: patients.patients.length }}
                sorting={[]}
                onSortingChange={() => undefined}
                onPageChange={setPage}
                empty={
                    <div className="flex flex-col items-center gap-2 py-8 text-center">
                        <CircleCheckIcon aria-hidden="true" className="size-6 text-muted-foreground" />
                        <p className="font-medium">{t.none}</p>
                    </div>
                }
                filters={
                    <DataTableFacet
                        title={t.why}
                        options={kinds.map((one) => ({ value: one, label: t.kinds[one], count: counted(one) }))}
                        selected={kind ? [kind] : []}
                        onChange={(picked) => {
                            const next = picked.at(-1);
                            router.get('/failures/patients', next ? { kind: next } : {});
                        }}
                        clearLabel={f.clear}
                    />
                }
            />
        </>
    );
}
