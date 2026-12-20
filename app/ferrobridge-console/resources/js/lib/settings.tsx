// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    Button,
    EmptyState,
    Field,
    FieldDescription,
    FieldLabel,
    Input,
    PageHeader,
    PageTabs,
    SettingSourceBadge,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps, usePage } from '@inertiajs/react';
import { DatabaseIcon, TriangleAlertIcon } from 'lucide-react';
import { useState, type FormEvent, type ReactNode } from 'react';

import { useConsoleMessages } from '@/lang';

/** A tab of the settings. */
export type SettingsTab = 'general' | 'users' | 'notifications' | 'logging';

const hrefs: Record<SettingsTab, string> = {
    general: '/settings',
    users: '/settings/users',
    notifications: '/settings/notifications',
    logging: '/settings/logging',
};

/** The settings' head and tabs above the tab `tab`, or the line that the bridge keeps no register. */
export function SettingsFrame({
    tab,
    off,
    children,
}: Readonly<{ tab: SettingsTab; off: boolean; children: ReactNode }>) {
    const words = useConsoleMessages();
    const t = words.settings;
    setLayoutProps({
        crumbs:
            tab === 'general' ? [{ title: t.title }] : [{ title: t.title, href: '/settings' }, { title: t.tabs[tab] }],
    });
    return (
        <>
            <Head title={tab === 'general' ? t.title : `${t.title}: ${t.tabs[tab]}`} />
            <PageHeader title={t.title} description={t.description} />
            <PageTabs
                label={t.tabsLabel}
                tabs={(['general', 'users', 'notifications', 'logging'] as const).map((each) => ({
                    title: t.tabs[each],
                    href: hrefs[each],
                    isActive: each === tab,
                }))}
            />
            {off ? (
                <EmptyState icon={<DatabaseIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            ) : (
                children
            )}
        </>
    );
}

/** A value the configuration file sets, shown read-only with its source. */
export function FileField({
    id,
    label,
    value,
    hint,
}: Readonly<{ id: string; label: string; value: string; hint?: string }>) {
    return (
        <Field data-disabled>
            <div className="flex items-center justify-between gap-2">
                <FieldLabel htmlFor={id}>{label}</FieldLabel>
                <SettingSourceBadge source="file" />
            </div>
            <Input id={id} value={value} readOnly disabled />
            {hint ? <FieldDescription>{hint}</FieldDescription> : null}
        </Field>
    );
}

/**
 * The form of one register: the rule the bridge refused, the fields, and Save and Reset. A save sends
 * `draft` with the version the page read, so a save over a newer version is refused.
 */
export function RegisterForm<D extends object>({
    action,
    version,
    start,
    draft,
    onReset,
    save,
    extra,
    children,
}: Readonly<{
    action: string;
    version: number;
    start: D;
    draft: D;
    onReset: () => void;
    save: string;
    extra?: ReactNode;
    children: ReactNode;
}>) {
    const t = useConsoleMessages().settings;
    const errors = usePage().props.errors as Record<string, string | undefined>;
    const [saving, setSaving] = useState(false);
    const changed = JSON.stringify(start) !== JSON.stringify(draft);
    const submit = (event: FormEvent) => {
        event.preventDefault();
        router.put(
            action,
            { version, ...draft },
            { preserveScroll: true, onStart: () => setSaving(true), onFinish: () => setSaving(false) },
        );
    };
    return (
        <form className="flex max-w-3xl flex-col gap-6" onSubmit={submit}>
            {errors.settings ? (
                <Alert variant="destructive">
                    <TriangleAlertIcon aria-hidden="true" />
                    <AlertTitle>{t.refused}</AlertTitle>
                    <AlertDescription>{errors.settings}</AlertDescription>
                </Alert>
            ) : null}
            {children}
            <div className="flex flex-wrap items-center gap-2">
                <Button type="submit" disabled={!changed || saving}>
                    {save}
                </Button>
                <Button type="button" variant="outline" disabled={!changed || saving} onClick={onReset}>
                    {t.reset}
                </Button>
                {extra}
            </div>
        </form>
    );
}
