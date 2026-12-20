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

import { useConsoleMessages } from '@/lang';
import { share } from '@/lib/omop';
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
                                        <TableHead className="text-right">{t.lastRun}</TableHead>
                                        <TableHead>{t.conceptColumn}</TableHead>
                                        <TableHead className="text-right">{t.conceptZero}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {tables.tables.map((table) => (
                                        <TableRow key={table.name}>
                                            <TableCell className="font-mono">{table.name}</TableCell>
                                            <TableCell className="text-right tabular-nums">
                                                {format.number(table.rows)}
                                            </TableCell>
                                            <TableCell className="text-right tabular-nums">
                                                {table.last_run === null ? '' : format.number(table.last_run)}
                                            </TableCell>
                                            <TableCell className="font-mono">
                                                {table.concept_column ?? t.noConceptColumn}
                                            </TableCell>
                                            <TableCell className="text-right tabular-nums">
                                                {table.concept_zero === null
                                                    ? ''
                                                    : `${share(table.concept_zero, table.rows, locale)} (${format.number(table.concept_zero)})`}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        )}
                    </CardContent>
                </Card>
            ) : null}
        </OmopFrame>
    );
}
