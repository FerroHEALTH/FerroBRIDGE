// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';

import { useConsoleMessages } from '@/lang';
import { OmopFrame } from '@/lib/targets';
import type { Vocabulary } from '@/types/omop';

/** The OHDSI vocabulary loaded into the CDM, and how to load another. */
export default function OmopVocabulary({
    vocabulary,
    schema,
}: Readonly<{ vocabulary: Vocabulary | null; schema: string | null }>) {
    const t = useConsoleMessages().omop;
    const format = useFormat();
    const command = `ferrobridge vocab load <directory> --schema ${schema ?? '<schema>'}`;
    return (
        <OmopFrame view="vocabulary" off={vocabulary === null}>
            {vocabulary ? (
                <>
                    <div className="grid gap-4 lg:grid-cols-2">
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.loaded}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                <DefinitionList
                                    items={[
                                        { id: 'release', label: t.release, value: vocabulary.release ?? t.noRelease },
                                        {
                                            id: 'concepts',
                                            label: t.concepts,
                                            value: format.number(vocabulary.concepts),
                                        },
                                        {
                                            id: 'vocabularies',
                                            label: t.vocabularies,
                                            value: format.number(vocabulary.vocabularies.length),
                                        },
                                    ]}
                                />
                            </CardContent>
                        </Card>
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.howTo}</CardTitle>
                                <CardDescription>{t.howToLine}</CardDescription>
                            </CardHeader>
                            <CardContent>
                                <ol className="flex list-decimal flex-col gap-2 pl-5 text-sm">
                                    <li>{t.stepDownload}</li>
                                    <li>{t.stepUnpack}</li>
                                    <li>
                                        {t.stepLoad}
                                        <code className="mt-1 block rounded-md bg-muted px-2 py-1 font-mono text-xs break-all">
                                            {command}
                                        </code>
                                    </li>
                                </ol>
                            </CardContent>
                        </Card>
                    </div>
                    <Card>
                        <CardContent>
                            {vocabulary.vocabularies.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noVocabularies}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.vocabulary}</TableHead>
                                            <TableHead>{t.version}</TableHead>
                                            <TableHead className="text-right">{t.concepts}</TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {vocabulary.vocabularies.map((loaded) => (
                                            <TableRow key={loaded.id}>
                                                <TableCell className="font-medium">{loaded.id}</TableCell>
                                                <TableCell>{loaded.version ?? t.noVersion}</TableCell>
                                                <TableCell oneLine className="text-right tabular-nums">
                                                    {format.number(loaded.concepts)}
                                                </TableCell>
                                            </TableRow>
                                        ))}
                                    </TableBody>
                                </Table>
                            )}
                        </CardContent>
                    </Card>
                </>
            ) : null}
        </OmopFrame>
    );
}
