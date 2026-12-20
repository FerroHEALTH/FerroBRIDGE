// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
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
    SettingSourceBadge,
    SwitchField,
    useFormat,
} from '@ferrohealth/ui';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { FileField, RegisterForm, SettingsFrame } from '@/lib/settings';
import type { General, GeneralFile, RegisterVersion } from '@/types/settings';

/** The form's fields, as `PUT /settings/general` reads them. */
type Draft = { display_name: string; facade: boolean; hl7v2: boolean; change_feed: boolean };

function draftOf(general: General): Draft {
    return { display_name: general.display_name, ...general.lanes };
}

/** The General tab: the bridge's name and which lanes take work, beside what the file sets. */
function GeneralForm({ register }: Readonly<{ register: RegisterVersion<General, GeneralFile> }>) {
    const t = useConsoleMessages().settings;
    const format = useFormat();
    const start = draftOf(register.document);
    const [draft, setDraft] = useState<Draft>(start);
    const file = register.file;
    const attempts = file ? [file.change_feed_max_attempts, file.inbound_max_attempts] : [];
    const lanes = [
        { key: 'facade', label: t.facade, description: t.facadeLine },
        { key: 'hl7v2', label: t.hl7v2, description: t.hl7v2Line },
        { key: 'change_feed', label: t.changeFeed, description: t.changeFeedLine },
    ] as const;
    return (
        <RegisterForm
            action="/settings/general"
            version={register.version}
            start={start}
            draft={draft}
            onReset={() => setDraft(start)}
            save={t.save}
        >
            <Card>
                <CardHeader>
                    <CardTitle>{t.bridge}</CardTitle>
                </CardHeader>
                <CardContent>
                    <FieldGroup className="grid gap-4 sm:grid-cols-2">
                        <Field>
                            <div className="flex items-center justify-between gap-2">
                                <FieldLabel htmlFor="display_name">{t.displayName}</FieldLabel>
                                <SettingSourceBadge source={register.version === 0 ? 'default' : 'runtime'} />
                            </div>
                            <Input
                                id="display_name"
                                name="display_name"
                                maxLength={80}
                                placeholder={t.product}
                                value={draft.display_name}
                                onChange={(event) => setDraft({ ...draft, display_name: event.target.value })}
                            />
                            <FieldDescription>{t.displayNameLine}</FieldDescription>
                        </Field>
                        {file ? (
                            <FileField id="bridge_url" label={t.bridgeUrl} value={file.bridge_url ?? t.notRunning} />
                        ) : null}
                    </FieldGroup>
                </CardContent>
            </Card>
            <Card>
                <CardHeader>
                    <CardTitle>{t.lanes}</CardTitle>
                    <CardDescription>{t.lanesLine}</CardDescription>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                    {lanes.map((lane) => (
                        <SwitchField
                            key={lane.key}
                            name={lane.key}
                            label={lane.label}
                            description={lane.description}
                            checked={draft[lane.key]}
                            onChange={(checked) => setDraft({ ...draft, [lane.key]: checked })}
                        />
                    ))}
                    {file ? (
                        <div className="flex items-center justify-between gap-4">
                            <div className="flex flex-col gap-0.5">
                                <span className="text-sm font-medium">{t.usageReport}</span>
                                <span className="text-sm text-muted-foreground">
                                    {file.usage_report ? t.usageReportOn : t.usageReportOff}
                                </span>
                            </div>
                            <SettingSourceBadge source="file" />
                        </div>
                    ) : null}
                </CardContent>
            </Card>
            {file && attempts.some((each) => each !== null) ? (
                <Card>
                    <CardHeader>
                        <CardTitle>{t.retries}</CardTitle>
                        <CardDescription>{t.retriesLine}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <FieldGroup className="grid gap-4 sm:grid-cols-2">
                            {file.change_feed_max_attempts !== null ? (
                                <FileField
                                    id="change_feed_max_attempts"
                                    label={t.changeFeedAttempts}
                                    value={format.number(file.change_feed_max_attempts)}
                                />
                            ) : null}
                            {file.inbound_max_attempts !== null ? (
                                <FileField
                                    id="inbound_max_attempts"
                                    label={t.inboundAttempts}
                                    value={format.number(file.inbound_max_attempts)}
                                />
                            ) : null}
                        </FieldGroup>
                    </CardContent>
                </Card>
            ) : null}
        </RegisterForm>
    );
}

/** `GET /settings`: the General tab. */
export default function SettingsGeneral({
    register,
}: Readonly<{ register: RegisterVersion<General, GeneralFile> | null }>) {
    return (
        <SettingsFrame tab="general" off={register === null}>
            {register ? <GeneralForm key={register.version} register={register} /> : null}
        </SettingsFrame>
    );
}
