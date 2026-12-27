// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    EmptyState,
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
import { Head, setLayoutProps } from '@inertiajs/react';
import { RadioTowerIcon } from 'lucide-react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { CheckNow, ConfigFacts, checkTones } from '@/lib/connections';
import { named } from '@/lib/phone';
import type { ConnectionDetail, Facts } from '@/types/connections';
import type { ConceptMaps, Today } from '@/types/hl7v2';

/** The HL7 v2 face: the listener's state, today's messages by type, its settings and its concept maps. */
export default function Hl7v2Show({
    today,
    maps,
    connection,
    facts,
}: Readonly<{ today: Today | null; maps: ConceptMaps | null; connection: ConnectionDetail | null; facts: Facts }>) {
    const words = useConsoleMessages();
    const t = words.hl7v2;
    const format = useFormat();
    setLayoutProps({ crumbs: [{ title: words.connections.title, href: '/connections' }, { title: t.title }] });
    const off = today === null;
    const checked = connection?.connection.checked;

    return (
        <>
            <Head title={t.title} />
            <PageHeader
                title={t.title}
                description={t.description}
                primary={off ? undefined : <CheckNow id="hl7v2-listener" />}
                secondary={
                    off ? undefined : (
                        <AppLink href="/test/hl7v2" className={buttonVariants({ variant: 'outline' })}>
                            {t.testMapping}
                        </AppLink>
                    )
                }
            />
            {off ? (
                <EmptyState icon={<RadioTowerIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            ) : (
                <div className="flex flex-col gap-6">
                    <p className="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm text-muted-foreground">
                        {checked ? (
                            <StatusBadge tone={checkTones[checked.state]}>
                                {words.connections.states[checked.state]}
                            </StatusBadge>
                        ) : (
                            <StatusBadge tone="neutral">{words.connections.states.unchecked}</StatusBadge>
                        )}
                        {connection?.connection.address ? (
                            <span className="font-mono text-foreground">{connection.connection.address}</span>
                        ) : null}
                        <span>{t.messagesToday(format.number(today.messages))}</span>
                        {today.refused > 0 ? (
                            <AppLink
                                href="/failures?lane=hl7v2"
                                className="text-bad underline-offset-4 hover:underline"
                            >
                                {t.refusedToday(format.number(today.refused))}
                            </AppLink>
                        ) : (
                            <span>{t.refusedToday(format.number(0))}</span>
                        )}
                    </p>
                    <div className="grid gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.today}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                {today.types.length === 0 ? (
                                    <p className="text-sm text-muted-foreground">{t.noMessages}</p>
                                ) : (
                                    <Table>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.message}</TableHead>
                                                <TableHead className="text-right">{t.accepted}</TableHead>
                                                <TableHead className="text-right">{t.refused}</TableHead>
                                                <TableHead className="hidden sm:table-cell">{t.last}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {today.types.map((each) => (
                                                <TableRow key={each.type ?? ''}>
                                                    <TableCell className="font-mono">{each.type ?? t.noType}</TableCell>
                                                    <TableCell oneLine className="text-right tabular-nums">
                                                        {format.number(each.accepted)}
                                                    </TableCell>
                                                    <TableCell oneLine className="text-right tabular-nums">
                                                        {each.refused > 0 ? (
                                                            <AppLink
                                                                href="/failures?lane=hl7v2"
                                                                className="text-bad underline-offset-4 hover:underline"
                                                            >
                                                                {format.number(each.refused)}
                                                            </AppLink>
                                                        ) : (
                                                            format.number(0)
                                                        )}
                                                    </TableCell>
                                                    <TableCell oneLine className="hidden sm:table-cell">
                                                        {each.last ? format.moment(each.last) : t.notSeen}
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
                                <CardTitle>{t.listener}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                <ConfigFacts entries={facts.entries} empty={t.noSettings} />
                            </CardContent>
                        </Card>
                    </div>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.maps}</CardTitle>
                            {maps ? (
                                <CardDescription>{t.countedSince(format.moment(maps.counted_since))}</CardDescription>
                            ) : null}
                        </CardHeader>
                        <CardContent>
                            {maps === null || maps.maps.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noMaps}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.map}</TableHead>
                                            <TableHead phone="under">{t.kind}</TableHead>
                                            <TableHead phone="under">{t.ends}</TableHead>
                                            <TableHead phone="under">{t.origin}</TableHead>
                                            <TableHead className="text-right">{t.rows}</TableHead>
                                            <TableHead phone="under" className="text-right">
                                                {t.messages}
                                            </TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {maps.maps.map((map) => {
                                            const ends = map.ends
                                                .map((end) => t.endsLine(end.source, end.target))
                                                .join('; ');
                                            return (
                                                <TableRow key={map.id}>
                                                    <TableCell
                                                        under={[
                                                            { label: t.kind, value: t.kinds[map.kind] },
                                                            { label: t.ends, value: <Names text={ends} /> },
                                                            { label: t.origin, value: t.origins[map.origin] },
                                                            named(t.messages, format.number(map.messages)),
                                                        ]}
                                                    >
                                                        <span className="flex min-w-0 flex-col">
                                                            <span className="font-mono [overflow-wrap:anywhere]">
                                                                <Names text={map.id} />
                                                            </span>
                                                            {map.title ? (
                                                                <span className="text-xs text-muted-foreground">
                                                                    {map.title}
                                                                </span>
                                                            ) : null}
                                                        </span>
                                                    </TableCell>
                                                    <TableCell phone="under">{t.kinds[map.kind]}</TableCell>
                                                    <TableCell phone="under">
                                                        <Names text={ends} />
                                                    </TableCell>
                                                    <TableCell phone="under">{t.origins[map.origin]}</TableCell>
                                                    <TableCell oneLine className="text-right tabular-nums">
                                                        {format.number(map.rows)}
                                                    </TableCell>
                                                    <TableCell
                                                        oneLine
                                                        phone="under"
                                                        className="text-right tabular-nums"
                                                    >
                                                        {format.number(map.messages)}
                                                    </TableCell>
                                                </TableRow>
                                            );
                                        })}
                                    </TableBody>
                                </Table>
                            )}
                        </CardContent>
                    </Card>
                </div>
            )}
        </>
    );
}
