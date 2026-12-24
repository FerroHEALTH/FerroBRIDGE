// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ChartCard,
    DefinitionList,
    StatCards,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
    type Stat,
} from '@ferrohealth/ui';

import { useConsoleMessages } from '@/lang';
import { named } from '@/lib/phone';
import { FhirFrame, configString } from '@/lib/targets';
import type { Facts } from '@/types/connections';
import type { Capability, Facade } from '@/types/fhir';

type Words = ReturnType<typeof useConsoleMessages>['fhir'];
type Format = ReturnType<typeof useFormat>;

/** The four figures of the facade's day: requests, latency, refused share and resource types. */
function stats(facade: Facade, capability: Capability | null, t: Words, format: Format, locale: string): Stat[] {
    const { requests, refused } = facade.today;
    const share = requests === 0 ? 0 : refused / requests;
    const percent = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 }).format(share);
    const types = capability?.resources.length ?? 0;
    return [
        {
            id: 'requests',
            label: t.requestsToday,
            value: format.number(requests),
            line: t.requestsLine(format.number(refused)),
        },
        {
            id: 'p95',
            label: t.p95,
            value: facade.p95_ms === null ? t.p95None : t.p95Value(format.number(facade.p95_ms)),
            line: t.p95Line,
        },
        { id: 'refused', label: t.refusedShare, value: percent, line: t.refusedLine(format.number(refused)) },
        {
            id: 'types',
            label: t.resourceTypes,
            value: format.number(types),
            line: t.resourceTypesLine(format.number(facade.resources.length)),
        },
    ];
}

/** The FHIR server's day: its requests, the hours, the resource types it declares and its refusals. */
export default function FhirOverview({
    facade,
    capability,
    facts,
}: Readonly<{ facade: Facade | null; capability: Capability | null; facts: Facts }>) {
    const t = useConsoleMessages().fhir;
    const format = useFormat();
    const locale = useLocale();
    const base = configString(facts.entries, 'facade.base_url');
    const issuers = facts.entries.flatMap((entry) =>
        /^auth\.issuer\.[^.]+\.issuer$/.test(entry.key) && entry.value.kind === 'string' ? [entry.value.value] : [],
    );
    return (
        <FhirFrame view="overview" base={base} off={facade === null}>
            {facade ? (
                <>
                    <StatCards stats={stats(facade, capability, t, format, locale)} />
                    <ChartCard
                        title={t.perHour}
                        description={t.perHourLine}
                        kind="stacked-bars"
                        data={facade.hours}
                        xKey="start"
                        timeAxis={{ tick: format.shortTime, point: format.moment }}
                        series={[
                            { key: 'read', label: t.read },
                            { key: 'write', label: t.write },
                        ]}
                        summary={t.perHourSummary(
                            format.number(facade.hours.reduce((sum, hour) => sum + hour.read, 0)),
                            format.number(facade.hours.reduce((sum, hour) => sum + hour.write, 0)),
                        )}
                    />
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.resourceTypes}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            {capability === null || capability.resources.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.noResources}</p>
                            ) : (
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.type}</TableHead>
                                            <TableHead phone="under">{t.interactions}</TableHead>
                                            <TableHead phone="under" className="text-right">
                                                {t.search}
                                            </TableHead>
                                            <TableHead phone="under">{t.operations}</TableHead>
                                            <TableHead phone="under" className="text-right">
                                                {t.mappings}
                                            </TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {capability.resources.map((resource) => {
                                            const interactions = resource.interactions.join(', ');
                                            const search = format.number(resource.search_params.length);
                                            const operations =
                                                resource.operations.length === 0
                                                    ? t.noOperations
                                                    : resource.operations.map((name) => `$${name}`).join(', ');
                                            const mappings = format.number(
                                                facade.resources.find((served) => served.type === resource.type)
                                                    ?.mappings.length ?? 0,
                                            );
                                            return (
                                                <TableRow key={resource.type}>
                                                    <TableCell
                                                        under={[
                                                            { label: t.interactions, value: interactions },
                                                            named(t.search, search),
                                                            named(t.operations, operations),
                                                            named(t.mappings, mappings),
                                                        ]}
                                                    >
                                                        <span className="font-medium">{resource.type}</span>
                                                    </TableCell>
                                                    <TableCell phone="under">{interactions}</TableCell>
                                                    <TableCell
                                                        oneLine
                                                        phone="under"
                                                        className="text-right tabular-nums"
                                                    >
                                                        {search}
                                                    </TableCell>
                                                    <TableCell phone="under" className="font-mono">
                                                        {operations}
                                                    </TableCell>
                                                    <TableCell
                                                        oneLine
                                                        phone="under"
                                                        className="text-right tabular-nums"
                                                    >
                                                        {mappings}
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
                                <CardTitle>{t.identity}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                <DefinitionList
                                    items={[
                                        {
                                            id: 'version',
                                            label: t.fhirVersion,
                                            value: capability?.fhir_version ?? '',
                                        },
                                        { id: 'base', label: t.base, value: base ?? '' },
                                        {
                                            id: 'issuer',
                                            label: t.issuer,
                                            value: issuers.length === 0 ? t.noIssuer : issuers.join(', '),
                                        },
                                    ]}
                                />
                            </CardContent>
                        </Card>
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.topRefusals}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                {facade.refusals.length === 0 ? (
                                    <p className="text-sm text-muted-foreground">{t.noRefusals}</p>
                                ) : (
                                    <ul className="divide-y">
                                        {facade.refusals.map((refusal) => (
                                            <li
                                                key={`${refusal.status}-${refusal.code ?? ''}`}
                                                className="flex items-center justify-between gap-3 py-2 text-sm"
                                            >
                                                <span className="font-mono">
                                                    {t.refusal(refusal.status, refusal.code)}
                                                </span>
                                                <span className="tabular-nums">{format.number(refusal.count)}</span>
                                            </li>
                                        ))}
                                    </ul>
                                )}
                            </CardContent>
                        </Card>
                    </div>
                </>
            ) : null}
        </FhirFrame>
    );
}
