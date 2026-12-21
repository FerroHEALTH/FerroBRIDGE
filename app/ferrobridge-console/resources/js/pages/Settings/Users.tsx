// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';

import { useConsoleMessages } from '@/lang';
import { PhoneLine, phoneFirst, wide } from '@/lib/phone';
import { SettingsFrame } from '@/lib/settings';
import type { Operator } from '@/types/settings';

/** `GET /settings/users`: who signed in to the console, with the groups their token carried. */
export default function SettingsUsers({ operators }: Readonly<{ operators: Operator[] | null }>) {
    const t = useConsoleMessages().settings;
    const format = useFormat();
    return (
        <SettingsFrame tab="users" off={operators === null}>
            <Card>
                <CardHeader>
                    <CardTitle>{t.people}</CardTitle>
                    <CardDescription>{t.peopleLine}</CardDescription>
                </CardHeader>
                <CardContent>
                    {operators && operators.length > 0 ? (
                        <Table>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.person}</TableHead>
                                    <TableHead>{t.groups}</TableHead>
                                    <TableHead className={wide}>{t.lastSignIn}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {operators.map((operator) => (
                                    <TableRow key={operator.subject}>
                                        <TableCell className={phoneFirst}>
                                            <div className="flex flex-col">
                                                <span className="font-medium [overflow-wrap:anywhere]">
                                                    {operator.name ?? operator.subject}
                                                </span>
                                                {operator.name ? (
                                                    <span className="font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">
                                                        {operator.subject}
                                                    </span>
                                                ) : null}
                                            </div>
                                            <PhoneLine
                                                cells={[
                                                    {
                                                        label: t.lastSignIn,
                                                        value: format.moment(operator.last_sign_in),
                                                    },
                                                ]}
                                            />
                                        </TableCell>
                                        <TableCell className="whitespace-normal">
                                            <div className="flex flex-wrap gap-1">
                                                {operator.roles.length === 0 ? (
                                                    <span className="text-muted-foreground">{t.noGroup}</span>
                                                ) : (
                                                    operator.roles.map((role) => (
                                                        <Badge key={role} variant="outline">
                                                            {role}
                                                        </Badge>
                                                    ))
                                                )}
                                            </div>
                                        </TableCell>
                                        <TableCell className={`${wide} whitespace-nowrap`}>
                                            {format.moment(operator.last_sign_in)}
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    ) : (
                        <p className="text-sm text-muted-foreground">{t.nobody}</p>
                    )}
                </CardContent>
            </Card>
        </SettingsFrame>
    );
}
