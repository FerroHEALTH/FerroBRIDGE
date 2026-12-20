// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Field,
    FieldDescription,
    FieldGroup,
    FieldLabel,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    SettingSourceBadge,
} from '@ferrohealth/ui';
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import { FileField, RegisterForm, SettingsFrame } from '@/lib/settings';
import type { Level, Logging, LoggingFile, RegisterVersion } from '@/types/settings';

/** The levels in the order the select offers them; `file` is the file's filter alone. */
const levels = ['file', 'error', 'warn', 'info', 'debug'] as const;

/** The Logging tab: the level of the bridge's own lines, beside what the file sets. */
function LoggingForm({ register }: Readonly<{ register: RegisterVersion<Logging, LoggingFile> }>) {
    const t = useConsoleMessages().settings;
    const start = { level: register.document.level };
    const [draft, setDraft] = useState<{ level: Level | null }>(start);
    const file = register.file;
    const items = levels.map((level) => ({
        value: level,
        label: level === 'file' ? t.levelFile(file?.filter ?? '') : t.levels[level],
    }));
    return (
        <RegisterForm
            action="/settings/logging"
            version={register.version}
            start={start}
            draft={draft}
            onReset={() => setDraft(start)}
            save={t.saveLogging}
        >
            <Card>
                <CardHeader>
                    <CardTitle>{t.logs}</CardTitle>
                </CardHeader>
                <CardContent>
                    <FieldGroup className="grid gap-4 sm:grid-cols-2">
                        <Field>
                            <div className="flex items-center justify-between gap-2">
                                <FieldLabel id="level-label">{t.level}</FieldLabel>
                                <SettingSourceBadge source={register.version === 0 ? 'default' : 'runtime'} />
                            </div>
                            <Select
                                items={items}
                                value={draft.level ?? 'file'}
                                onValueChange={(value) =>
                                    setDraft({ level: value === 'file' || value === null ? null : (value as Level) })
                                }
                            >
                                <SelectTrigger aria-labelledby="level-label" className="w-full">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {items.map((item) => (
                                        <SelectItem key={item.value} value={item.value}>
                                            {item.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                            <FieldDescription>{t.debugLasts}</FieldDescription>
                        </Field>
                        {file ? (
                            <>
                                <FileField id="format" label={t.format} value={t.formats[file.format]} />
                                <FileField id="otlp" label={t.otlp} value={file.otlp ? t.otlpOn : t.otlpOff} />
                            </>
                        ) : null}
                    </FieldGroup>
                </CardContent>
            </Card>
        </RegisterForm>
    );
}

/** `GET /settings/logging`: the Logging tab. */
export default function SettingsLogging({
    register,
}: Readonly<{ register: RegisterVersion<Logging, LoggingFile> | null }>) {
    return (
        <SettingsFrame tab="logging" off={register === null}>
            {register ? <LoggingForm key={register.version} register={register} /> : null}
        </SettingsFrame>
    );
}
