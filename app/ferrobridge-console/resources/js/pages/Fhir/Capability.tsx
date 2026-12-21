// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    StatCards,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';

import { useConsoleMessages } from '@/lang';
import { FhirFrame, configString } from '@/lib/targets';
import type { Facts } from '@/types/connections';
import type { Capability, ServedType } from '@/types/fhir';

/** What the facade's `CapabilityStatement` declares, with the mappings that serve each resource type. */
export default function FhirCapability({
    capability,
    served,
    facts,
}: Readonly<{ capability: Capability | null; served: ServedType[] | null; facts: Facts }>) {
    const t = useConsoleMessages().fhir;
    const format = useFormat();
    const resources = capability?.resources ?? [];
    const operations = [...new Set(resources.flatMap((resource) => resource.operations))].sort();
    return (
        <FhirFrame view="capability" base={configString(facts.entries, 'facade.base_url')} off={capability === null}>
            <StatCards
                stats={[
                    { id: 'version', label: t.fhirVersion, value: capability?.fhir_version ?? '' },
                    { id: 'types', label: t.resourceTypes, value: format.number(resources.length) },
                    {
                        id: 'operations',
                        label: t.operations,
                        value: format.number(operations.length),
                        line: operations.map((name) => `$${name}`).join(', '),
                    },
                ]}
            />
            <Card>
                <CardContent>
                    {resources.length === 0 ? (
                        <p className="text-sm text-muted-foreground">{t.noResources}</p>
                    ) : (
                        <Table>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.type}</TableHead>
                                    <TableHead phone="under">{t.interactions}</TableHead>
                                    <TableHead phone="under">{t.searchParameters}</TableHead>
                                    <TableHead phone="under" className="text-right">
                                        {t.profiles}
                                    </TableHead>
                                    <TableHead phone="under">{t.mappedBy}</TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {resources.map((resource) => {
                                    const interactions = resource.interactions.join(', ');
                                    const search = resource.search_params.join(', ');
                                    const profiles = format.number(resource.supported_profiles);
                                    const mappedBy =
                                        (served ?? [])
                                            .find((type) => type.type === resource.type)
                                            ?.mappings.join(', ') ?? '';
                                    return (
                                        <TableRow key={resource.type}>
                                            <TableCell
                                                className="max-sm:whitespace-normal"
                                                under={[
                                                    { label: t.interactions, value: interactions },
                                                    { label: t.searchParameters, value: search },
                                                    { label: t.profiles, value: profiles },
                                                    { label: t.mappedBy, value: mappedBy },
                                                ]}
                                            >
                                                <span className="font-medium">{resource.type}</span>
                                            </TableCell>
                                            <TableCell phone="under" className="whitespace-normal">
                                                {interactions}
                                            </TableCell>
                                            <TableCell phone="under" className="font-mono whitespace-normal">
                                                {search}
                                            </TableCell>
                                            <TableCell phone="under" className="text-right tabular-nums">
                                                {profiles}
                                            </TableCell>
                                            <TableCell phone="under" className="whitespace-normal">
                                                {mappedBy}
                                            </TableCell>
                                        </TableRow>
                                    );
                                })}
                            </TableBody>
                        </Table>
                    )}
                </CardContent>
            </Card>
        </FhirFrame>
    );
}
