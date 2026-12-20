// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    DefinitionList,
    EmptyState,
    Input,
    Label,
    PageHeader,
    PageTabs,
    SegmentedChoice,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    StatusBadge,
    Textarea,
    useFormat,
    type Definition,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { FlaskConicalIcon, PlayIcon, SaveIcon } from 'lucide-react';
import { useState, type ReactNode } from 'react';

import { useConsoleMessages } from '@/lang';
import { diffLines, pretty, type DiffLine } from '@/lib/diff';
import { DryRunTables, OutcomeBadges, OutcomeIssues, TextBlock, tabHref } from '@/lib/test';
import type { CaseSummary, Direction, Ran, TestPage } from '@/types/test';

type Words = ReturnType<typeof useConsoleMessages>['test'];

const directions: readonly Direction[] = ['to-fhir', 'to-omop', 'to-openehr', 'validate'];

/** The sample choice that opens a template's example, and the one that takes pasted text. */
const EXAMPLE = 'example';
const OWN = 'own';

/** The lines of `text` as a block shows them, unmarked. */
function plain(text: string): DiffLine[] {
    return pretty(text)
        .split('\n')
        .map((line) => ({ mark: ' ', text: line }));
}

/** The resource types a `Bundle` holds, with how many of each, as one line. */
function resourcesOf(output: string, t: Words): string | null {
    try {
        const bundle = JSON.parse(output) as { entry?: { resource?: { resourceType?: string } }[] };
        const counted = new Map<string, number>();
        for (const entry of bundle.entry ?? []) {
            const type = entry.resource?.resourceType;
            if (type) {
                counted.set(type, (counted.get(type) ?? 0) + 1);
            }
        }
        return counted.size === 0
            ? t.noResources
            : [...counted.entries()].map(([type, count]) => `${count} ${type}`).join(', ');
    } catch {
        return null;
    }
}

/** The verdict badge of a run: against the expected output, or what it answered. */
function verdictOf(ran: Ran, differing: number | null, t: Words): ReactNode {
    if (ran.matches !== null) {
        return ran.matches ? (
            <StatusBadge tone="ok">{t.matches}</StatusBadge>
        ) : (
            <StatusBadge tone="bad">{differing ? t.linesDiffer(differing) : t.differs}</StatusBadge>
        );
    }
    switch (ran.answer.kind) {
        case 'mapped':
            return <StatusBadge tone="ok">{t.mapped}</StatusBadge>;
        case 'dry-run':
            return ran.answer.detail.refusals.length > 0 ? (
                <StatusBadge tone="bad">{t.refusedCount(ran.answer.detail.refusals.length)}</StatusBadge>
            ) : (
                <StatusBadge tone="ok">{t.wouldWrite}</StatusBadge>
            );
        case 'validated':
            return <OutcomeBadges outcome={ran.answer.detail} />;
        case 'refused':
            return <StatusBadge tone="bad">{t.refused}</StatusBadge>;
        default:
            return <StatusBadge tone="bad">{t.notRun}</StatusBadge>;
    }
}

/** What the run answered, in the view the reader picked. */
function Answered({ ran, view, expected }: Readonly<{ ran: Ran; view: 'output' | 'diff'; expected: string | null }>) {
    const t = useConsoleMessages().test;
    if (view === 'diff' && expected !== null && ran.output !== null) {
        return <TextBlock label={t.diffLabel} lines={diffLines(expected, ran.output)} />;
    }
    switch (ran.answer.kind) {
        case 'dry-run':
            return <DryRunTables dryRun={ran.answer.detail} />;
        case 'validated':
        case 'refused':
            return <OutcomeIssues outcome={ran.answer.detail} />;
        case 'bad-sample':
            return <p className="text-sm text-muted-foreground">{t.badSample[ran.direction]}</p>;
        case 'not-served':
            return <p className="text-sm text-muted-foreground">{t.notServed[ran.direction]}</p>;
        default:
            return ran.output === null ? null : <TextBlock label={t.outputLabel} lines={plain(ran.output)} />;
    }
}

/** The dialog that keeps the sample with the output it gave as a test case. */
function KeepDialog({
    open,
    onOpenChange,
    keeping,
}: Readonly<{
    open: boolean;
    onOpenChange: (open: boolean) => void;
    keeping: { direction: Direction; target: string; sample: string; expected: string };
}>) {
    const t = useConsoleMessages().test;
    const [name, setName] = useState('');
    const [processing, setProcessing] = useState(false);
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.keepTitle}
            description={t.keepLine}
            confirmLabel={t.keep}
            processing={processing || name.trim() === ''}
            onConfirm={() =>
                router.post(
                    '/test/cases',
                    { ...keeping, name: name.trim() },
                    {
                        onStart: () => setProcessing(true),
                        onFinish: () => setProcessing(false),
                        onSuccess: () => onOpenChange(false),
                    },
                )
            }
        >
            <div className="grid gap-2">
                <Label htmlFor="test-case-name">{t.caseName}</Label>
                <Input
                    id="test-case-name"
                    value={name}
                    maxLength={200}
                    required
                    onChange={(event) => setName(event.target.value)}
                />
            </div>
        </ConfirmDialog>
    );
}

/** The dialog that removes a saved test case; the bridge keeps no copy of it. */
function RemoveDialog({
    open,
    onOpenChange,
    tab,
    kept,
}: Readonly<{
    open: boolean;
    onOpenChange: (open: boolean) => void;
    tab: Direction;
    kept: CaseSummary;
}>) {
    const t = useConsoleMessages().test;
    const [processing, setProcessing] = useState(false);
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.removeTitle(kept.name)}
            description={t.removeLine}
            confirmLabel={t.remove}
            destructive
            processing={processing}
            onConfirm={() =>
                router.delete(`/test/${tab}/cases/${kept.id}`, {
                    onStart: () => setProcessing(true),
                    onFinish: () => setProcessing(false),
                    onSuccess: () => onOpenChange(false),
                })
            }
        />
    );
}

/** One tab's form, panes and facts; it opens afresh for each sample the address names. */
function TestTab({ test }: Readonly<{ test: TestPage }>) {
    const t = useConsoleMessages().test;
    const format = useFormat();
    const { tab, targets, cases, sample, ran } = test;
    const examples = tab === 'to-fhir' || tab === 'to-omop';
    const [target, setTarget] = useState(sample?.target ?? test.no_example ?? targets[0] ?? '');
    const [source, setSource] = useState(sample?.case ?? (sample ? EXAMPLE : OWN));
    const [text, setText] = useState(sample ? pretty(sample.text) : '');
    const [shape, setShape] = useState<'canonical' | 'flat'>('canonical');
    const [ranText, setRanText] = useState<string | null>(null);
    const [view, setView] = useState<'output' | 'diff'>('output');
    const [keeping, setKeeping] = useState(false);
    const [removing, setRemoving] = useState(false);
    const [running, setRunning] = useState(false);
    const opened = (cases ?? []).find((each) => each.id === sample?.case) ?? null;
    const caseRun = source !== EXAMPLE && source !== OWN;
    const expected = ran && ran.case !== null && ran.case === sample?.case ? sample.expected : null;
    const differing =
        expected !== null && ran?.output ? diffLines(expected, ran.output).filter((l) => l.mark !== ' ').length : null;
    const open = (query: Record<string, string>) => router.get(tabHref(tab), query);
    const pickTarget = (value: string) => {
        setTarget(value);
        if (source === EXAMPLE) {
            open({ template: value });
        }
    };
    const pickSource = (value: string) => {
        if (value === EXAMPLE) {
            open({ template: target });
        } else if (value === OWN) {
            setSource(OWN);
            setText('');
        } else {
            open({ case: value });
        }
    };
    const run = () =>
        router.post(
            '/test/run',
            {
                direction: tab,
                target,
                sample: text,
                case: caseRun ? source : null,
                format: tab === 'to-openehr' ? shape : null,
            },
            {
                preserveState: true,
                preserveScroll: true,
                onStart: () => setRunning(true),
                onFinish: () => setRunning(false),
                onSuccess: () => {
                    setRanText(text);
                    setView('output');
                },
            },
        );
    const keepable =
        cases !== null &&
        ran !== null &&
        ran.case === null &&
        ran.output !== null &&
        ran.target === target &&
        ranText === text;
    const sources = [
        ...(examples ? [{ value: EXAMPLE, label: t.example }] : []),
        ...(cases ?? []).map((each) => ({ value: each.id, label: t.caseLabel(each.name) })),
        { value: OWN, label: t.own },
    ];
    const targetItems = targets.map((each) => ({ value: each, label: each }));
    const facts: Definition[] = ran
        ? [
              { id: 'operation', label: t.operation, value: t.operations[ran.direction] },
              ...(ran.direction === 'to-fhir' && ran.answer.kind === 'mapped' && ran.output
                  ? [{ id: 'resources', label: t.resources, value: resourcesOf(ran.output, t) ?? '' }]
                  : []),
              ...(ran.direction === 'to-omop' && ran.answer.kind === 'dry-run'
                  ? [
                        {
                            id: 'rows',
                            label: t.rows,
                            value: format.number(
                                ran.answer.detail.tables.reduce((sum, table) => sum + table.rows.length, 0),
                            ),
                        },
                    ]
                  : []),
              {
                  id: 'expected',
                  label: t.againstExpected,
                  value:
                      ran.matches === null
                          ? t.noExpected
                          : ran.matches
                            ? t.matches
                            : differing
                              ? t.linesDiffer(differing)
                              : t.differs,
              },
              { id: 'target', label: tab === 'validate' ? t.profile : t.template, value: ran.target },
          ]
        : [];

    const head = (
        <>
            <PageHeader
                title={t.title}
                description={t.description}
                secondary={
                    cases !== null && targets.length > 0 ? (
                        <Button variant="outline" disabled={!keepable} onClick={() => setKeeping(true)}>
                            <SaveIcon aria-hidden="true" />
                            {t.keep}
                        </Button>
                    ) : undefined
                }
                more={
                    opened
                        ? [
                              {
                                  id: 'remove',
                                  label: `${t.remove}…`,
                                  destructive: true,
                                  onSelect: () => setRemoving(true),
                              },
                          ]
                        : undefined
                }
            />
            <PageTabs
                label={t.tabsLabel}
                tabs={directions.map((each) => ({
                    title: t.tabs[each],
                    href: tabHref(each),
                    isActive: each === tab,
                }))}
            />
        </>
    );
    const removeDialog = opened ? (
        <RemoveDialog open={removing} onOpenChange={setRemoving} tab={tab} kept={opened} />
    ) : null;
    if (targets.length === 0) {
        return (
            <>
                {head}
                {removeDialog}
                <EmptyState
                    icon={<FlaskConicalIcon aria-hidden="true" />}
                    title={t.noTargets[tab]}
                    description={t.noTargetsLine[tab]}
                />
            </>
        );
    }
    return (
        <>
            {head}
            <div className="flex flex-wrap items-end gap-4">
                <div className="grid min-w-64 flex-1 gap-2 sm:flex-none">
                    <Label id="test-target-label">{tab === 'validate' ? t.profile : t.template}</Label>
                    <Select
                        items={targetItems}
                        value={target}
                        onValueChange={(value) => pickTarget(String(value ?? ''))}
                    >
                        <SelectTrigger aria-labelledby="test-target-label" className="w-full sm:w-80">
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {targetItems.map((item) => (
                                <SelectItem key={item.value} value={item.value}>
                                    {item.label}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                </div>
                <div className="grid min-w-64 flex-1 gap-2 sm:flex-none">
                    <Label id="test-sample-source-label">{t.sample}</Label>
                    <Select items={sources} value={source} onValueChange={(value) => pickSource(String(value ?? OWN))}>
                        <SelectTrigger aria-labelledby="test-sample-source-label" className="w-full sm:w-80">
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {sources.map((item) => (
                                <SelectItem key={item.value} value={item.value}>
                                    {item.label}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                </div>
                {tab === 'to-openehr' ? (
                    <SegmentedChoice
                        label={t.format}
                        name="test-format"
                        choices={[
                            { value: 'canonical', label: t.canonical },
                            { value: 'flat', label: t.flat },
                        ]}
                        value={shape}
                        onChange={(value) => setShape(value === 'flat' ? 'flat' : 'canonical')}
                    />
                ) : null}
                <Button onClick={run} disabled={running || target === '' || text.trim() === ''}>
                    <PlayIcon aria-hidden="true" />
                    {t.run}
                </Button>
            </div>
            {test.no_example ? (
                <Alert>
                    <AlertDescription>{t.noExample(test.no_example)}</AlertDescription>
                </Alert>
            ) : null}
            <div className="grid grid-cols-[minmax(0,1fr)] gap-6 lg:grid-cols-2">
                <Card>
                    <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
                        <CardTitle>
                            <h2 className="text-base">
                                <label htmlFor="test-sample">{t.input[tab]}</label>
                            </h2>
                        </CardTitle>
                        <StatusBadge tone="neutral">{t.synthetic}</StatusBadge>
                    </CardHeader>
                    <CardContent>
                        <Textarea
                            id="test-sample"
                            value={text}
                            spellCheck={false}
                            rows={20}
                            placeholder={t.pasteHere}
                            className="font-mono text-xs"
                            onChange={(event) => {
                                setText(event.target.value);
                                if (caseRun) {
                                    setSource(OWN);
                                }
                            }}
                        />
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
                        <CardTitle>
                            <h2 className="text-base">{t.output[tab]}</h2>
                        </CardTitle>
                        {ran ? verdictOf(ran, differing, t) : null}
                    </CardHeader>
                    <CardContent className="flex flex-col gap-4">
                        {ran && expected !== null && ran.output !== null ? (
                            <SegmentedChoice
                                label={t.viewLabel}
                                name="test-view"
                                choices={[
                                    { value: 'output', label: t.outputView },
                                    { value: 'diff', label: t.diffView },
                                ]}
                                value={view}
                                onChange={(value) => setView(value === 'diff' ? 'diff' : 'output')}
                            />
                        ) : null}
                        {ran ? (
                            <Answered ran={ran} view={view} expected={expected} />
                        ) : (
                            <p className="text-sm text-muted-foreground">{t.notYet}</p>
                        )}
                    </CardContent>
                </Card>
            </div>
            {ran ? (
                <Card>
                    <CardContent>
                        <DefinitionList items={facts} />
                    </CardContent>
                </Card>
            ) : null}
            {keepable && ran?.output ? (
                <KeepDialog
                    open={keeping}
                    onOpenChange={setKeeping}
                    keeping={{ direction: tab, target, sample: text, expected: ran.output }}
                />
            ) : null}
            {removeDialog}
        </>
    );
}

/** Test a mapping: a synthetic sample run in one of four directions, compared with a saved case's expected output. */
export default function TestShow({ test }: Readonly<{ test: TestPage }>) {
    const words = useConsoleMessages();
    const t = words.test;
    setLayoutProps({
        crumbs:
            test.tab === 'to-fhir'
                ? [{ title: t.crumb }]
                : [{ title: t.crumb, href: '/test' }, { title: t.tabs[test.tab] }],
    });
    const key = `${test.tab}|${test.sample?.case ?? ''}|${test.sample?.target ?? ''}|${test.no_example ?? ''}`;
    return (
        <>
            <Head title={test.tab === 'to-fhir' ? t.title : `${t.title}: ${t.tabs[test.tab]}`} />
            <TestTab key={key} test={test} />
        </>
    );
}
