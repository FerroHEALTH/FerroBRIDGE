// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Button,
    Card,
    CardContent,
    EmptyState,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { ChevronRightIcon, NetworkIcon, RefreshCwIcon } from 'lucide-react';
import { useState } from 'react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { checkTones, connectionPage } from '@/lib/connections';
import { named } from '@/lib/phone';
import type { ConnectionRow } from '@/types/connections';

/** Check all: runs every check of the bridge, which goes back to the list with a notice. */
function CheckAll() {
    const t = useConsoleMessages().connections;
    const [checking, setChecking] = useState(false);
    return (
        <Button
            disabled={checking}
            onClick={() =>
                router.post(
                    '/connections/check',
                    {},
                    { onStart: () => setChecking(true), onFinish: () => setChecking(false) },
                )
            }
        >
            <RefreshCwIcon aria-hidden="true" />
            {t.checkAll}
        </Button>
    );
}

/** Every system the bridge talks to or listens for, with today's calls and its last check. */
export default function ConnectionsIndex({ connections }: Readonly<{ connections: ConnectionRow[] }>) {
    const words = useConsoleMessages();
    const t = words.connections;
    const format = useFormat();
    setLayoutProps({ crumbs: [{ title: t.title }] });
    const attention = connections.filter((row) => row.checked && row.checked.state !== 'up').length;
    return (
        <>
            <Head title={t.title} />
            <PageHeader title={t.title} description={t.description(attention)} primary={<CheckAll />} />
            {connections.length === 0 ? (
                <EmptyState icon={<NetworkIcon aria-hidden="true" />} title={t.none} description={t.noneLine} />
            ) : (
                <Card>
                    <CardContent>
                        <Table>
                            <TableCaption className="sr-only">{t.caption}</TableCaption>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.connection}</TableHead>
                                    <TableHead phone="under">{t.direction}</TableHead>
                                    <TableHead phone="under">{t.usedBy}</TableHead>
                                    <TableHead phone="under">{t.today}</TableHead>
                                    <TableHead>{t.state}</TableHead>
                                    <TableHead phone="under">{t.checked}</TableHead>
                                    <TableHead>
                                        <span className="sr-only">{t.openColumn}</span>
                                    </TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {connections.map((row) => {
                                    const name = t.kinds[row.kind];
                                    const href = connectionPage(row.kind, row.id);
                                    const lanes = row.lanes.map((lane) => words.lanes[lane]?.name ?? lane).join(', ');
                                    const today = row.today === null ? '' : t.calls(format.number(row.today));
                                    const checked = row.checked ? format.shortTime(row.checked.at) : '';
                                    return (
                                        <TableRow key={row.id}>
                                            <TableCell
                                                under={[
                                                    { label: t.direction, value: t.directions[row.direction] },
                                                    { label: t.usedBy, value: lanes },
                                                    named(t.today, today),
                                                    named(t.checked, checked),
                                                ]}
                                            >
                                                <AppLink href={href} className="flex flex-col gap-0.5">
                                                    <span className="font-medium">{name}</span>
                                                    {row.address ? (
                                                        <span className="font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">
                                                            <Names text={row.address} />
                                                        </span>
                                                    ) : null}
                                                </AppLink>
                                            </TableCell>
                                            <TableCell phone="under">{t.directions[row.direction]}</TableCell>
                                            <TableCell phone="under">{lanes}</TableCell>
                                            <TableCell oneLine phone="under" className="tabular-nums">
                                                {today}
                                            </TableCell>
                                            <TableCell oneLine>
                                                {row.checked ? (
                                                    <StatusBadge tone={checkTones[row.checked.state]}>
                                                        {t.states[row.checked.state]}
                                                    </StatusBadge>
                                                ) : (
                                                    <StatusBadge tone="neutral">{t.states.unchecked}</StatusBadge>
                                                )}
                                            </TableCell>
                                            <TableCell oneLine phone="under" className="tabular-nums">
                                                {checked}
                                            </TableCell>
                                            <TableCell oneLine>
                                                <AppLink href={href} className="flex">
                                                    <span className="sr-only">{t.open(name)}</span>
                                                    <ChevronRightIcon aria-hidden="true" className="size-4" />
                                                </AppLink>
                                            </TableCell>
                                        </TableRow>
                                    );
                                })}
                            </TableBody>
                        </Table>
                    </CardContent>
                </Card>
            )}
        </>
    );
}
