// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    AppShell,
    LinkProvider,
    toast,
    useSessionWatch,
    type CommandSection,
    type Crumb,
    type LinkProps,
    type NavGroup,
    type ShellStatus,
} from '@ferrohealth/ui';
import { Link, router, usePage } from '@inertiajs/react';
import {
    CircleAlertIcon,
    ClockIcon,
    FileTextIcon,
    GitMergeIcon,
    LayoutGridIcon,
    NetworkIcon,
    PlayIcon,
    ShieldCheckIcon,
    WorkflowIcon,
} from 'lucide-react';
import { useEffect, type ReactNode } from 'react';

import { useConsoleMessages, languages } from '@/lang';
import { product, siblings } from '@/lib/brand';
import { changeLanguage, isSignedIn, signOut } from '@/lib/session';
import { generalShortcuts, goToKeys } from '@/lib/shortcuts';
import type { BridgeStatus } from '@/types/global';

/** An Inertia visit for every link the shell draws. Prefetch stays off: a hover is no audited read. */
function InertiaLink(props: Readonly<LinkProps>) {
    return <Link {...props} />;
}

/** Whether `href` is the page `url` shows, or a page under it. */
function within(url: string, href: string): boolean {
    const path = url.split('?')[0] ?? url;
    return href === '/' ? path === '/' : path === href || path.startsWith(`${href}/`);
}

/** The sidebar of the design: Bridge, Mapping and Operations. */
function useNav(url: string, failures: number | null | undefined): NavGroup[] {
    const t = useConsoleMessages().nav;
    const item = (title: string, href: string, icon: ReactNode) => ({ title, href, icon, isActive: within(url, href) });
    const sub = (title: string, href: string, exact = false) => ({
        title,
        href,
        isActive: exact ? (url.split('?')[0] ?? url) === href : within(url, href),
    });
    return [
        {
            label: t.bridge,
            items: [
                item(t.overview, '/', <LayoutGridIcon aria-hidden="true" />),
                {
                    title: t.connections,
                    icon: <NetworkIcon aria-hidden="true" />,
                    isActive: within(url, '/connections'),
                    defaultOpen: true,
                    items: [
                        sub(t.allConnections, '/connections', true),
                        sub(t.fhir, '/connections/fhir'),
                        sub(t.omop, '/connections/omop'),
                        sub(t.hl7v2, '/connections/hl7v2'),
                        sub(t.changeFeed, '/connections/change-feed'),
                    ],
                },
            ],
        },
        {
            label: t.mapping,
            items: [
                item(t.mappings, '/mappings', <WorkflowIcon aria-hidden="true" />),
                item(t.templates, '/templates', <FileTextIcon aria-hidden="true" />),
                item(t.test, '/test', <PlayIcon aria-hidden="true" />),
                item(t.versions, '/versions', <GitMergeIcon aria-hidden="true" />),
            ],
        },
        {
            label: t.operations,
            items: [
                item(t.runs, '/runs', <ClockIcon aria-hidden="true" />),
                {
                    ...item(t.failures, '/failures', <CircleAlertIcon aria-hidden="true" />),
                    ...(failures ? { count: failures } : {}),
                },
                item(t.audit, '/audit', <ShieldCheckIcon aria-hidden="true" />),
            ],
        },
    ];
}

/** The ⌘K menu's pages: every sidebar page, by its title. */
function useCommands(nav: readonly NavGroup[]): CommandSection[] {
    return nav.map((group) => ({
        heading: group.label ?? '',
        entries: group.items.flatMap((item) =>
            item.items
                ? item.items.map((sub) => ({ id: sub.href, title: sub.title, href: sub.href, icon: item.icon }))
                : [{ id: item.href, title: item.title, href: item.href, icon: item.icon }],
        ),
    }));
}

/** The top bar's pill for the bridge's readiness. */
function useStatus(status: BridgeStatus | null | undefined): ShellStatus | undefined {
    const t = useConsoleMessages().status;
    switch (status) {
        case 'up':
            return { tone: 'ok', label: t.up };
        case 'degraded':
            return { tone: 'warn', label: t.degraded };
        case 'down':
            return { tone: 'bad', label: t.down };
        case 'unreachable':
            return { tone: 'bad', label: t.unreachable };
        default:
            return undefined;
    }
}

/** The console frame around every signed-in page. */
export function ConsoleLayout({ crumbs = [], children }: Readonly<{ crumbs?: Crumb[]; children: ReactNode }>) {
    const page = usePage();
    const { operator, session, site, locale, status, notice, noticeCount, failures, preferences } = page.props;
    const t = useConsoleMessages();
    const counted = notice ? t.countedNotices[notice] : undefined;
    const told: { title: string | undefined; description?: string } | undefined = notice
        ? counted
            ? counted(noticeCount ?? 0)
            : { title: t.notices[notice] }
        : undefined;
    const title = told?.title;
    const description = told?.description;
    useEffect(() => {
        if (title) {
            toast(title, description ? { description } : undefined);
        }
    }, [title, description, page]);
    const nav = useNav(page.url, failures);
    useSessionWatch({
        session: session ?? null,
        isSignedIn,
        onEnded: () => window.location.assign('/session-expired'),
    });
    return (
        <LinkProvider link={InertiaLink}>
            <AppShell
                product={product}
                products={siblings(site?.products ?? [])}
                organisation={site?.organisation ?? ''}
                nav={nav}
                links={{
                    settingsHref: '/settings',
                    helpHref: '/help',
                    active: within(page.url, '/settings') ? 'settings' : within(page.url, '/help') ? 'help' : undefined,
                }}
                account={{
                    viewer: {
                        kind: 'person',
                        user: { name: operator?.name ?? t.role, role: t.role },
                        profileHref: site?.profile_url ?? '/preferences',
                        signOut: signOut(),
                    },
                    preferencesHref: '/preferences',
                    languages,
                    language: locale ?? 'en',
                    onLanguageChange: changeLanguage,
                }}
                crumbs={crumbs}
                status={useStatus(status)}
                commands={useCommands(nav)}
                shortcuts={[{ heading: t.shortcuts.general, shortcuts: generalShortcuts(t.shortcuts) }]}
                goTo={goToKeys(t.shortcuts)}
                singleKeyShortcuts={preferences?.singleKeyShortcuts ?? true}
                onNavigate={(href) => router.visit(href)}
            >
                {children}
            </AppShell>
        </LinkProvider>
    );
}
