// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    EmptyState,
    useFormat,
} from '@ferrohealth/ui';
import { CircleOffIcon } from 'lucide-react';

import { useConsoleMessages } from '@/lang';
import { FileFrame } from '@/lib/mappings';
import type { MappingProgram, Step } from '@/types/mappings';

/** What a step reads and writes, as one line: the source, an arrow and the target, then its detail. */
function stepLine(step: Step): string {
    const paths = [step.source, step.target].filter(Boolean).join(' → ');
    return [paths, step.detail].filter(Boolean).join(' · ');
}

/** What the running load compiled one mapping file to, step by step, with its facts. */
export default function MappingsProgram({ mapping }: Readonly<{ mapping: MappingProgram }>) {
    const m = useConsoleMessages();
    const t = m.mapping;
    const format = useFormat();
    const { file, program, revision } = mapping;
    if (program === null) {
        return (
            <FileFrame file={file} view="program">
                <EmptyState
                    icon={<CircleOffIcon aria-hidden="true" />}
                    title={t.noProgram}
                    description={t.noProgramLine}
                />
            </FileFrame>
        );
    }
    return (
        <FileFrame file={file} view="program">
            <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_20rem]">
                <Card className="min-w-0">
                    <CardHeader>
                        <CardTitle>{t.compiled}</CardTitle>
                        <CardDescription>{t.compiledLine}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <ol className="flex flex-col">
                            {program.steps.map((step, index) => (
                                <li
                                    key={`${index}-${step.operation}`}
                                    className="flex items-start gap-3 border-t py-2 first:border-t-0"
                                >
                                    <span className="w-6 shrink-0 text-right text-sm text-muted-foreground tabular-nums">
                                        {index + 1}
                                    </span>
                                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                                        <span className="text-sm font-medium">{t.operations[step.operation]}</span>
                                        <code className="text-xs text-muted-foreground [overflow-wrap:anywhere]">
                                            {stepLine(step)}
                                        </code>
                                    </span>
                                    {step.mapping ? <Badge variant="outline">{step.mapping}</Badge> : null}
                                </li>
                            ))}
                        </ol>
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{t.programFacts}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <DefinitionList
                            items={[
                                {
                                    id: 'source',
                                    label: t.sourceFile,
                                    value: <code className="[overflow-wrap:anywhere]">{program.path}</code>,
                                },
                                ...(file.owner === 'console' && revision
                                    ? [{ id: 'revision', label: t.revision, value: revision }]
                                    : []),
                                { id: 'compiled', label: t.compiledAt, value: format.moment(program.compiled) },
                                ...(program.targets.length > 0
                                    ? [
                                          {
                                              id: 'targets',
                                              label: m.mappings.target,
                                              value: <code>{program.targets.join(', ')}</code>,
                                          },
                                      ]
                                    : []),
                                { id: 'reads', label: t.reads, value: t.paths(program.facts.reads) },
                                { id: 'writes', label: t.writes, value: t.columns(program.facts.writes) },
                                { id: 'lookups', label: t.lookups, value: format.number(program.facts.lookups) },
                            ]}
                        />
                    </CardContent>
                </Card>
            </div>
        </FileFrame>
    );
}
