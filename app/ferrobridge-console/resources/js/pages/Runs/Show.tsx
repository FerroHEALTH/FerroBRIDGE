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
    DefinitionList,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    buttonVariants,
    useFormat,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { DownloadIcon, RotateCcwIcon } from 'lucide-react';
import { useState } from 'react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { runState, runTones, shortId, took } from '@/lib/runs';
import type { Run } from '@/types/runs';

/** The retry of the run's refused records, which goes back to the runs list with a notice. */
function Retry({ run }: Readonly<{ run: Run }>) {
    const t = useConsoleMessages().run;
    const [starting, setStarting] = useState(false);
    return (
        <Button
            disabled={starting}
            onClick={() =>
                router.post(
                    `/runs/${run.id}/retry`,
                    {},
                    { onStart: () => setStarting(true), onFinish: () => setStarting(false) },
                )
            }
        >
            <RotateCcwIcon aria-hidden="true" />
            {t.retry(run.compositions.refused)}
        </Button>
    );
}

/** What a finished run reports: the records it refused and left out, the rows per table and the deletion check. */
function Report({ run }: Readonly<{ run: Run }>) {
    const r = useConsoleMessages().run;
    const record = run.kind === 'fhir' ? r.resource : r.composition;
    const n = useFormat().number;
    const tables = [...new Set([...Object.keys(run.rows), ...Object.keys(run.deletions.rows)])].sort();
    const leftOut = Object.entries(run.left_out ?? {});
    return (
        <>
            <Card>
                <CardHeader>
                    <CardTitle>{r.refusals}</CardTitle>
                </CardHeader>
                <CardContent>
                    {run.refusals.length === 0 ? (
                        <p className="text-sm text-muted-foreground">{r.noRefusals}</p>
                    ) : (
                        <Table>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{r.reason}</TableHead>
                                    <TableHead phone="under">{record}</TableHead>
                                    <TableHead phone="under">{r.mapping}</TableHead>
                                    <TableHead phone="under">{r.column}</TableHead>
                                    <TableHead phone="under">{r.element}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {run.refusals.map((refusal, index) => (
                                    <TableRow key={`${refusal.composition ?? refusal.resource ?? ''}-${index}`}>
                                        <TableCell
                                            under={[
                                                {
                                                    label: record,
                                                    value: (
                                                        <Names text={refusal.composition ?? refusal.resource ?? ''} />
                                                    ),
                                                },
                                                { label: r.mapping, value: <Names text={refusal.mapping ?? ''} /> },
                                                {
                                                    label: r.column,
                                                    value: (
                                                        <Names
                                                            text={[refusal.table, refusal.column]
                                                                .filter(Boolean)
                                                                .join('.')}
                                                        />
                                                    ),
                                                },
                                                { label: r.element, value: <Names text={refusal.element ?? ''} /> },
                                            ]}
                                        >
                                            {refusal.reason}
                                        </TableCell>
                                        <TableCell phone="under" className="font-mono">
                                            <Names text={refusal.composition ?? refusal.resource ?? ''} />
                                        </TableCell>
                                        <TableCell phone="under">
                                            <Names text={refusal.mapping ?? ''} />
                                        </TableCell>
                                        <TableCell phone="under" className="font-mono">
                                            <Names text={[refusal.table, refusal.column].filter(Boolean).join('.')} />
                                        </TableCell>
                                        <TableCell phone="under" className="font-mono">
                                            <Names text={refusal.element ?? ''} />
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    )}
                </CardContent>
            </Card>
            {leftOut.length === 0 ? null : (
                <Card>
                    <CardHeader>
                        <CardTitle>{r.leftOut}</CardTitle>
                        <CardDescription>{r.leftOutLine}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <Table>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{r.reason}</TableHead>
                                    <TableHead className="text-right">{r.records}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {leftOut.map(([reason, count]) => (
                                    <TableRow key={reason}>
                                        <TableCell>{reason}</TableCell>
                                        <TableCell oneLine className="text-right tabular-nums">
                                            {n(count)}
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    </CardContent>
                </Card>
            )}
            <div className="grid gap-4 lg:grid-cols-2">
                <Card>
                    <CardHeader>
                        <CardTitle>{r.tables}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        {tables.length === 0 ? (
                            <p className="text-sm text-muted-foreground">{r.noRows}</p>
                        ) : (
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{r.table}</TableHead>
                                        <TableHead className="text-right">{r.rows}</TableHead>
                                        <TableHead className="text-right">{r.removed}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {tables.map((table) => (
                                        <TableRow key={table}>
                                            <TableCell className="font-mono">
                                                <Names text={table} />
                                            </TableCell>
                                            <TableCell oneLine className="text-right tabular-nums">
                                                {n(run.rows[table] ?? 0)}
                                            </TableCell>
                                            <TableCell oneLine className="text-right tabular-nums">
                                                {n(run.deletions.rows[table] ?? 0)}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        )}
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{r.deletions}</CardTitle>
                        <CardDescription>{r.modes[run.deletions.mode]}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        {run.deletions.mode === 'swept' ? (
                            <DefinitionList
                                items={[
                                    { id: 'checked', label: r.checked, value: n(run.deletions.checked) },
                                    { id: 'extant', label: r.extant, value: n(run.deletions.extant) },
                                    { id: 'kept', label: r.kept, value: n(run.deletions.kept.length) },
                                    {
                                        id: 'removed',
                                        label: r.removedCompositions,
                                        value: n(run.deletions.removed.length),
                                    },
                                    { id: 'unknown', label: r.unknown, value: n(run.deletions.unknown.length) },
                                ]}
                            />
                        ) : null}
                    </CardContent>
                </Card>
            </div>
        </>
    );
}

/** One run whole: where it stands, and its report once it finished. */
export default function RunsShow({ run }: Readonly<{ run: Run }>) {
    const t = useConsoleMessages();
    const r = t.run;
    const format = useFormat();
    const title = r.title(shortId(run.id));
    setLayoutProps({ crumbs: [{ title: t.runs.title, href: '/runs' }, { title }] });
    const state = runState(run);
    const written = Object.values(run.rows).reduce((sum, rows) => sum + rows, 0);
    const n = format.number;
    return (
        <>
            <Head title={title} />
            <PageHeader
                title={title}
                description={
                    run.finished
                        ? r.description(t.runs.kinds[run.kind], format.moment(run.started), format.time(run.finished))
                        : r.since(t.runs.kinds[run.kind], format.moment(run.started))
                }
                primary={run.kind === 'compositions' && run.compositions.refused > 0 ? <Retry run={run} /> : undefined}
                secondary={
                    run.progress === 'finished' ? (
                        <a href={`/runs/${run.id}/report`} className={buttonVariants({ variant: 'outline' })} download>
                            <DownloadIcon aria-hidden="true" />
                            {r.report}
                        </a>
                    ) : undefined
                }
            />
            <Card>
                <CardHeader>
                    <CardTitle>
                        <StatusBadge tone={runTones[state]}>{t.runs.states[state]}</StatusBadge>
                    </CardTitle>
                </CardHeader>
                <CardContent>
                    {run.progress === 'finished' ? null : (
                        <p className="mb-4 text-sm">
                            {run.stopped ? `${r.stops[run.stopped]} ` : null}
                            {r.ends[run.progress]}
                        </p>
                    )}
                    <DefinitionList
                        items={[
                            ...(run.progress === 'finished'
                                ? [
                                      { id: 'read', label: r.read, value: n(run.compositions.read) },
                                      { id: 'rows', label: r.rows, value: n(written) },
                                      { id: 'skipped', label: r.skipped, value: n(run.compositions.skipped) },
                                      { id: 'refused', label: r.refused, value: n(run.compositions.refused) },
                                      { id: 'concept-zero', label: r.conceptZero, value: n(run.concept_zero) },
                                  ]
                                : []),
                            ...(run.finished ? [{ id: 'took', label: r.took, value: took(run, format.duration) }] : []),
                            ...(run.versions
                                ? [
                                      { id: 'software', label: r.software, value: run.versions.software },
                                      { id: 'cdm', label: r.cdm, value: run.versions.cdm },
                                      {
                                          id: 'vocabulary',
                                          label: r.vocabulary,
                                          value: run.versions.vocabulary ?? r.noRelease,
                                      },
                                      ...(run.versions.guide
                                          ? [{ id: 'guide', label: r.guide, value: run.versions.guide }]
                                          : []),
                                  ]
                                : []),
                            ...(run.retries
                                ? [
                                      {
                                          id: 'retries',
                                          label: r.retries,
                                          value: (
                                              <AppLink href={`/runs/${run.retries}`} className="font-mono underline">
                                                  {shortId(run.retries)}
                                              </AppLink>
                                          ),
                                      },
                                  ]
                                : []),
                        ]}
                    />
                </CardContent>
            </Card>
            {run.progress === 'finished' ? <Report run={run} /> : null}
        </>
    );
}
