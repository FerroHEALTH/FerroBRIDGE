// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    AppLink,
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Input,
    PageHeader,
    StatusBadge,
    Textarea,
    buttonVariants,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { useEffect, useId, useRef, useState, type FormEvent } from 'react';

import { useConsoleMessages } from '@/lang';
import { plain } from '@/lib/diff';
import { against, newerThan, type Version } from '@/lib/draft';
import { DiagnosticList, fileHref, mappingName } from '@/lib/mappings';
import { TextBlock } from '@/lib/test';
import type { Draft, LoadReport } from '@/types/mappings';

/** The verdict of the last check over this draft's path: its errors, else whether it compiles. */
function Verdict({ report, path }: Readonly<{ report: LoadReport; path: string }>) {
    const m = useConsoleMessages();
    const t = m.editor;
    const own = report.diagnostics.filter((diagnostic) => diagnostic.file === path);
    const others = report.diagnostics.length - own.length;
    const errors = report.diagnostics.filter((diagnostic) => diagnostic.severity === 'error').length;
    const warnings = report.diagnostics.length - errors;
    return (
        <div role="status" className="flex flex-col gap-3">
            <div className="flex flex-col gap-1">
                <StatusBadge tone={report.clean ? 'ok' : 'bad'}>{report.clean ? t.compiles : t.error}</StatusBadge>
                <p className="text-sm font-medium">{report.clean ? t.compilesTitle : t.errorTitle}</p>
                <p className="text-sm text-muted-foreground">{t.counted(errors, warnings, report.clean)}</p>
            </div>
            {own.length > 0 ? <DiagnosticList diagnostics={own} /> : null}
            {others > 0 ? <p className="text-sm text-muted-foreground">{t.otherFiles(others)}</p> : null}
        </div>
    );
}

/**
 * The newest text of a file that changed since the draft was started, against the draft, with the two
 * ways on. Until the reader picks one, nothing is saved. It takes the focus when it appears, so a
 * reader at the Save button is brought to it and a screen reader says it.
 */
function Newer({
    newest,
    draft,
    onTake,
    onKeep,
}: Readonly<{ newest: Version; draft: string; onTake: () => void; onKeep: () => void }>) {
    const t = useConsoleMessages().editor;
    const panel = useRef<HTMLDivElement>(null);
    const title = useId();
    useEffect(() => panel.current?.focus(), []);
    const lines = against(newest.source, draft);
    return (
        <Card ref={panel} tabIndex={-1} role="group" aria-labelledby={title} className="min-w-0">
            <CardHeader>
                <CardTitle id={title}>{t.newerTitle}</CardTitle>
                <CardDescription>{t.newerLine}</CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                <p className="text-sm">{lines === null ? t.tooLong : t.newerLegend}</p>
                <TextBlock
                    label={lines === null ? t.newestLabel : t.againstLabel}
                    lines={lines ?? plain(newest.source)}
                />
                <Alert>
                    <AlertTitle>{t.chooseTitle}</AlertTitle>
                    <AlertDescription>{t.chooseLine}</AlertDescription>
                </Alert>
                <div className="flex flex-wrap gap-2">
                    <Button type="button" onClick={onTake}>
                        {t.takeNewest}
                    </Button>
                    <Button type="button" variant="outline" onClick={onKeep}>
                        {t.keepDraft}
                    </Button>
                </div>
            </CardContent>
        </Card>
    );
}

/** The editor: a draft of a console file, its check against the running set, and its save. */
export default function MappingsEdit({ draft }: Readonly<{ draft: Draft }>) {
    const m = useConsoleMessages();
    const t = m.editor;
    const file = draft.file;
    const [path, setPath] = useState(file?.path ?? '');
    const [text, setText] = useState(draft.source);
    // The version the draft was started from. A check and a refused save reload the props with the
    // newest version, so this moves only when the reader chooses.
    const now = file ? { sha256: file.sha256, source: draft.source } : null;
    const [base, setBase] = useState<Version | null>(now);
    const newer = newerThan(base, now);
    // The digest the header names: the text the draft came from, which keeping the draft does not change.
    const [openedAt, setOpenedAt] = useState(file?.sha256 ?? null);
    const [reason, setReason] = useState('');
    const [checked, setChecked] = useState<string | null>(null);
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [processing, setProcessing] = useState(false);
    const title = file ? t.title(mappingName(file)) : t.newTitle;
    setLayoutProps({
        crumbs: file
            ? [
                  { title: m.mappings.title, href: '/mappings' },
                  { title: mappingName(file), href: fileHref('source', file.path) },
                  { title: t.edit },
              ]
            : [{ title: m.mappings.title, href: '/mappings' }, { title: t.newTitle }],
    });
    const blocked = draft.check !== null && !draft.check.clean && checked === text;
    const options = {
        preserveState: true,
        preserveScroll: true,
        onStart: () => setProcessing(true),
        onFinish: () => setProcessing(false),
        onError: (failed: Record<string, string>) => setErrors(failed),
    };
    const check = () => {
        setErrors({});
        router.post('/mappings/check', { path, draft: text }, { ...options, onSuccess: () => setChecked(text) });
    };
    const save = (event: FormEvent) => {
        event.preventDefault();
        setErrors({});
        router.post(
            '/mappings/save',
            { path, draft: text, reason: reason.trim(), ...(base ? { sha256: base.sha256 } : {}) },
            { ...options, onSuccess: () => setChecked(text) },
        );
    };

    return (
        <>
            <Head title={title} />
            <PageHeader title={title} description={openedAt ? t.openedAt(openedAt.slice(0, 12)) : t.newLine} />
            {newer ? (
                <Newer
                    key={newer.sha256}
                    newest={newer}
                    draft={text}
                    onTake={() => {
                        setText(newer.source);
                        setBase(newer);
                        setOpenedAt(newer.sha256);
                        setChecked(null);
                    }}
                    onKeep={() => setBase(newer)}
                />
            ) : null}
            <form onSubmit={save} className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_22rem]">
                <Card className="min-w-0">
                    <CardHeader>
                        <CardTitle className="font-mono text-sm">{path || t.untitled}</CardTitle>
                        <CardDescription>{t.draftLine}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <Field data-invalid={errors.draft ? true : undefined}>
                            <FieldLabel htmlFor="mapping-draft">{t.draft}</FieldLabel>
                            <Textarea
                                id="mapping-draft"
                                value={text}
                                onChange={(event) => setText(event.target.value)}
                                spellCheck={false}
                                rows={24}
                                className="font-mono text-xs leading-5"
                                aria-invalid={errors.draft ? true : undefined}
                            />
                            {errors.draft ? <FieldError>{errors.draft}</FieldError> : null}
                        </Field>
                    </CardContent>
                </Card>
                <div className="flex min-w-0 flex-col gap-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.check}</CardTitle>
                            <CardDescription>{t.checkLine}</CardDescription>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-4">
                            {draft.check ? <Verdict report={draft.check} path={path} /> : null}
                            <div>
                                <Button
                                    type="button"
                                    variant="outline"
                                    onClick={check}
                                    disabled={processing || path.trim() === '' || text.trim() === ''}
                                >
                                    {draft.check ? t.checkAgain : t.checkNow}
                                </Button>
                            </div>
                        </CardContent>
                    </Card>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.save}</CardTitle>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-4">
                            <Field data-invalid={errors.path ? true : undefined}>
                                <FieldLabel htmlFor="mapping-path">{t.path}</FieldLabel>
                                <Input
                                    id="mapping-path"
                                    value={path}
                                    onChange={(event) => setPath(event.target.value)}
                                    readOnly={file !== null}
                                    className="font-mono"
                                    aria-invalid={errors.path ? true : undefined}
                                />
                                <FieldDescription>{t.pathHint}</FieldDescription>
                                {errors.path ? <FieldError>{errors.path}</FieldError> : null}
                            </Field>
                            <Field data-invalid={errors.reason ? true : undefined}>
                                <FieldLabel htmlFor="mapping-reason">{t.reason}</FieldLabel>
                                <Input
                                    id="mapping-reason"
                                    value={reason}
                                    maxLength={200}
                                    onChange={(event) => setReason(event.target.value)}
                                    aria-invalid={errors.reason ? true : undefined}
                                />
                                <FieldDescription>{t.reasonHint}</FieldDescription>
                                {errors.reason ? <FieldError>{errors.reason}</FieldError> : null}
                            </Field>
                            {newer ? <p className="text-sm text-muted-foreground">{t.chooseFirst}</p> : null}
                            <div className="flex flex-wrap gap-2">
                                <Button
                                    type="submit"
                                    disabled={
                                        processing ||
                                        blocked ||
                                        newer !== null ||
                                        reason.trim() === '' ||
                                        path.trim() === ''
                                    }
                                >
                                    {t.saveAndReload}
                                </Button>
                                <AppLink
                                    href={file ? fileHref('source', file.path) : '/mappings'}
                                    className={buttonVariants({ variant: 'ghost' })}
                                >
                                    {t.discard}
                                </AppLink>
                            </div>
                        </CardContent>
                    </Card>
                </div>
            </form>
        </>
    );
}
