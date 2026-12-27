// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DataTable,
    DataTableFacet,
    DefinitionList,
    PageHeader,
    PageTabs,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    type DataTableColumn,
    type MenuAction,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { CircleCheckIcon, RotateCwIcon } from 'lucide-react';
import { useState } from 'react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { fileHref, mappingName, stateTones } from '@/lib/mappings';
import type { Language, Listed, MappingState, MappingsPage, MappingsTab } from '@/types/mappings';

const states: readonly MappingState[] = ['running', 'warnings', 'errors', 'unused'];
const languages: readonly Language[] = ['fhirconnect', 'omocl', 'structuremap'];
const owners: readonly Listed['owner'][] = ['provisioned', 'console'];

/** The filters a reader picks in the browser; the bridge lists every file at once. */
type Filters = { text: string; state: MappingState | null; language: Language | null; owner: Listed['owner'] | null };

/** Whether `file` passes `filters`. */
function passes(file: Listed, filters: Filters): boolean {
    const text = filters.text.trim().toLowerCase();
    return (
        (text === '' || mappingName(file).toLowerCase().includes(text) || file.path.toLowerCase().includes(text)) &&
        (filters.state === null || file.state === filters.state) &&
        (filters.language === null || file.language === filters.language) &&
        (filters.owner === null || file.owner === filters.owner)
    );
}

/** The ⋯ menu of one file: open it, its program, and Edit unless it is provisioned. */
function fileActions(file: Listed, t: ReturnType<typeof useConsoleMessages>['mappings']): MenuAction[] {
    return [
        { id: 'open', label: t.open, href: fileHref('source', file.path) },
        { id: 'program', label: t.openProgram, href: fileHref('program', file.path) },
        ...(file.read_only ? [] : [{ id: 'edit', label: t.edit, href: fileHref('edit', file.path) }]),
    ];
}

/** A table of `files` the browser filters and pages, with the toolbar's search and facets. */
function FileTable({
    files,
    columns,
    caption,
    facets,
}: Readonly<{
    files: readonly Listed[];
    columns: DataTableColumn<Listed>[];
    caption: (shown: string) => string;
    facets: readonly ('state' | 'language' | 'owner')[];
}>) {
    const t = useConsoleMessages().mappings;
    const format = useFormat();
    const [filters, setFilters] = useState<Filters>({ text: '', state: null, language: null, owner: null });
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const kept = files.filter((file) => passes(file, filters));
    const rows = kept.slice(page.index * page.size, (page.index + 1) * page.size);
    const pick = (next: Partial<Filters>) => {
        setFilters({ ...filters, ...next });
        setPage({ ...page, index: 0 });
    };
    const filtered =
        filters.text !== '' || filters.state !== null || filters.language !== null || filters.owner !== null;
    return (
        <DataTable
            caption={caption(format.number(kept.length))}
            columns={columns}
            rows={rows}
            rowId={(row) => row.path}
            page={{ ...page, total: kept.length }}
            sorting={[]}
            onSortingChange={() => undefined}
            onPageChange={({ index, size }) => setPage({ index: size === page.size ? index : 0, size })}
            search={{ kind: 'live', value: filters.text, onChange: (text) => pick({ text }), placeholder: t.filter }}
            rowActions={(file) => fileActions(file, t)}
            empty={
                <div className="flex flex-col items-center gap-2 py-8 text-center">
                    <p className="font-medium">{filtered ? t.none : t.empty}</p>
                </div>
            }
            filters={
                <div className="flex flex-wrap items-center gap-2">
                    {facets.includes('state') ? (
                        <DataTableFacet
                            title={t.state}
                            options={states.map((state) => ({ value: state, label: t.states[state] }))}
                            selected={filters.state ? [filters.state] : []}
                            onChange={(picked) => pick({ state: (picked.at(-1) as MappingState) ?? null })}
                            clearLabel={t.clear}
                        />
                    ) : null}
                    {facets.includes('language') ? (
                        <DataTableFacet
                            title={t.language}
                            options={languages.map((language) => ({ value: language, label: t.languages[language] }))}
                            selected={filters.language ? [filters.language] : []}
                            onChange={(picked) => pick({ language: (picked.at(-1) as Language) ?? null })}
                            clearLabel={t.clear}
                        />
                    ) : null}
                    {facets.includes('owner') ? (
                        <DataTableFacet
                            title={t.owner}
                            options={owners.map((owner) => ({ value: owner, label: t.owners[owner] }))}
                            selected={filters.owner ? [filters.owner] : []}
                            onChange={(picked) => pick({ owner: (picked.at(-1) as Listed['owner']) ?? null })}
                            clearLabel={t.clear}
                        />
                    ) : null}
                </div>
            }
        />
    );
}

/** The check a file's diagnostics come to: its errors, else its warnings, else whether it loaded. */
function checkOf(file: Listed, t: ReturnType<typeof useConsoleMessages>['mappings']): [MappingState, string] {
    const errors = file.diagnostics.filter((diagnostic) => diagnostic.severity === 'error').length;
    const warnings = file.diagnostics.length - errors;
    if (errors > 0) {
        return ['errors', t.errorCount(errors)];
    }
    if (warnings > 0) {
        return ['warnings', t.warningCount(warnings)];
    }
    return file.state === 'unused' ? ['unused', t.states.unused] : ['running', t.compiles];
}

/** What the last load raised, file by file, with the load's facts. */
function DiagnosticsTab({ mappings }: Readonly<{ mappings: MappingsPage }>) {
    const t = useConsoleMessages().mappings;
    const format = useFormat();
    const { load, files } = mappings;
    const writable = new Set(files.filter((file) => !file.read_only).map((file) => file.path));
    return (
        <>
            <p className="text-sm text-muted-foreground">{t.diagnosticsLine}</p>
            {load.diagnostics.length === 0 ? (
                <div className="flex flex-col items-center gap-2 rounded-md border py-8 text-center">
                    <CircleCheckIcon aria-hidden="true" className="size-6 text-muted-foreground" />
                    <p className="font-medium">{t.noDiagnostics}</p>
                </div>
            ) : (
                <div className="rounded-md border">
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.severity}</TableHead>
                                <TableHead phone="under">{t.fileAndLine}</TableHead>
                                <TableHead phone="under">{t.code}</TableHead>
                                <TableHead>{t.message}</TableHead>
                                <TableHead>
                                    <span className="sr-only">{t.fix}</span>
                                </TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {load.diagnostics.map((diagnostic, index) => {
                                const place =
                                    diagnostic.line === null
                                        ? diagnostic.file
                                        : `${diagnostic.file}:${diagnostic.line}`;
                                const link = (
                                    <AppLink
                                        href={fileHref('source', diagnostic.file)}
                                        className="font-mono text-xs [overflow-wrap:anywhere] underline-offset-4 hover:underline"
                                    >
                                        <Names text={place} />
                                    </AppLink>
                                );
                                return (
                                    <TableRow
                                        key={`${diagnostic.file}-${diagnostic.line ?? 'none'}-${diagnostic.code}-${index}`}
                                    >
                                        <TableCell
                                            under={[
                                                { label: t.fileAndLine, value: link },
                                                {
                                                    label: t.code,
                                                    value: (
                                                        <code>
                                                            <Names text={diagnostic.code} />
                                                        </code>
                                                    ),
                                                },
                                            ]}
                                        >
                                            <StatusBadge tone={diagnostic.severity === 'error' ? 'bad' : 'warn'}>
                                                {t.severities[diagnostic.severity]}
                                            </StatusBadge>
                                        </TableCell>
                                        <TableCell phone="under">{link}</TableCell>
                                        <TableCell phone="under" className="font-mono text-xs">
                                            <Names text={diagnostic.code} />
                                        </TableCell>
                                        <TableCell className="sm:min-w-64">{diagnostic.message}</TableCell>
                                        <TableCell>
                                            {writable.has(diagnostic.file) ? (
                                                <AppLink
                                                    href={fileHref('edit', diagnostic.file)}
                                                    className="underline-offset-4 hover:underline"
                                                >
                                                    {t.fix}
                                                </AppLink>
                                            ) : null}
                                        </TableCell>
                                    </TableRow>
                                );
                            })}
                        </TableBody>
                    </Table>
                </div>
            )}
            <Card>
                <CardHeader>
                    <CardTitle>{t.lastLoad}</CardTitle>
                    <CardDescription>{load.revision ? t.revisionLine(load.revision) : t.noRevisions}</CardDescription>
                </CardHeader>
                <CardContent>
                    <DefinitionList
                        items={[
                            {
                                id: 'files',
                                label: t.filesRead,
                                value: format.number(load.counts.fhirconnect_files + load.counts.omocl_files),
                            },
                            {
                                id: 'programs',
                                label: t.programsCompiled,
                                value: t.ofContexts(
                                    format.number(load.counts.programs),
                                    format.number(load.counts.contexts),
                                ),
                            },
                            { id: 'templates', label: t.templatesChecked, value: format.number(load.counts.templates) },
                        ]}
                    />
                </CardContent>
            </Card>
        </>
    );
}

/** The running set's mappings: by mapping, the OMOCL ones, every file, and the last load's diagnostics. */
export default function MappingsIndex({ mappings }: Readonly<{ mappings: MappingsPage }>) {
    const t = useConsoleMessages().mappings;
    const format = useFormat();
    const { tab, files, load } = mappings;
    setLayoutProps({
        crumbs:
            tab === 'mappings' ? [{ title: t.title }] : [{ title: t.title, href: '/mappings' }, { title: t.tabs[tab] }],
    });
    const mapped = files.filter((file) => file.name !== undefined);
    const running = mapped.filter((file) => file.state === 'running' || file.state === 'warnings').length;
    const nameCell: DataTableColumn<Listed> = {
        id: 'mapping',
        header: t.mapping,
        enableSorting: false,
        cell: ({ row }) => (
            <div className="flex min-w-0 flex-col gap-0.5">
                <AppLink
                    href={fileHref('source', row.original.path)}
                    className="font-medium underline-offset-4 hover:underline"
                >
                    <Names text={mappingName(row.original)} />
                </AppLink>
                <span className="font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">
                    <Names text={row.original.path} />
                </span>
            </div>
        ),
    };
    const stateCell: DataTableColumn<Listed> = {
        id: 'state',
        header: t.state,
        enableSorting: false,
        cell: ({ row }) => (
            <StatusBadge tone={stateTones[row.original.state]}>{t.states[row.original.state]}</StatusBadge>
        ),
    };
    const listCell = (
        id: string,
        header: string,
        list: (file: Listed) => readonly string[],
    ): DataTableColumn<Listed> => ({
        id,
        header,
        enableSorting: false,
        meta: { phone: 'under' },
        cell: ({ row }) => {
            const listed = list(row.original).join(', ');
            return listed ? (
                <span className="font-mono text-xs sm:wrap-break-word">
                    <Names text={listed} />
                </span>
            ) : (
                ''
            );
        },
    });
    const tabs: MappingsTab[] = ['mappings', 'omocl', 'files', 'diagnostics'];
    const reload = () => router.post('/mappings/reload', {}, { preserveScroll: true });

    return (
        <>
            <Head title={tab === 'mappings' ? t.title : `${t.title}: ${t.tabs[tab]}`} />
            <PageHeader
                title={t.title}
                description={t.description(format.number(running), load.clean)}
                primary={
                    <Button onClick={reload}>
                        <RotateCwIcon aria-hidden="true" />
                        {t.reload}
                    </Button>
                }
                more={[
                    { id: 'new', label: t.newMapping, href: '/mappings/new' },
                    { id: 'import', label: t.import, href: '/versions?import' },
                ]}
            />
            <PageTabs
                label={t.tabsLabel}
                tabs={[
                    ...tabs.map((each) => ({
                        title: t.tabs[each],
                        href: each === 'mappings' ? '/mappings' : `/mappings/${each}`,
                        isActive: each === tab,
                        ...(each === 'diagnostics' && load.diagnostics.length > 0
                            ? { count: format.number(load.diagnostics.length) }
                            : {}),
                    })),
                    { title: t.templatesTab, href: '/templates', isActive: false },
                ]}
            />
            {tab === 'mappings' ? (
                <FileTable
                    files={mapped}
                    caption={t.mappingsCaption}
                    facets={['state', 'language', 'owner']}
                    columns={[
                        nameCell,
                        {
                            id: 'language',
                            header: t.language,
                            enableSorting: false,
                            meta: { phone: 'under' },
                            cell: ({ row }) => t.languages[row.original.language],
                        },
                        listCell('template', t.template, (file) => file.templates),
                        listCell('target', t.target, (file) => file.targets),
                        {
                            id: 'owner',
                            header: t.owner,
                            enableSorting: false,
                            meta: { phone: 'under' },
                            cell: ({ row }) => t.owners[row.original.owner],
                        },
                        stateCell,
                    ]}
                />
            ) : null}
            {tab === 'omocl' ? (
                <FileTable
                    files={mapped.filter((file) => file.language === 'omocl')}
                    caption={t.omoclCaption}
                    facets={['state']}
                    columns={[
                        nameCell,
                        listCell('template', t.template, (file) => file.templates),
                        listCell('table', t.omopTable, (file) => file.targets),
                        {
                            id: 'rows',
                            header: () => <span className="block text-right">{t.rowsLastRun}</span>,
                            enableSorting: false,
                            meta: { oneLine: true, phone: 'hide' },
                            cell: ({ row }) => (
                                <span className="block text-right tabular-nums">
                                    {row.original.rows_last_run === undefined
                                        ? ''
                                        : format.number(row.original.rows_last_run)}
                                </span>
                            ),
                        },
                        stateCell,
                    ]}
                />
            ) : null}
            {tab === 'files' ? (
                <>
                    <p className="text-sm text-muted-foreground">
                        {load.revision
                            ? t.filesLine(format.number(files.length), load.revision)
                            : t.filesLineNoRevision(format.number(files.length))}
                    </p>
                    <FileTable
                        files={files}
                        caption={t.filesCaption}
                        facets={['language', 'owner']}
                        columns={[
                            {
                                id: 'file',
                                header: t.file,
                                enableSorting: false,
                                cell: ({ row }) => (
                                    <AppLink
                                        href={fileHref('source', row.original.path)}
                                        className="font-mono text-xs [overflow-wrap:anywhere] underline-offset-4 hover:underline"
                                    >
                                        <Names text={row.original.path} />
                                    </AppLink>
                                ),
                            },
                            {
                                id: 'kind',
                                header: t.kind,
                                enableSorting: false,
                                meta: { phone: 'under' },
                                cell: ({ row }) =>
                                    row.original.kind
                                        ? `${t.languages[row.original.language]} ${row.original.kind}`
                                        : t.languages[row.original.language],
                            },
                            {
                                id: 'owner',
                                header: t.owner,
                                enableSorting: false,
                                meta: { phone: 'under' },
                                cell: ({ row }) => t.owners[row.original.owner],
                            },
                            {
                                id: 'check',
                                header: t.check,
                                enableSorting: false,
                                meta: { oneLine: true },
                                cell: ({ row }) => {
                                    const [state, label] = checkOf(row.original, t);
                                    return <StatusBadge tone={stateTones[state]}>{label}</StatusBadge>;
                                },
                            },
                        ]}
                    />
                </>
            ) : null}
            {tab === 'diagnostics' ? <DiagnosticsTab mappings={mappings} /> : null}
        </>
    );
}
