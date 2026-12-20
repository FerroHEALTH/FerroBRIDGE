// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    AppLink,
    DefinitionList,
    EmptyState,
    Toggle,
    useFormat,
    type Tone,
} from '@ferrohealth/ui';
import { FlowDetailPanel, FlowLegend, FlowView, StateLine, useElkLayout, type FlowGraph } from '@ferrohealth/ui/flow';
import { CircleOffIcon, FilterIcon } from 'lucide-react';
import { useMemo, useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { FileFrame } from '@/lib/mappings';
import type { Graph, GraphNode, Health, Listed, MappingFlow } from '@/types/mappings';

/** The tone each health of a node takes. */
const healthTones: Record<Health, Tone> = { ok: 'ok', warning: 'warn', error: 'bad' };

/** The width of a node, wide enough for a template id or a mapping name. */
const NODE_WIDTH = 200;

/** The node the page opens on: the first with an issue, else the first mapping, else the first. */
function firstPicked(graph: Graph): string | null {
    const node =
        graph.nodes.find((each) => each.issues > 0) ??
        graph.nodes.find((each) => each.kind === 'mapping') ??
        graph.nodes[0];
    return node?.id ?? null;
}

/** The failures behind a node: those of its mapping for a mapping, else every open one. */
function failuresHref(node: GraphNode): string {
    return node.kind === 'mapping' ? `/failures?mapping=${encodeURIComponent(node.title)}` : '/failures';
}

/** The picked node's details: its state, its count and open issues, its fields and one failure link. */
function NodeDetail({ file, node }: Readonly<{ file: Listed; node: GraphNode }>) {
    const t = useConsoleMessages().mapping;
    const format = useFormat();
    return (
        <FlowDetailPanel kind={t.kinds[node.kind]} title={node.title}>
            <StateLine tone={healthTones[node.health]}>{t.healths[node.health]}</StateLine>
            <DefinitionList
                items={[
                    ...(node.count === undefined
                        ? []
                        : [
                              {
                                  id: 'count',
                                  label: file.language === 'omocl' ? t.rowsLastRun : t.recordsToday,
                                  value: format.number(node.count),
                              },
                          ]),
                    { id: 'issues', label: t.openIssues, value: format.number(node.issues) },
                ]}
            />
            {node.fields.length > 0 ? (
                <section aria-label={t.fields} className="flex flex-col gap-2">
                    <h3 className="text-sm font-medium">{t.fields}</h3>
                    <ul className="flex flex-col gap-2">
                        {node.fields.map((field) => (
                            <li
                                key={`${field.source}-${field.target}`}
                                className="flex flex-col gap-0.5 border-l-2 pl-2 text-xs"
                            >
                                <code className="text-muted-foreground [overflow-wrap:anywhere]">{field.source}</code>
                                <code className="[overflow-wrap:anywhere]">→ {field.target}</code>
                            </li>
                        ))}
                    </ul>
                </section>
            ) : null}
            {node.issues > 0 ? (
                <Alert variant={node.health === 'error' ? 'destructive' : 'default'}>
                    <AlertTitle>{t.issuesTitle(node.issues)}</AlertTitle>
                    <AlertDescription>
                        {t.issuesLine}{' '}
                        <AppLink href={failuresHref(node)} className="underline underline-offset-4">
                            {t.seeFailures}
                        </AppLink>
                    </AlertDescription>
                </Alert>
            ) : null}
        </FlowDetailPanel>
    );
}

/** The graph of one file, view only, with Only issues and the picked node's details beside it. */
function FlowOf({ file, graph }: Readonly<{ file: Listed; graph: Graph }>) {
    const t = useConsoleMessages().mapping;
    const format = useFormat();
    const kinds = useMemo(() => new Map(graph.nodes.map((node) => [node.id, node.kind])), [graph]);
    const flow = useMemo<FlowGraph>(
        () => ({
            nodes: graph.nodes.map((node) => ({
                id: node.id,
                type: 'status',
                label: `${t.kinds[node.kind]}: ${node.title}, ${t.healths[node.health]}`,
                width: NODE_WIDTH,
                data: {
                    kind: t.kinds[node.kind],
                    title: node.title,
                    state: t.healths[node.health],
                    tone: healthTones[node.health],
                    ...(node.count === undefined
                        ? {}
                        : {
                              badges: (
                                  <span className="text-[11px] text-muted-foreground tabular-nums">
                                      {format.number(node.count)}
                                  </span>
                              ),
                          }),
                },
            })),
            edges: graph.edges.map((edge) => {
                const label =
                    edge.issues > 0
                        ? t.openOnEdge(edge.issues)
                        : kinds.get(edge.to) === 'terminology'
                          ? t.lookUp
                          : undefined;
                return {
                    id: `${edge.from}->${edge.to}`,
                    source: edge.from,
                    target: edge.to,
                    type: 'state',
                    ...(label === undefined ? {} : { label }),
                    ...(edge.issues > 0 ? { data: { tone: 'warn' } } : {}),
                };
            }),
        }),
        [graph, kinds, t, format],
    );
    const layout = useElkLayout(flow, 'pipeline');
    const [picked, setPicked] = useState<string | null>(() => firstPicked(graph));
    const [onlyIssues, setOnlyIssues] = useState(false);
    const quiet = useMemo(
        () =>
            new Set([
                ...graph.nodes.filter((node) => node.issues === 0 && node.health === 'ok').map((node) => node.id),
                ...graph.edges.filter((edge) => edge.issues === 0).map((edge) => `${edge.from}->${edge.to}`),
            ]),
        [graph],
    );
    const node = graph.nodes.find((each) => each.id === picked);
    return (
        <FlowView
            label={t.flowLabel(file.name ?? file.path)}
            mode="read"
            ready={layout.ready}
            nodes={layout.nodes.map((each) => ({
                ...each,
                ...(each.id === picked ? { selected: true } : {}),
                ...(onlyIssues && quiet.has(each.id) ? { className: 'opacity-40' } : {}),
            }))}
            edges={layout.edges.map((each) =>
                onlyIssues && quiet.has(each.id) ? { ...each, className: 'opacity-25' } : each,
            )}
            selected={picked}
            onSelect={(id) => setPicked(id ?? picked)}
            legend={
                <div className="flex flex-wrap items-center gap-3">
                    <Toggle
                        variant="outline"
                        size="sm"
                        pressed={onlyIssues}
                        onPressedChange={(pressed: boolean) => setOnlyIssues(pressed)}
                    >
                        <FilterIcon aria-hidden="true" />
                        {t.onlyIssues}
                    </Toggle>
                    <span className="text-sm text-muted-foreground">{t.viewOnly(file.read_only)}</span>
                    <FlowLegend
                        label={t.health}
                        entries={(['ok', 'warning', 'error'] as const).map((health) => ({
                            tone: healthTones[health],
                            word: t.healths[health],
                        }))}
                    />
                </div>
            }
            detail={node ? <NodeDetail file={file} node={node} /> : undefined}
        />
    );
}

/** One mapping file's flow: the graph the bridge derives from its program, from source to targets. */
export default function MappingsFlow({ mapping }: Readonly<{ mapping: MappingFlow }>) {
    const t = useConsoleMessages().mapping;
    const { file, graph } = mapping;
    return (
        <FileFrame file={file} view="flow">
            {graph === null ? (
                <EmptyState
                    icon={<CircleOffIcon aria-hidden="true" />}
                    title={t.noProgram}
                    description={t.noProgramLine}
                />
            ) : (
                <FlowOf file={file} graph={graph} />
            )}
        </FileFrame>
    );
}
