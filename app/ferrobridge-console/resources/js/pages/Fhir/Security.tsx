// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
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
import { ConfigFacts } from '@/lib/connections';
import { FhirFrame, configString } from '@/lib/targets';
import { PhoneLine, phoneFirst, wide } from '@/lib/phone';
import type { Facts } from '@/types/connections';
import type { Security } from '@/types/fhir';

/** The keys of `facts` under any of `prefixes`. */
function under(facts: Facts, prefixes: readonly string[]) {
    return facts.entries.filter((entry) => prefixes.some((prefix) => entry.key.startsWith(prefix)));
}

/** Who may call the facade: its issuers, its transport and today's requests by SMART scope. */
export default function FhirSecurity({ security, facts }: Readonly<{ security: Security | null; facts: Facts }>) {
    const t = useConsoleMessages().fhir;
    const format = useFormat();
    return (
        <FhirFrame view="security" base={configString(facts.entries, 'facade.base_url')} off={security === null}>
            {security ? (
                <>
                    <div className="grid gap-4 lg:grid-cols-2">
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.smart}</CardTitle>
                                <CardDescription>{t.smartLine}</CardDescription>
                            </CardHeader>
                            <CardContent>
                                <ConfigFacts entries={under(facts, ['auth.'])} empty={t.noKeys} />
                            </CardContent>
                        </Card>
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.transport}</CardTitle>
                                <CardDescription>{t.transportLine}</CardDescription>
                            </CardHeader>
                            <CardContent>
                                <ConfigFacts entries={under(facts, ['server.tls.', 'facade.cors.'])} empty={t.noKeys} />
                            </CardContent>
                        </Card>
                    </div>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.scopes}</CardTitle>
                            <CardDescription>
                                {t.scopesLine(
                                    format.number(security.uncredited.requests),
                                    format.number(security.uncredited.refused),
                                )}
                            </CardDescription>
                        </CardHeader>
                        <CardContent>
                            {security.scopes.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noScopes}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.scope}</TableHead>
                                            <TableHead className={`${wide} text-right`}>{t.clients}</TableHead>
                                            <TableHead className="text-right">{t.requests}</TableHead>
                                            <TableHead className="text-right">{t.refused}</TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {security.scopes.map((scope) => (
                                            <TableRow key={scope.scope}>
                                                <TableCell className={phoneFirst}>
                                                    <span className="font-mono [overflow-wrap:anywhere]">
                                                        {scope.scope}
                                                    </span>
                                                    <PhoneLine
                                                        cells={[
                                                            { label: t.clients, value: format.number(scope.clients) },
                                                        ]}
                                                    />
                                                </TableCell>
                                                <TableCell className={`${wide} text-right tabular-nums`}>
                                                    {format.number(scope.clients)}
                                                </TableCell>
                                                <TableCell className="text-right tabular-nums">
                                                    {format.number(scope.requests)}
                                                </TableCell>
                                                <TableCell className="text-right tabular-nums">
                                                    {format.number(scope.refused)}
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
        </FhirFrame>
    );
}
