// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    DefinitionList,
    EmptyState,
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
    type Definition,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { FlaskConicalIcon, PlayIcon } from 'lucide-react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { plain } from '@/lib/diff';
import { TestTabs, TextBlock } from '@/lib/test';
import type { Hl7v2Ran, Hl7v2Test, Hl7v2Transformed } from '@/types/test';

/** The badge that names what the dry run answered. */
function Verdict({ ran }: Readonly<{ ran: Hl7v2Ran }>) {
    const t = useConsoleMessages().test;
    if (ran.kind === 'bad-sample') {
        return <StatusBadge tone="bad">{t.refused}</StatusBadge>;
    }
    const refused = ran.detail.refused;
    return refused ? (
        <StatusBadge tone="bad">{t.hl7v2.rejected(refused.code)}</StatusBadge>
    ) : (
        <StatusBadge tone="ok">{t.mapped}</StatusBadge>
    );
}

/** The Bundle of a mapped message, or the acknowledgment the listener would send. */
function Answered({ ran }: Readonly<{ ran: Hl7v2Ran }>) {
    const t = useConsoleMessages().test;
    if (ran.kind === 'bad-sample') {
        return (
            <Alert variant="destructive">
                <AlertDescription>{t.hl7v2.badSample}</AlertDescription>
            </Alert>
        );
    }
    const { refused, bundle } = ran.detail;
    if (refused) {
        return (
            <div className="flex flex-col gap-4">
                <Alert variant="destructive">
                    <AlertTitle>{t.hl7v2.rejected(refused.code)}</AlertTitle>
                    <AlertDescription>{t.hl7v2.refusedLine(refused.code)}</AlertDescription>
                </Alert>
                <Table aria-label={t.hl7v2.errorsLabel}>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{t.hl7v2.location}</TableHead>
                            <TableHead>{t.hl7v2.code}</TableHead>
                            <TableHead>{t.hl7v2.text}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>
                        {refused.errors.map((error, index) => (
                            <TableRow key={`${error.location ?? ''}|${error.code}|${index}`}>
                                <TableCell className="font-mono text-xs whitespace-nowrap">
                                    {error.location ?? ''}
                                </TableCell>
                                <TableCell className="font-mono text-xs">{error.code}</TableCell>
                                <TableCell className="[overflow-wrap:anywhere]">{error.text}</TableCell>
                            </TableRow>
                        ))}
                    </TableBody>
                </Table>
            </div>
        );
    }
    return bundle ? <TextBlock label={t.outputLabel} lines={plain(bundle)} /> : null;
}

/** The facts of a dry run: what the face read the message as, and how its maps settled. */
function facts(
    detail: Hl7v2Transformed,
    t: ReturnType<typeof useConsoleMessages>['test'],
    count: (n: number) => string,
) {
    const outcomes = Object.entries(detail.outcomes);
    const items: Definition[] = [
        { id: 'operation', label: t.operation, value: t.hl7v2.operation },
        { id: 'type', label: t.hl7v2.messageType, value: detail.message_type ?? '' },
        { id: 'structure', label: t.hl7v2.structure, value: detail.structure ?? '' },
        { id: 'version', label: t.hl7v2.version, value: detail.version ?? '' },
        { id: 'source', label: t.hl7v2.source, value: detail.source ?? t.hl7v2.noSource },
        {
            id: 'outcomes',
            label: t.hl7v2.outcomes,
            value:
                outcomes.length === 0
                    ? t.hl7v2.none
                    : outcomes.map(([kind, number]) => `${kind} ${count(number)}`).join(', '),
        },
    ];
    return items;
}

/** The HL7 v2 to FHIR tab: one synthetic message run through the HL7 v2 face, committing and acknowledging nothing. */
function Hl7v2Tab({ test }: Readonly<{ test: Hl7v2Test }>) {
    const t = useConsoleMessages().test;
    const format = useFormat();
    const [text, setText] = useState('');
    const [running, setRunning] = useState(false);
    const { ran } = test;
    const head = (
        <>
            <PageHeader title={t.title} description={t.hl7v2.description} />
            <TestTabs active="hl7v2" />
        </>
    );
    if (!test.face) {
        return (
            <>
                {head}
                <EmptyState
                    icon={<FlaskConicalIcon aria-hidden="true" />}
                    title={t.hl7v2.noFace}
                    description={t.hl7v2.noFaceLine}
                />
            </>
        );
    }
    const run = () =>
        router.post(
            '/test/hl7v2',
            { message: text },
            {
                preserveState: true,
                preserveScroll: true,
                onStart: () => setRunning(true),
                onFinish: () => setRunning(false),
            },
        );
    return (
        <>
            {head}
            <div className="flex flex-wrap items-end gap-4">
                <Button onClick={run} disabled={running || text.trim() === ''}>
                    <PlayIcon aria-hidden="true" />
                    {t.run}
                </Button>
            </div>
            <div className="grid grid-cols-[minmax(0,1fr)] gap-6 lg:grid-cols-2">
                <Card>
                    <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
                        <CardTitle>
                            <h2 className="text-base">
                                <label htmlFor="test-message">{t.hl7v2.message}</label>
                            </h2>
                        </CardTitle>
                        <StatusBadge tone="neutral">{t.synthetic}</StatusBadge>
                    </CardHeader>
                    <CardContent>
                        <Textarea
                            id="test-message"
                            value={text}
                            spellCheck={false}
                            rows={20}
                            placeholder={t.hl7v2.pasteHere}
                            className="font-mono text-xs"
                            onChange={(event) => setText(event.target.value)}
                        />
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
                        <CardTitle>
                            <h2 className="text-base">{t.output['to-fhir']}</h2>
                        </CardTitle>
                        {ran ? <Verdict ran={ran} /> : null}
                    </CardHeader>
                    <CardContent className="flex flex-col gap-4">
                        {ran ? <Answered ran={ran} /> : <p className="text-sm text-muted-foreground">{t.notYet}</p>}
                    </CardContent>
                </Card>
            </div>
            {ran?.kind === 'transformed' ? (
                <Card>
                    <CardContent>
                        <DefinitionList items={facts(ran.detail, t, (n) => format.number(n))} />
                    </CardContent>
                </Card>
            ) : null}
        </>
    );
}

/** Test a message: one synthetic HL7 v2 message through the HL7 v2 face's dry run. */
export default function TestHl7v2({ test }: Readonly<{ test: Hl7v2Test }>) {
    const t = useConsoleMessages().test;
    setLayoutProps({ crumbs: [{ title: t.crumb, href: '/test' }, { title: t.tabs.hl7v2 }] });
    return (
        <>
            <Head title={`${t.title}: ${t.tabs.hl7v2}`} />
            <Hl7v2Tab test={test} />
        </>
    );
}
