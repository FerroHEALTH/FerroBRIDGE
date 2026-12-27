// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import { share } from '@/lib/omop';
import { named } from '@/lib/phone';
import { OmopFrame } from '@/lib/targets';
import type { Tables } from '@/types/omop';

/** Every table of the CDM schema: its rows, the last run's rows and its rows at concept 0. */
export default function OmopTables({ tables }: Readonly<{ tables: Tables | null }>) {
    const t = useConsoleMessages().omop;
    const format = useFormat();
    const locale = useLocale();
    return (
        <OmopFrame view="tables" off={tables === null}>
            {tables ? (
                <Card>
                    <CardContent>
                        {tables.tables.length === 0 ? (
                            <p className="text-sm text-muted-foreground">{t.noTables}</p>
                        ) : (
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.table}</TableHead>
                                        <TableHead className="text-right">{t.rows}</TableHead>
                                        <TableHead phone="under" className="text-right">
                                            {t.lastRun}
                                        </TableHead>
                                        <TableHead phone="under">{t.conceptColumn}</TableHead>
                                        <TableHead phone="under" className="text-right">
                                            {t.conceptZero}
                                        </TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {tables.tables.map((table) => {
                                        const lastRun = table.last_run === null ? '' : format.number(table.last_run);
                                        const column = table.concept_column ?? t.noConceptColumn;
                                        const zero =
                                            table.concept_zero === null
                                                ? ''
                                                : `${share(table.concept_zero, table.rows, locale)} (${format.number(table.concept_zero)})`;
                                        return (
                                            <TableRow key={table.name}>
                                                <TableCell
                                                    under={[
                                                        named(t.lastRun, lastRun),
                                                        table.concept_column
                                                            ? { label: t.conceptColumn, value: <Names text={column} /> }
                                                            : named(t.conceptColumn, column),
                                                        named(t.conceptZero, zero),
                                                    ]}
                                                >
                                                    <span className="font-mono [overflow-wrap:anywhere]">
                                                        <Names text={table.name} />
                                                    </span>
                                                </TableCell>
                                                <TableCell oneLine className="text-right tabular-nums">
                                                    {format.number(table.rows)}
                                                </TableCell>
                                                <TableCell oneLine phone="under" className="text-right tabular-nums">
                                                    {lastRun}
                                                </TableCell>
                                                <TableCell phone="under" className="font-mono">
                                                    <Names text={column} />
                                                </TableCell>
                                                <TableCell oneLine phone="under" className="text-right tabular-nums">
                                                    {zero}
                                                </TableCell>
                                            </TableRow>
                                        );
                                    })}
                                </TableBody>
                            </Table>
                        )}
                    </CardContent>
                </Card>
            ) : null}
        </OmopFrame>
    );
}
