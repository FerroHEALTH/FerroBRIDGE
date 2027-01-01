// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Field,
    FieldDescription,
    FieldGroup,
    FieldLabel,
    Input,
    SwitchField,
    Textarea,
} from '@ferrohealth/ui';
import { router } from '@inertiajs/react';
import { SendIcon } from 'lucide-react';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { FileField, RegisterForm, SettingsFrame } from '@/lib/settings';
import type { Events, Notifications, NotificationsFile, RegisterVersion } from '@/types/settings';

/** The form's fields, as `PUT /settings/notifications` reads them; the addresses one per line. */
type Draft = Events & { email: string; webhook: string };

function draftOf(notifications: Notifications): Draft {
    return { ...notifications.events, email: notifications.email.join('\n'), webhook: notifications.webhook ?? '' };
}

/** The draft as the form sends it: one address a line, the empty lines left out. */
function sent(draft: Draft) {
    return {
        ...draft,
        email: draft.email
            .split('\n')
            .map((line) => line.trim())
            .filter((line) => line !== ''),
    };
}

/** The Notifications tab: which events are sent and where, with a test of what is saved. */
function NotificationsForm({ register }: Readonly<{ register: RegisterVersion<Notifications, NotificationsFile> }>) {
    const t = useConsoleMessages().settings;
    const start = draftOf(register.document);
    const [draft, setDraft] = useState<Draft>(start);
    const [testing, setTesting] = useState(false);
    const mail = register.file?.smtp_host ?? null;
    const events = [
        { key: 'mapping_refusals', label: t.mappingRefusals, description: t.mappingRefusalsLine },
        { key: 'parked', label: t.parked, description: t.parkedLine },
        { key: 'run_refusals', label: t.runRefusals, description: t.runRefusalsLine },
        { key: 'connection_down', label: t.connectionDown, description: t.connectionDownLine },
        { key: 'withdrawal_refused', label: t.withdrawalRefused, description: t.withdrawalRefusedLine },
    ] as const;
    const saved = register.document.email.length > 0 || register.document.webhook !== null;
    const test = () =>
        router.post(
            '/settings/notifications/test',
            {},
            { preserveScroll: true, onStart: () => setTesting(true), onFinish: () => setTesting(false) },
        );
    return (
        <RegisterForm
            action="/settings/notifications"
            version={register.version}
            start={sent(start)}
            draft={sent(draft)}
            onReset={() => setDraft(start)}
            save={t.saveNotifications}
            extra={
                <Button type="button" variant="outline" disabled={!saved || testing} onClick={test}>
                    <SendIcon aria-hidden="true" />
                    {t.test}
                </Button>
            }
        >
            <Card>
                <CardHeader>
                    <CardTitle>{t.events}</CardTitle>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                    {events.map((event) => (
                        <SwitchField
                            key={event.key}
                            name={event.key}
                            label={event.label}
                            description={event.description}
                            checked={draft[event.key]}
                            onChange={(checked) => setDraft({ ...draft, [event.key]: checked })}
                        />
                    ))}
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>{t.destinations}</CardTitle>
                    <CardDescription>{t.destinationsLine}</CardDescription>
                </CardHeader>
                <CardContent>
                    <FieldGroup>
                        <Field data-disabled={mail === null || undefined}>
                            <FieldLabel htmlFor="email">{t.email}</FieldLabel>
                            <Textarea
                                id="email"
                                name="email"
                                rows={3}
                                disabled={mail === null && draft.email === ''}
                                value={draft.email}
                                onChange={(event) => setDraft({ ...draft, email: event.target.value })}
                            />
                            <FieldDescription>{mail === null ? t.emailNoServer : t.emailLine}</FieldDescription>
                        </Field>
                        {mail !== null ? (
                            <FileField
                                id="smtp_host"
                                label={t.smtpHost}
                                value={mail}
                                hint={register.file?.smtp_from ? t.sendsAs(register.file.smtp_from) : undefined}
                            />
                        ) : null}
                        <Field>
                            <FieldLabel htmlFor="webhook">{t.webhook}</FieldLabel>
                            <Input
                                id="webhook"
                                name="webhook"
                                type="url"
                                placeholder="https://"
                                value={draft.webhook}
                                onChange={(event) => setDraft({ ...draft, webhook: event.target.value })}
                            />
                            <FieldDescription>{t.webhookLine}</FieldDescription>
                        </Field>
                    </FieldGroup>
                </CardContent>
            </Card>
        </RegisterForm>
    );
}

/** `GET /settings/notifications`: the Notifications tab. */
export default function SettingsNotifications({
    register,
}: Readonly<{ register: RegisterVersion<Notifications, NotificationsFile> | null }>) {
    return (
        <SettingsFrame tab="notifications" off={register === null}>
            {register ? <NotificationsForm key={register.version} register={register} /> : null}
        </SettingsFrame>
    );
}
