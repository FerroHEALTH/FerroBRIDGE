// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, setLayoutProps } from '@inertiajs/react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { CheckNow, ConfigFacts, checkTones } from '@/lib/connections';
import { named } from '@/lib/phone';
import type { Check, ConnectionDetail, Facts, OperationCalls } from '@/types/connections';

/** The line under the state: when the last check ran, and today's calls when the bridge counts them. */
function stateLine(
    checked: Check | undefined,
    calls: readonly OperationCalls[],
    t: ReturnType<typeof useConsoleMessages>['connection'],
    format: ReturnType<typeof useFormat>,
): string {
    const at = checked ? t.checkedAt(format.moment(checked.at)) : t.notChecked;
    if (calls.length === 0) {
        return at;
    }
    const total = calls.reduce((sum, call) => sum + call.calls, 0);
    const refused = calls.reduce((sum, call) => sum + call.refused, 0);
    return `${at}. ${t.summary(format.number(total), format.number(refused))}`;
}

/** One connection: its state, its keys of the running configuration, its last checks and today's calls. */
export default function ConnectionsShow({
    connection: detail,
    facts,
}: Readonly<{ connection: ConnectionDetail; facts: Facts }>) {
    const words = useConsoleMessages();
    const t = words.connection;
    const format = useFormat();
    const { connection, checks, calls } = detail;
    const title = words.connections.kinds[connection.kind];
    setLayoutProps({ crumbs: [{ title: words.connections.title, href: '/connections' }, { title }] });
    const lanes = (names: readonly string[]) => names.map((lane) => words.lanes[lane]?.name ?? lane).join(', ');
    return (
        <>
            <Head title={title} />
            <PageHeader
                title={title}
                description={words.connections.kindLines[connection.kind]}
                primary={<CheckNow id={connection.id} />}
            />
            <Card>
                <CardHeader>
                    <CardTitle>
                        {connection.checked ? (
                            <StatusBadge tone={checkTones[connection.checked.state]}>
                                {words.connections.states[connection.checked.state]}
                            </StatusBadge>
                        ) : (
                            <StatusBadge tone="neutral">{words.connections.states.unchecked}</StatusBadge>
                        )}
                    </CardTitle>
                    <CardDescription>{stateLine(connection.checked, calls, t, format)}</CardDescription>
                </CardHeader>
            </Card>
            <div className="grid gap-4 lg:grid-cols-2">
                <Card>
                    <CardHeader>
                        <CardTitle>{t.facts}</CardTitle>
                        <CardDescription>{facts.file ? t.factsFrom(facts.file) : t.factsNoFile}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <ConfigFacts entries={facts.entries} empty={t.noFacts} />
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{t.checks}</CardTitle>
                        <CardDescription>
                            {checks.length === 0 ? t.notChecked : t.checksLine(checks.length)}
                        </CardDescription>
                    </CardHeader>
                    {checks.length === 0 ? null : (
                        <CardContent>
                            <ul className="divide-y">
                                {checks.map((check) => (
                                    <li key={check.at} className="flex items-center gap-3 py-2 text-sm">
                                        <StatusBadge tone={checkTones[check.state]}>
                                            {words.connections.states[check.state]}
                                        </StatusBadge>
                                        <span className="tabular-nums">{format.time(check.at)}</span>
                                        <span className="ml-auto text-muted-foreground tabular-nums">
                                            {t.latency(format.number(check.latency_ms))}
                                        </span>
                                    </li>
                                ))}
                            </ul>
                        </CardContent>
                    )}
                </Card>
            </div>
            <Card>
                <CardHeader>
                    <CardTitle>{t.callsTitle}</CardTitle>
                    <CardDescription>{calls.length === 0 ? t.noCalls : t.callsLine}</CardDescription>
                </CardHeader>
                {calls.length === 0 ? null : (
                    <CardContent>
                        <Table>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.operation}</TableHead>
                                    <TableHead className="text-right">{t.callCount}</TableHead>
                                    <TableHead phone="under" className="text-right">
                                        {t.p95}
                                    </TableHead>
                                    <TableHead phone="under" className="text-right">
                                        {t.refused}
                                    </TableHead>
                                    <TableHead phone="under">{words.connections.usedBy}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {calls.map((call) => (
                                    <TableRow key={call.operation}>
                                        <TableCell
                                            under={[
                                                named(t.p95, t.latency(format.number(call.p95_ms))),
                                                named(t.refused, format.number(call.refused)),
                                                { label: words.connections.usedBy, value: lanes(call.lanes) },
                                            ]}
                                        >
                                            <span className="font-mono [overflow-wrap:anywhere]">
                                                <Names text={call.operation} />
                                            </span>
                                        </TableCell>
                                        <TableCell oneLine className="text-right tabular-nums">
                                            {format.number(call.calls)}
                                        </TableCell>
                                        <TableCell oneLine phone="under" className="text-right tabular-nums">
                                            {t.latency(format.number(call.p95_ms))}
                                        </TableCell>
                                        <TableCell oneLine phone="under" className="text-right tabular-nums">
                                            {format.number(call.refused)}
                                        </TableCell>
                                        <TableCell phone="under">{lanes(call.lanes)}</TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    </CardContent>
                )}
            </Card>
        </>
    );
}
