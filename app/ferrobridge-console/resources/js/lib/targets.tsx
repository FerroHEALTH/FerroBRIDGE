// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { AppLink, EmptyState, PageHeader, PageTabs, buttonVariants } from '@ferrohealth/ui';
import { Head, setLayoutProps } from '@inertiajs/react';
import { DatabaseIcon, ServerIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { useConsoleMessages } from '@/lang';
import { CheckNow } from '@/lib/connections';
import type { Entry } from '@/types/connections';

/** The views of the FHIR server, each a page of its own. */
export type FhirView = 'overview' | 'capability' | 'security';

/** The views of the OMOP database, each a page of its own. */
export type OmopView = 'overview' | 'tables' | 'vocabulary';

/** The string value of the configuration key `key`, when the running configuration sets one. */
export function configString(entries: readonly Entry[], key: string): string | undefined {
    const entry = entries.find((candidate) => candidate.key === key);
    return entry?.value.kind === 'string' ? entry.value.value : undefined;
}

/** The FHIR server's head and tabs above the view `view`, or the facade that is off. */
export function FhirFrame({
    view,
    base,
    off,
    children,
}: Readonly<{ view: FhirView; base: string | undefined; off: boolean; children: ReactNode }>) {
    const words = useConsoleMessages();
    const t = words.fhir;
    const title = t[view];
    setLayoutProps({
        crumbs: [
            { title: words.connections.title, href: '/connections' },
            ...(view === 'overview'
                ? [{ title: t.title }]
                : [{ title: t.title, href: '/connections/fhir' }, { title }]),
        ],
    });
    return (
        <>
            <Head title={view === 'overview' ? t.title : `${t.title}: ${title}`} />
            <PageHeader title={t.title} description={base ? t.description(base) : t.descriptionNoBase} />
            <PageTabs
                label={t.tabs}
                tabs={[
                    { title: t.overview, href: '/connections/fhir', isActive: view === 'overview' },
                    { title: t.capability, href: '/connections/fhir/capability', isActive: view === 'capability' },
                    { title: t.security, href: '/connections/fhir/security', isActive: view === 'security' },
                ]}
            />
            {off ? (
                <EmptyState icon={<ServerIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            ) : (
                children
            )}
        </>
    );
}

/** The OMOP database's head and tabs above the view `view`, or the lane that is off. */
export function OmopFrame({ view, off, children }: Readonly<{ view: OmopView; off: boolean; children: ReactNode }>) {
    const words = useConsoleMessages();
    const t = words.omop;
    const title = t[view];
    setLayoutProps({
        crumbs: [
            { title: words.connections.title, href: '/connections' },
            ...(view === 'overview'
                ? [{ title: t.title }]
                : [{ title: t.title, href: '/connections/omop' }, { title }]),
        ],
    });
    return (
        <>
            <Head title={view === 'overview' ? t.title : `${t.title}: ${title}`} />
            <PageHeader
                title={t.title}
                description={t.description}
                primary={off ? undefined : <CheckNow id="cdm" />}
                secondary={
                    <AppLink href="/runs" className={buttonVariants({ variant: 'outline' })}>
                        {t.viewRuns}
                    </AppLink>
                }
            />
            <PageTabs
                label={t.tabs}
                tabs={[
                    { title: t.overview, href: '/connections/omop', isActive: view === 'overview' },
                    { title: t.tables, href: '/connections/omop/tables', isActive: view === 'tables' },
                    { title: t.vocabulary, href: '/connections/omop/vocabulary', isActive: view === 'vocabulary' },
                ]}
            />
            {off ? (
                <EmptyState icon={<DatabaseIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            ) : (
                children
            )}
        </>
    );
}
