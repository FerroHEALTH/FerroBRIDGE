// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { HelpPage, StatusBadge, useRecentRequests, type AboutSection } from '@ferrohealth/ui';
import { Head, setLayoutProps, usePage } from '@inertiajs/react';
import { FilePlusIcon, FlaskConicalIcon, NetworkIcon } from 'lucide-react';

import { useConsoleMessages } from '@/lang';
import { everyShortcut } from '@/lib/shortcuts';

/** The book every guide links into. */
const BOOK = 'https://ferrobridge.eu/docs/';

/** What `GET /health/info` says of the bridge (`health::Info`), the part Help draws. */
type BridgeInfo = {
    version: string;
    build: { commit_short: string; built_at: string };
    pins: { name: string; version: string }[];
};

/** The book, the first tasks, the shortcuts, the diagnostic and About. */
export default function Help({ console, bridge }: Readonly<{ console: string; bridge: BridgeInfo | null }>) {
    const t = useConsoleMessages();
    const h = t.help;
    const { site, requestId, locale } = usePage().props;
    const requestIds = useRecentRequests(requestId ?? null);
    setLayoutProps({ crumbs: [{ title: h.title }] });
    const bridgeLine = bridge ? `FerroBRIDGE ${bridge.version} (${bridge.build.commit_short})` : h.unreachable;
    const diagnostic = [
        `FerroBRIDGE console ${console}`,
        `${h.bridge}: ${bridgeLine}`,
        `${h.language}: ${locale ?? 'en'}`,
    ].join('\n');
    const sections: AboutSection[] = [
        {
            id: 'console',
            title: h.console,
            facts: [
                { id: 'version', label: h.version, value: console },
                { id: 'licence', label: h.licence, value: 'Business Source License 1.1' },
                { id: 'maker', label: h.maker, value: 'Cadasto B.V.' },
                { id: 'organisation', label: h.organisation, value: site?.organisation || '–' },
            ],
        },
        {
            id: 'bridge',
            title: h.bridge,
            facts: bridge
                ? [
                      { id: 'version', label: h.version, value: bridge.version },
                      { id: 'commit', label: h.commit, value: <code>{bridge.build.commit_short}</code> },
                      { id: 'built', label: h.built, value: bridge.build.built_at },
                  ]
                : [{ id: 'version', label: h.version, value: <StatusBadge tone="bad">{h.unreachable}</StatusBadge> }],
        },
        ...(bridge && bridge.pins.length > 0
            ? [
                  {
                      id: 'specifications',
                      title: h.specifications,
                      facts: bridge.pins.map((pin) => ({ id: pin.name, label: pin.name, value: pin.version })),
                  },
              ]
            : []),
    ];
    return (
        <>
            <Head title={h.title} />
            <HelpPage
                docsSearch={{ action: BOOK, param: 'search' }}
                tasks={[
                    {
                        id: 'connect',
                        title: h.tasks.connect.title,
                        description: h.tasks.connect.description,
                        href: '/connections',
                        icon: <NetworkIcon aria-hidden="true" />,
                    },
                    {
                        id: 'mapping',
                        title: h.tasks.mapping.title,
                        description: h.tasks.mapping.description,
                        href: '/mappings/new',
                        icon: <FilePlusIcon aria-hidden="true" />,
                    },
                    {
                        id: 'test',
                        title: h.tasks.test.title,
                        description: h.tasks.test.description,
                        href: '/test',
                        icon: <FlaskConicalIcon aria-hidden="true" />,
                    },
                ]}
                guides={[
                    { id: 'book', title: h.guides.book, href: BOOK },
                    { id: 'mappings', title: h.guides.mappings, href: `${BOOK}integrate/mappings.html` },
                    { id: 'change-feed', title: h.guides.changeFeed, href: `${BOOK}integrate/change-feed.html` },
                    { id: 'architecture', title: h.guides.architecture, href: `${BOOK}evaluate/architecture.html` },
                ]}
                shortcuts={everyShortcut(t.shortcuts)}
                release={{
                    version: console,
                    notes: [h.notes],
                    allHref: 'https://github.com/FerroHEALTH/FerroBRIDGE/blob/main/CHANGELOG.md',
                }}
                diagnostic={{
                    text: diagnostic,
                    requestIds,
                    supportHref: 'https://github.com/FerroHEALTH/FerroBRIDGE/issues/new/choose',
                }}
                about={{ sections, text: diagnostic }}
            />
        </>
    );
}
