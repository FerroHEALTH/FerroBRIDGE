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
    EmptyState,
    PageHeader,
    StatusBadge,
    buttonVariants,
    useFormat,
    type DataTableColumn,
    type PageSize,
    type Tone,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { FileTextIcon, RotateCwIcon } from 'lucide-react';
import { useState } from 'react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { fileHref } from '@/lib/mappings';
import type { Naming, Template, TemplateState } from '@/types/templates';

/** The tone each state of a template takes. */
const stateTones: Record<TemplateState, Tone> = {
    compiled: 'ok',
    warnings: 'warn',
    errors: 'bad',
    unavailable: 'bad',
    waiting: 'warn',
};

const states: readonly TemplateState[] = ['compiled', 'warnings', 'errors', 'unavailable', 'waiting'];

/** The mapping files that name the template, each linked to its page when the set lists it. */
function Namings({ title, namings }: Readonly<{ title: string; namings: readonly Naming[] }>) {
    if (namings.length === 0) {
        return null;
    }
    return (
        <section className="flex flex-col gap-2">
            <h3 className="text-xs font-medium text-muted-foreground">{title}</h3>
            <ul className="flex flex-col divide-y rounded-md border">
                {namings.map((naming) => (
                    <li key={naming.name} className="flex items-center justify-between gap-3 px-3 py-2 text-sm">
                        {naming.path ? (
                            <AppLink
                                href={fileHref('source', naming.path)}
                                className="min-w-0 font-medium [overflow-wrap:anywhere] underline-offset-4 hover:underline"
                            >
                                <Names text={naming.name} />
                            </AppLink>
                        ) : (
                            <span className="min-w-0 font-medium [overflow-wrap:anywhere]">
                                <Names text={naming.name} />
                            </span>
                        )}
                        <span className="shrink-0 font-mono text-xs text-muted-foreground">
                            {naming.targets.join(', ')}
                        </span>
                    </li>
                ))}
            </ul>
        </section>
    );
}

/** The panel beside the list: the picked template's archetypes and the files that name it. */
function TemplatePanel({ template }: Readonly<{ template: Template }>) {
    const t = useConsoleMessages().templates;
    const format = useFormat();
    const tryHref =
        template.state === 'unavailable'
            ? null
            : template.contexts.length > 0
              ? `/test?template=${encodeURIComponent(template.id)}`
              : template.mappings.length > 0
                ? `/test/to-omop?template=${encodeURIComponent(template.id)}`
                : null;
    const origin =
        template.source === 'cdr'
            ? t.fromCdr
            : template.source === 'directory'
              ? t.fromDirectory(template.file ?? '')
              : template.source === 'shipped'
                ? t.fromShipped
                : t.notRead;
    return (
        <Card className="self-start">
            <CardHeader>
                <p className="text-xs font-medium text-muted-foreground">{t.operationalTemplate}</p>
                <CardTitle className="font-mono [overflow-wrap:anywhere]">
                    <Names text={template.id} />
                </CardTitle>
                <CardDescription>{origin}</CardDescription>
                {template.held ? (
                    <p className="text-sm">{t.held[template.held.reason](format.moment(template.held.since))}</p>
                ) : null}
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                <section className="flex flex-col gap-2">
                    <h3 className="text-xs font-medium text-muted-foreground">{t.archetypes}</h3>
                    {template.archetypes.length === 0 ? (
                        <p className="text-sm text-muted-foreground">{t.noArchetypes}</p>
                    ) : (
                        <ul className="flex flex-col gap-1">
                            {template.archetypes.map((archetype) => (
                                <li key={archetype} className="font-mono text-xs [overflow-wrap:anywhere]">
                                    {archetype}
                                </li>
                            ))}
                        </ul>
                    )}
                </section>
                <Namings title={t.contextsNaming} namings={template.contexts} />
                <Namings title={t.omoclNaming} namings={template.mappings} />
                {tryHref ? (
                    <AppLink href={tryHref} className={buttonVariants({ variant: 'outline' })}>
                        {t.tryExample}
                    </AppLink>
                ) : null}
            </CardContent>
        </Card>
    );
}

/** The operational templates the running set compiled against, with the picked one beside the list. */
export default function TemplatesIndex({ templates }: Readonly<{ templates: Template[] }>) {
    const words = useConsoleMessages();
    const t = words.templates;
    const format = useFormat();
    setLayoutProps({ crumbs: [{ title: words.mappings.title, href: '/mappings' }, { title: t.title }] });
    const [text, setText] = useState('');
    const [state, setState] = useState<TemplateState | null>(null);
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const [picked, setPicked] = useState<string | null>(templates[0]?.id ?? null);
    const needle = text.trim().toLowerCase();
    const kept = templates.filter(
        (template) =>
            (needle === '' ||
                template.id.toLowerCase().includes(needle) ||
                template.archetypes.some((archetype) => archetype.toLowerCase().includes(needle))) &&
            (state === null || template.state === state),
    );
    const rows = kept.slice(page.index * page.size, (page.index + 1) * page.size);
    const selected = templates.find((template) => template.id === picked);
    const fetch = () => router.post('/mappings/reload', {}, { preserveScroll: true });
    const count = (value: number) => <span className="block text-right tabular-nums">{format.number(value)}</span>;
    const columns: DataTableColumn<Template>[] = [
        {
            id: 'template',
            header: t.template,
            enableSorting: false,
            cell: ({ row }) => (
                <button
                    type="button"
                    aria-pressed={row.original.id === picked}
                    onClick={() => setPicked(row.original.id)}
                    className="-mx-1 rounded px-1 text-left font-mono text-xs font-medium [overflow-wrap:anywhere] underline-offset-4 hover:underline aria-pressed:bg-muted aria-pressed:underline"
                >
                    <Names text={row.original.id} />
                </button>
            ),
        },
        {
            id: 'source',
            header: t.source,
            enableSorting: false,
            meta: { phone: 'under' },
            cell: ({ row }) => (row.original.source ? t.sources[row.original.source] : ''),
        },
        {
            id: 'archetypes',
            header: () => <span className="block text-right">{t.archetypes}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => count(row.original.archetypes.length),
        },
        {
            id: 'contexts',
            header: () => <span className="block text-right">{t.contexts}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => count(row.original.contexts.length),
        },
        {
            id: 'omocl',
            header: () => <span className="block text-right">{t.omocl}</span>,
            enableSorting: false,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => count(row.original.mappings.length),
        },
        {
            id: 'state',
            header: t.state,
            enableSorting: false,
            meta: { oneLine: true },
            cell: ({ row }) => (
                <StatusBadge tone={stateTones[row.original.state]}>{t.states[row.original.state]}</StatusBadge>
            ),
        },
    ];

    return (
        <>
            <Head title={t.title} />
            <PageHeader
                title={t.title}
                description={t.description}
                primary={
                    <Button onClick={fetch}>
                        <RotateCwIcon aria-hidden="true" />
                        {t.fetch}
                    </Button>
                }
            />
            {templates.length === 0 ? (
                <EmptyState icon={<FileTextIcon aria-hidden="true" />} title={t.empty} description={t.emptyLine} />
            ) : (
                <div className="grid grid-cols-[minmax(0,1fr)] gap-6 lg:grid-cols-[minmax(0,1fr)_25rem]">
                    <DataTable
                        caption={t.caption(format.number(kept.length))}
                        columns={columns}
                        rows={rows}
                        rowId={(row) => row.id}
                        page={{ ...page, total: kept.length }}
                        sorting={[]}
                        onSortingChange={() => undefined}
                        onPageChange={({ index, size }) => setPage({ index: size === page.size ? index : 0, size })}
                        search={{
                            kind: 'live',
                            value: text,
                            onChange: (value) => {
                                setText(value);
                                setPage({ ...page, index: 0 });
                            },
                            placeholder: t.filter,
                        }}
                        optionalColumns={['omocl']}
                        empty={
                            <div className="flex flex-col items-center gap-2 py-8 text-center">
                                <p className="font-medium">{t.none}</p>
                            </div>
                        }
                        filters={
                            <DataTableFacet
                                title={t.state}
                                options={states.map((each) => ({ value: each, label: t.states[each] }))}
                                selected={state ? [state] : []}
                                onChange={(chosen) => {
                                    setState((chosen.at(-1) as TemplateState) ?? null);
                                    setPage({ ...page, index: 0 });
                                }}
                                clearLabel={words.mappings.clear}
                            />
                        }
                    />
                    {selected ? <TemplatePanel template={selected} /> : null}
                </div>
            )}
        </>
    );
}
