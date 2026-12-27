// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    DefinitionList,
    EmptyState,
    Label,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    Textarea,
    useFormat,
    type Tone,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { RssIcon } from 'lucide-react';
import { useState } from 'react';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import type { Consumer, ConsumerState, Events, Parked, Position } from '@/types/events';

const stateTones: Record<ConsumerState, Tone> = {
    starting: 'neutral',
    standby: 'neutral',
    following: 'ok',
    stalled: 'bad',
    switched_off: 'warn',
};

type Words = ReturnType<typeof useConsoleMessages>['changeFeed'];

/** A stream's position as the source names it. */
function place(position: Position, t: Words): string {
    return t.position(position.stream, position.at);
}

/** Replay of one parked event, with the reason the bridge records. */
function Replay({ consumer, parked }: Readonly<{ consumer: string; parked: Parked }>) {
    const words = useConsoleMessages();
    const t = words.changeFeed;
    const [open, setOpen] = useState(false);
    const [reason, setReason] = useState('');
    const [processing, setProcessing] = useState(false);
    const field = `replay-${consumer}-${parked.id}`;
    return (
        <>
            <Button
                variant="outline"
                size="sm"
                disabled={parked.replay_requested}
                aria-label={t.replayLabel(String(parked.id), consumer)}
                onClick={() => setOpen(true)}
            >
                {parked.replay_requested ? t.replayAsked : t.replay}
            </Button>
            <ConfirmDialog
                open={open}
                onOpenChange={setOpen}
                title={t.replayTitle(String(parked.id))}
                description={t.replayLine(consumer)}
                confirmLabel={t.replay}
                processing={processing || reason.trim() === ''}
                onConfirm={() =>
                    router.post(
                        `/connections/change-feed/${encodeURIComponent(consumer)}/parked/${parked.id}/replay`,
                        { reason: reason.trim() },
                        {
                            preserveScroll: true,
                            onStart: () => setProcessing(true),
                            onFinish: () => setProcessing(false),
                            onSuccess: () => {
                                setReason('');
                                setOpen(false);
                            },
                        },
                    )
                }
            >
                <div className="grid gap-2">
                    <Label htmlFor={field}>{words.failures.reasonField}</Label>
                    <Textarea
                        id={field}
                        value={reason}
                        maxLength={200}
                        required
                        aria-describedby={`${field}-hint`}
                        onChange={(event) => setReason(event.target.value)}
                    />
                    <p id={`${field}-hint`} className="text-sm text-muted-foreground">
                        {words.failures.reasonHint}
                    </p>
                </div>
            </ConfirmDialog>
        </>
    );
}

/** The newest failed pass over every consumer. */
function lastFailure(consumers: readonly Consumer[]): { consumer: string; at: string; cause: string } | null {
    let newest: { consumer: string; at: string; cause: string } | null = null;
    for (const consumer of consumers) {
        const error = consumer.last_error;
        if (error && (newest === null || error.at > newest.at)) {
            newest = { consumer: consumer.name, at: error.at, cause: error.cause };
        }
    }
    return newest;
}

/** The change feed: parked events with Replay, the consumers, the topology and the last failed pass. */
export default function ChangeFeedShow({ events }: Readonly<{ events: Events }>) {
    const words = useConsoleMessages();
    const t = words.changeFeed;
    const format = useFormat();
    setLayoutProps({ crumbs: [{ title: words.connections.title, href: '/connections' }, { title: t.title }] });
    const off = events.consumers.length === 0;
    const parked = events.consumers.flatMap((consumer) =>
        consumer.parked.map((each) => ({ consumer: consumer.name, parked: each })),
    );
    const failure = lastFailure(events.consumers);

    return (
        <>
            <Head title={t.title} />
            <PageHeader title={t.title} description={t.description} />
            {off ? (
                <EmptyState icon={<RssIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            ) : (
                <div className="flex flex-col gap-6">
                    <p className="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm text-muted-foreground">
                        <span className={parked.length > 0 ? 'text-bad' : undefined}>
                            {t.parkedCount(parked.length, format.number(parked.length))}
                        </span>
                        {[...new Set(events.consumers.map((consumer) => consumer.source))].map((source) => (
                            <span key={source}>{t.sources[source]}</span>
                        ))}
                        {events.topology ? (
                            <span>
                                {t.exchange}{' '}
                                <span className="font-mono text-foreground">{events.topology.exchange}</span>
                            </span>
                        ) : null}
                    </p>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.parked}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            {parked.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noParked}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.event}</TableHead>
                                            <TableHead className="hidden sm:table-cell">{t.consumer}</TableHead>
                                            <TableHead>{t.cause}</TableHead>
                                            <TableHead className="hidden text-right md:table-cell">
                                                {t.passes}
                                            </TableHead>
                                            <TableHead className="hidden md:table-cell">{t.parkedAt}</TableHead>
                                            <TableHead>
                                                <span className="sr-only">{t.action}</span>
                                            </TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {parked.map(({ consumer, parked: each }) => (
                                            <TableRow key={`${consumer}-${each.id}`}>
                                                <TableCell>
                                                    <span className="flex flex-col">
                                                        <span className="font-mono">{place(each.position, t)}</span>
                                                        <span className="text-xs text-muted-foreground sm:hidden">
                                                            {consumer}
                                                        </span>
                                                        <span className="text-xs text-muted-foreground md:hidden">
                                                            {format.moment(each.at)}
                                                        </span>
                                                    </span>
                                                </TableCell>
                                                <TableCell className="hidden sm:table-cell">{consumer}</TableCell>
                                                <TableCell>{each.cause}</TableCell>
                                                <TableCell
                                                    oneLine
                                                    className="hidden text-right tabular-nums md:table-cell"
                                                >
                                                    {format.number(each.attempts)}
                                                </TableCell>
                                                <TableCell oneLine className="hidden md:table-cell">
                                                    {format.moment(each.at)}
                                                </TableCell>
                                                <TableCell oneLine className="text-right">
                                                    <Replay consumer={consumer} parked={each} />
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
                            <CardTitle>{t.consumers}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.consumer}</TableHead>
                                        <TableHead className="hidden md:table-cell">{t.positionColumn}</TableHead>
                                        <TableHead className="hidden text-right sm:table-cell">{t.published}</TableHead>
                                        <TableHead className="hidden md:table-cell">{t.lastPublished}</TableHead>
                                        <TableHead>{t.state}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {events.consumers.map((consumer) => (
                                        <TableRow key={consumer.name}>
                                            <TableCell>
                                                <span className="flex flex-col">
                                                    <span>
                                                        <Names text={consumer.name} />
                                                    </span>
                                                    <span className="text-xs text-muted-foreground">
                                                        {t.reader(consumer.reader)}
                                                    </span>
                                                </span>
                                            </TableCell>
                                            <TableCell className="hidden font-mono text-xs md:table-cell">
                                                {consumer.positions.map((position) => place(position, t)).join(', ')}
                                            </TableCell>
                                            <TableCell oneLine className="hidden text-right tabular-nums sm:table-cell">
                                                {format.number(consumer.published)}
                                            </TableCell>
                                            <TableCell oneLine className="hidden md:table-cell">
                                                {consumer.last_published
                                                    ? format.moment(consumer.last_published)
                                                    : t.never}
                                            </TableCell>
                                            <TableCell oneLine>
                                                <StatusBadge tone={stateTones[consumer.state]}>
                                                    {t.states[consumer.state]}
                                                </StatusBadge>
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        </CardContent>
                    </Card>
                    <div className="grid gap-6 lg:grid-cols-2">
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.topology}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                {events.topology === null || events.topology.queues.length === 0 ? (
                                    <p className="text-sm text-muted-foreground">{t.noTopology}</p>
                                ) : (
                                    <Table>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.queue}</TableHead>
                                                <TableHead>{t.binding}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {events.topology.queues.map((queue) => (
                                                <TableRow key={queue.name}>
                                                    <TableCell className="font-mono">
                                                        <Names text={queue.name} />
                                                    </TableCell>
                                                    <TableCell className="font-mono">
                                                        <Names text={queue.binding} />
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
                                <CardTitle>{t.lastFailure}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                {failure === null ? (
                                    <p className="text-sm text-muted-foreground">{t.noFailure}</p>
                                ) : (
                                    <DefinitionList
                                        items={[
                                            { id: 'at', label: t.when, value: format.moment(failure.at) },
                                            { id: 'consumer', label: t.consumer, value: failure.consumer },
                                            { id: 'cause', label: t.cause, value: failure.cause },
                                        ]}
                                    />
                                )}
                            </CardContent>
                        </Card>
                    </div>
                </div>
            )}
        </>
    );
}
