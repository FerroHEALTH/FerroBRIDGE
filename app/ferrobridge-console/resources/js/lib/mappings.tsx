// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { AppLink, PageHeader, PageTabs, buttonVariants, type Tone } from '@ferrohealth/ui';
import { Head, setLayoutProps } from '@inertiajs/react';
import { PencilIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { useConsoleMessages } from '@/lang';
import type { Diagnostic, Listed, MappingState } from '@/types/mappings';

/** The tone each state of a mapping file takes. */
export const stateTones: Record<MappingState, Tone> = {
    running: 'ok',
    warnings: 'warn',
    errors: 'bad',
    unused: 'neutral',
};

/** The name a file goes by: the `metadata.name` its header declares, or its path. */
export function mappingName(file: Listed): string {
    return file.name ?? file.path;
}

/** The address of one of a file's pages. */
export function fileHref(view: 'flow' | 'source' | 'program' | 'edit', path: string): string {
    return `/mappings/${view}/${path}`;
}

/** A diagnostic's place: its line when it has one. */
export function diagnosticPlace(diagnostic: Diagnostic, t: ReturnType<typeof useConsoleMessages>['mappings']): string {
    const severity = t.severities[diagnostic.severity];
    return diagnostic.line === null ? severity : t.atLine(severity, diagnostic.line);
}

/** The worst severity the diagnostics raise on each line. */
function marks(diagnostics: readonly Diagnostic[]): Map<number, Diagnostic['severity']> {
    const marked = new Map<number, Diagnostic['severity']>();
    for (const diagnostic of diagnostics) {
        if (diagnostic.line !== null && marked.get(diagnostic.line) !== 'error') {
            marked.set(diagnostic.line, diagnostic.severity);
        }
    }
    return marked;
}

/**
 * A mapping file's text, line by line with its numbers, each line a diagnostic names marked in the
 * tone of its worst severity. The block scrolls as a focusable region named by `label`.
 */
export function SourceLines({
    label,
    text,
    diagnostics,
}: Readonly<{ label: string; text: string; diagnostics: readonly Diagnostic[] }>) {
    const marked = marks(diagnostics);
    const lines = text.split('\n');
    return (
        <section
            aria-label={label}
            tabIndex={0}
            className="max-h-[36rem] overflow-auto rounded-md border bg-muted/30 py-2 font-mono text-xs leading-5"
        >
            <ol className="min-w-max">
                {lines.map((line, index) => {
                    const number = index + 1;
                    const mark = marked.get(number);
                    const tone =
                        mark === 'error'
                            ? 'border-bad bg-bad-ground'
                            : mark === 'warning'
                              ? 'border-warn bg-warn-ground'
                              : 'border-transparent';
                    return (
                        <li key={number} className={`flex border-l-2 pr-4 ${tone}`}>
                            <span
                                aria-hidden="true"
                                className="w-12 shrink-0 select-none pr-3 text-right text-muted-foreground"
                            >
                                {number}
                            </span>
                            <span className="whitespace-pre">{line === '' ? ' ' : line}</span>
                        </li>
                    );
                })}
            </ol>
        </section>
    );
}

/** The diagnostics of one file, each with its place and code. */
export function DiagnosticList({ diagnostics }: Readonly<{ diagnostics: readonly Diagnostic[] }>) {
    const t = useConsoleMessages().mappings;
    return (
        <ul className="flex flex-col gap-3">
            {diagnostics.map((diagnostic, index) => (
                <li key={`${diagnostic.code}-${diagnostic.line ?? 'none'}-${index}`} className="flex gap-2 text-sm">
                    <span
                        aria-hidden="true"
                        className={`mt-1.5 size-2 shrink-0 rounded-full ${diagnostic.severity === 'error' ? 'bg-bad' : 'bg-warn'}`}
                    />
                    <span className="flex min-w-0 flex-col">
                        <span className="font-medium">
                            {diagnosticPlace(diagnostic, t)} · <code className="text-xs">{diagnostic.code}</code>
                        </span>
                        <span className="text-muted-foreground [overflow-wrap:anywhere]">{diagnostic.message}</span>
                    </span>
                </li>
            ))}
        </ul>
    );
}

/** The head of a mapping file's pages: its name, what it is, Edit, and the Flow, Source and Program tabs. */
export function FileFrame({
    file,
    view,
    children,
}: Readonly<{ file: Listed; view: 'flow' | 'source' | 'program'; children: ReactNode }>) {
    const m = useConsoleMessages();
    const t = m.mapping;
    const name = mappingName(file);
    setLayoutProps({ crumbs: [{ title: m.mappings.title, href: '/mappings' }, { title: name }] });
    return (
        <>
            <Head title={view === 'source' ? name : `${name}: ${view === 'flow' ? t.flow : t.program}`} />
            <PageHeader
                title={name}
                description={t.line(m.mappings.languages[file.language], file.read_only)}
                primary={
                    file.read_only ? undefined : (
                        <AppLink href={fileHref('edit', file.path)} className={buttonVariants()}>
                            <PencilIcon aria-hidden="true" />
                            {t.edit}
                        </AppLink>
                    )
                }
            />
            <PageTabs
                label={t.tabs}
                tabs={[
                    { title: t.flow, href: fileHref('flow', file.path), isActive: view === 'flow' },
                    { title: t.source, href: fileHref('source', file.path), isActive: view === 'source' },
                    { title: t.program, href: fileHref('program', file.path), isActive: view === 'program' },
                ]}
            />
            {children}
        </>
    );
}
