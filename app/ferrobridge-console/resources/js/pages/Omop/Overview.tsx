// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppLink,
    Card,
    CardAction,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    StatCards,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    buttonVariants,
    useFormat,
    useLocale,
    type Stat,
} from '@ferrohealth/ui';

import { useConsoleMessages } from '@/lang';
import { ConfigFacts } from '@/lib/connections';
import { share } from '@/lib/omop';
import { OmopFrame } from '@/lib/targets';
import type { ConnectionDetail, Facts } from '@/types/connections';
import type { Omop, Tables } from '@/types/omop';

/** The tables an overview lists: the ones with the most rows. */
const TOP = 8;

type Words = ReturnType<typeof useConsoleMessages>;
type Format = ReturnType<typeof useFormat>;

/** The four figures of the CDM: whether its database answers, its rows, its persons and concept 0. */
function stats(omop: Omop, connection: ConnectionDetail | null, words: Words, format: Format, locale: string): Stat[] {
    const t = words.omop;
    const checked = connection?.connection.checked;
    return [
        {
            id: 'database',
            label: t.reachable,
            value: checked ? words.connections.states[checked.state] : words.connections.states.unchecked,
            line: checked ? t.reachableLine(format.moment(checked.at), format.number(checked.latency_ms)) : undefined,
        },
        {
            id: 'rows',
            label: t.rows,
            value: format.number(omop.rows),
            line: omop.last_run ? t.rowsLine(format.number(omop.last_run.rows)) : t.rowsNoRun,
        },
        {
            id: 'persons',
            label: t.persons,
            value: format.number(omop.persons),
            line: t.personsLine(format.number(omop.tables_with_rows)),
        },
        {
            id: 'concept-zero',
            label: t.conceptZero,
            value: share(omop.concept_zero, omop.rows, locale),
            line: t.conceptZeroLine(format.number(omop.concept_zero)),
        },
    ];
}

/** The OMOP CDM the ETL writes: its figures, its largest tables, its connection and its vocabulary. */
export default function OmopOverview({
    omop,
    tables,
    connection,
    facts,
}: Readonly<{ omop: Omop | null; tables: Tables | null; connection: ConnectionDetail | null; facts: Facts }>) {
    const words = useConsoleMessages();
    const t = words.omop;
    const format = useFormat();
    const locale = useLocale();
    const largest = [...(tables?.tables ?? [])].sort((a, b) => b.rows - a.rows).slice(0, TOP);
    return (
        <OmopFrame view="overview" off={omop === null}>
            {omop ? (
                <>
                    <StatCards stats={stats(omop, connection, words, format, locale)} />
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.tables}</CardTitle>
                            <CardDescription>{t.tablesLine}</CardDescription>
                            <CardAction>
                                <AppLink
                                    href="/connections/omop/tables"
                                    className={buttonVariants({ variant: 'outline', size: 'sm' })}
                                >
                                    {t.viewAll}
                                </AppLink>
                            </CardAction>
                        </CardHeader>
                        <CardContent>
                            {largest.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noTables}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.table}</TableHead>
                                            <TableHead className="text-right">{t.rows}</TableHead>
                                            <TableHead phone="under" className="text-right">
                                                {t.conceptZero}
                                            </TableHead>
                                            <TableHead phone="under" className="text-right">
                                                {t.lastRun}
                                            </TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {largest.map((table) => {
                                            const zero =
                                                table.concept_zero === null
                                                    ? ''
                                                    : share(table.concept_zero, table.rows, locale);
                                            const lastRun =
                                                table.last_run === null ? '' : format.number(table.last_run);
                                            return (
                                                <TableRow key={table.name}>
                                                    <TableCell
                                                        under={[
                                                            { label: t.conceptZero, value: zero },
                                                            { label: t.lastRun, value: lastRun },
                                                        ]}
                                                    >
                                                        <span className="font-mono [overflow-wrap:anywhere]">
                                                            {table.name}
                                                        </span>
                                                    </TableCell>
                                                    <TableCell oneLine className="text-right tabular-nums">
                                                        {format.number(table.rows)}
                                                    </TableCell>
                                                    <TableCell
                                                        oneLine
                                                        phone="under"
                                                        className="text-right tabular-nums"
                                                    >
                                                        {zero}
                                                    </TableCell>
                                                    <TableCell
                                                        oneLine
                                                        phone="under"
                                                        className="text-right tabular-nums"
                                                    >
                                                        {lastRun}
                                                    </TableCell>
                                                </TableRow>
                                            );
                                        })}
                                    </TableBody>
                                </Table>
                            )}
                        </CardContent>
                    </Card>
                    <div className="grid gap-4 lg:grid-cols-2">
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.connection}</CardTitle>
                                <CardDescription>
                                    {facts.file ? words.connection.factsFrom(facts.file) : words.connection.factsNoFile}
                                </CardDescription>
                            </CardHeader>
                            <CardContent className="flex flex-col gap-4">
                                <DefinitionList
                                    items={[
                                        { id: 'schema', label: t.schema, value: omop.schema },
                                        { id: 'server', label: t.server, value: t.serverVersion(omop.server_version) },
                                        ...(connection?.connection.address
                                            ? [
                                                  {
                                                      id: 'address',
                                                      label: words.connection.address,
                                                      value: (
                                                          <span className="font-mono break-all">
                                                              {connection.connection.address}
                                                          </span>
                                                      ),
                                                  },
                                              ]
                                            : []),
                                    ]}
                                />
                                <ConfigFacts entries={facts.entries} empty={words.connection.noFacts} />
                            </CardContent>
                        </Card>
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.vocabulary}</CardTitle>
                                <CardDescription>{t.vocabularyLine}</CardDescription>
                                <CardAction>
                                    <AppLink
                                        href="/connections/omop/vocabulary"
                                        className={buttonVariants({ variant: 'outline', size: 'sm' })}
                                    >
                                        {t.viewAll}
                                    </AppLink>
                                </CardAction>
                            </CardHeader>
                            <CardContent>
                                <DefinitionList
                                    items={[
                                        { id: 'release', label: t.release, value: omop.release ?? t.noRelease },
                                        { id: 'concepts', label: t.concepts, value: format.number(omop.concepts) },
                                    ]}
                                />
                            </CardContent>
                        </Card>
                    </div>
                </>
            ) : null}
        </OmopFrame>
    );
}
