// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    AppLink,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    CopyButton,
    DefinitionList,
    StatusBadge,
    useFormat,
    type Definition,
} from '@ferrohealth/ui';
import { CircleAlertIcon } from 'lucide-react';

import { useConsoleMessages } from '@/lang';
import { DiagnosticList, FileFrame, SourceLines, diagnosticPlace, stateTones } from '@/lib/mappings';
import type { MappingSource } from '@/types/mappings';

/** One mapping file's text with its line marks, its facts and its diagnostics. */
export default function MappingsSource({ mapping }: Readonly<{ mapping: MappingSource }>) {
    const m = useConsoleMessages();
    const t = m.mapping;
    const format = useFormat();
    const { file, source, revision } = mapping;
    const first = file.diagnostics.find((diagnostic) => diagnostic.severity === 'error');
    const lines = source.split('\n').length;
    const list = (values: readonly string[]) => <code className="[overflow-wrap:anywhere]">{values.join(', ')}</code>;
    const facts: Definition[] = [
        { id: 'owner', label: m.mappings.owner, value: m.mappings.owners[file.owner] },
        ...(file.owner === 'console' && revision
            ? [
                  {
                      id: 'revision',
                      label: t.revision,
                      value: (
                          <AppLink href={`/versions/${revision}`} className="underline-offset-4 hover:underline">
                              {t.revisionRunning(revision)}
                          </AppLink>
                      ),
                  },
              ]
            : []),
        {
            id: 'state',
            label: m.mappings.state,
            value: <StatusBadge tone={stateTones[file.state]}>{m.mappings.states[file.state]}</StatusBadge>,
        },
        ...(file.templates.length > 0
            ? [{ id: 'templates', label: m.mappings.template, value: list(file.templates) }]
            : []),
        ...(file.targets.length > 0 ? [{ id: 'targets', label: m.mappings.target, value: list(file.targets) }] : []),
        ...(file.used_by.length > 0 ? [{ id: 'used-by', label: t.usedBy, value: list(file.used_by) }] : []),
        ...(file.records_today === undefined
            ? []
            : [{ id: 'today', label: t.recordsToday, value: format.number(file.records_today) }]),
        ...(file.rows_last_run === undefined
            ? []
            : [{ id: 'rows', label: m.mappings.rowsLastRun, value: format.number(file.rows_last_run) }]),
        {
            id: 'sha256',
            label: 'SHA-256',
            value: <code className="text-xs [overflow-wrap:anywhere]">{file.sha256}</code>,
        },
    ];

    return (
        <FileFrame file={file} view="source">
            {first ? (
                <Alert variant="destructive">
                    <CircleAlertIcon aria-hidden="true" />
                    <AlertTitle>{t.notRunning}</AlertTitle>
                    <AlertDescription>
                        {diagnosticPlace(first, m.mappings)}: {first.message}
                    </AlertDescription>
                </Alert>
            ) : null}
            <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_20rem]">
                <Card className="min-w-0">
                    <CardHeader className="flex flex-row flex-wrap items-center gap-2">
                        <CardTitle className="font-mono text-sm">{file.path}</CardTitle>
                        <span className="text-sm text-muted-foreground">{t.lines(format.number(lines))}</span>
                        <span className="ml-auto">
                            <CopyButton text={source} label={t.copy} iconOnly />
                        </span>
                    </CardHeader>
                    <CardContent>
                        <SourceLines label={t.sourceLabel(file.path)} text={source} diagnostics={file.diagnostics} />
                    </CardContent>
                </Card>
                <div className="flex min-w-0 flex-col gap-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.facts}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <DefinitionList items={facts} />
                        </CardContent>
                    </Card>
                    <Card>
                        <CardHeader>
                            <CardTitle>{m.mappings.tabs.diagnostics}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            {file.diagnostics.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noDiagnostics}</p>
                            ) : (
                                <DiagnosticList diagnostics={file.diagnostics} />
                            )}
                        </CardContent>
                    </Card>
                </div>
            </div>
        </FileFrame>
    );
}
