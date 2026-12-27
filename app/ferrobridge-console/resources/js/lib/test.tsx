// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    PageTabs,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    type Tone,
} from '@ferrohealth/ui';

import { Names } from '@/lib/names';
import { useConsoleMessages } from '@/lang';
import type { DiffLine } from '@/lib/diff';
import type { Direction, DryRun, Outcome } from '@/types/test';

type Words = ReturnType<typeof useConsoleMessages>['test'];

/** A tab of the test pages: a direction a mapping runs in, or a message through the HL7 v2 face. */
export type TestTab = Direction | 'hl7v2';

const testTabs: readonly TestTab[] = ['to-fhir', 'to-omop', 'to-openehr', 'validate', 'hl7v2'];

/** The address of the tab `tab`. */
export function tabHref(tab: TestTab): string {
    return tab === 'to-fhir' ? '/test' : `/test/${tab}`;
}

/** The tabs of the test pages, with `active` marked. */
export function TestTabs({ active }: Readonly<{ active: TestTab }>) {
    const t = useConsoleMessages().test;
    return (
        <PageTabs
            label={t.tabsLabel}
            tabs={testTabs.map((each) => ({ title: t.tabs[each], href: tabHref(each), isActive: each === active }))}
        />
    );
}

/** The tone of an `OperationOutcome` issue's severity. */
function severityTone(severity: string): Tone {
    if (severity === 'fatal' || severity === 'error') {
        return 'bad';
    }
    return severity === 'warning' ? 'warn' : 'neutral';
}

/** How many issues of `outcome` carry each severity, worst first. */
export function severityCounts(outcome: Outcome): { severity: string; count: number }[] {
    return ['fatal', 'error', 'warning', 'information']
        .map((severity) => ({ severity, count: outcome.issue.filter((issue) => issue.severity === severity).length }))
        .filter((each) => each.count > 0);
}

/** The badges that sum an `OperationOutcome` up: its count per severity, or Valid when it raises nothing. */
export function OutcomeBadges({ outcome }: Readonly<{ outcome: Outcome }>) {
    const t = useConsoleMessages().test;
    const counts = severityCounts(outcome).filter((each) => each.severity !== 'information');
    if (counts.length === 0) {
        return <StatusBadge tone="ok">{t.valid}</StatusBadge>;
    }
    return (
        <span className="flex flex-wrap gap-2">
            {counts.map((each) => (
                <StatusBadge key={each.severity} tone={severityTone(each.severity)}>
                    {t.severityCount(each.severity, each.count)}
                </StatusBadge>
            ))}
        </span>
    );
}

/** The issues of an `OperationOutcome`, each with its severity, where it is and what the bridge says. */
export function OutcomeIssues({ outcome }: Readonly<{ outcome: Outcome }>) {
    const t = useConsoleMessages().test;
    if (outcome.issue.length === 0) {
        return <p className="text-sm text-muted-foreground">{t.noIssues}</p>;
    }
    return (
        <ul className="flex flex-col divide-y rounded-md border">
            {outcome.issue.map((issue, index) => (
                <li
                    key={`${issue.code}-${(issue.expression ?? []).join(',')}-${index}`}
                    className="flex flex-col gap-1 px-3 py-2 text-sm"
                >
                    <span className="flex flex-wrap items-center gap-2">
                        <StatusBadge tone={severityTone(issue.severity)}>
                            {t.severities[issue.severity as keyof Words['severities']] ?? issue.severity}
                        </StatusBadge>
                        <span className="font-mono text-xs [overflow-wrap:anywhere]">
                            {(issue.expression ?? []).join(', ') || issue.code}
                        </span>
                    </span>
                    {issue.diagnostics ? (
                        <span className="[overflow-wrap:anywhere] text-muted-foreground">{issue.diagnostics}</span>
                    ) : null}
                </li>
            ))}
        </ul>
    );
}

/** The rows an OMOP dry run would write, table by table, and what it would refuse. */
export function DryRunTables({ dryRun }: Readonly<{ dryRun: DryRun }>) {
    const t = useConsoleMessages().test;
    return (
        <div className="flex flex-col gap-4">
            {dryRun.refusals.map((refusal, index) => (
                <Alert
                    key={`${refusal.mapping ?? ''}-${refusal.column ?? ''}-${index}`}
                    variant="destructive"
                    role="alert"
                >
                    <AlertTitle>
                        {[
                            refusal.mapping,
                            refusal.table && refusal.column ? `${refusal.table}.${refusal.column}` : refusal.table,
                        ]
                            .filter(Boolean)
                            .join(', ') || t.refusedWhole}
                    </AlertTitle>
                    <AlertDescription className="[overflow-wrap:anywhere]">
                        {refusal.reason}
                        {refusal.element ? <span className="block font-mono text-xs">{refusal.element}</span> : null}
                    </AlertDescription>
                </Alert>
            ))}
            {dryRun.tables.length === 0 && dryRun.refusals.length === 0 ? (
                <p className="text-sm text-muted-foreground">{t.noRows}</p>
            ) : null}
            {dryRun.tables.flatMap((table) =>
                table.rows.map((row, index) => (
                    <section key={`${table.table}-${index}`} className="flex flex-col gap-2">
                        <h3 className="text-sm font-medium">
                            {t.rowsFor(table.table)}
                            <span className="ml-2 font-normal text-muted-foreground">{row.mapping}</span>
                        </h3>
                        <div className="rounded-md border">
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.column}</TableHead>
                                        <TableHead>{t.value}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {Object.entries(row.cells).map(([column, cell]) => (
                                        <TableRow key={column}>
                                            <TableCell className="font-mono text-xs">
                                                <Names text={column} />
                                            </TableCell>
                                            <TableCell>
                                                {cell.kind === 'value' ? (
                                                    cell.value
                                                ) : (
                                                    <span className="text-muted-foreground">
                                                        {t.references[cell.value as keyof Words['references']] ??
                                                            cell.value}
                                                    </span>
                                                )}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        </div>
                    </section>
                )),
            )}
        </div>
    );
}

/** A text the page shows whole: JSON laid out, or a diff with each changed line marked. */
export function TextBlock({ label, lines }: Readonly<{ label: string; lines: readonly DiffLine[] }>) {
    return (
        <pre
            tabIndex={0}
            aria-label={label}
            className="max-h-[32rem] overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-xs leading-5"
        >
            {lines.map((line, index) => (
                <span
                    key={`${index}-${line.mark}`}
                    className={
                        line.mark === '+'
                            ? 'block bg-ok-ground text-ok'
                            : line.mark === '-'
                              ? 'block bg-bad-ground text-bad'
                              : 'block'
                    }
                >
                    {line.mark === ' ' ? '  ' : `${line.mark} `}
                    {line.text}
                </span>
            ))}
        </pre>
    );
}
