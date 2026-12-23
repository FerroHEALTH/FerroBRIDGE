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
    ChoiceField,
    ConfirmDialog,
    DefinitionList,
    EmptyState,
    Field,
    FieldDescription,
    FieldLabel,
    FileDropzone,
    Input,
    PageHeader,
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    buttonVariants,
    useFormat,
    type Tone,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import { CircleAlertIcon, CircleOffIcon, DownloadIcon, UploadIcon } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { useConsoleMessages } from '@/lang';
import { DiagnosticList } from '@/lib/mappings';
import type { LoadReport, RevisionSummary, VersionsPage } from '@/types/mappings';

type RevisionState = 'running' | 'waiting' | 'ran' | 'recorded';

const stateTones: Record<RevisionState, Tone> = { running: 'ok', waiting: 'info', ran: 'neutral', recorded: 'neutral' };

/** Where a revision stands: the one that runs, an import that waits, one that ran before, or one that never ran. */
function stateOf(revision: RevisionSummary, running: string | null): RevisionState {
    if (revision.id === running) {
        return 'running';
    }
    if (!revision.applied) {
        return revision.origin === 'import' ? 'waiting' : 'recorded';
    }
    return 'ran';
}

/** The sheet that imports a mapping-set ZIP, checked against the running set and kept as a revision. */
function ImportSheet({
    open,
    onOpenChange,
    running,
}: Readonly<{ open: boolean; onOpenChange: (open: boolean) => void; running: string | null }>) {
    const t = useConsoleMessages().versions;
    const [archive, setArchive] = useState<File | null>(null);
    const [after, setAfter] = useState('record');
    const [reason, setReason] = useState('');
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [processing, setProcessing] = useState(false);
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (archive === null) {
            return;
        }
        router.post(
            '/versions/import',
            { archive, reason: reason.trim(), after, ...(running ? { running } : {}) },
            {
                forceFormData: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onError: (failed) => setErrors(failed),
                onSuccess: () => onOpenChange(false),
            },
        );
    };
    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent size="md">
                <form onSubmit={submit} className="flex h-full flex-col">
                    <SheetHeader>
                        <SheetTitle>{t.importTitle}</SheetTitle>
                        <SheetDescription>{t.importLine}</SheetDescription>
                    </SheetHeader>
                    <div className="flex flex-1 flex-col gap-6 overflow-y-auto px-4">
                        <FileDropzone
                            label={t.archive}
                            description={t.archiveHint}
                            accept=".zip,application/zip"
                            name="archive"
                            file={archive}
                            onChange={setArchive}
                            {...(errors.archive ? { error: errors.archive } : {})}
                        />
                        <ChoiceField
                            legend={t.after}
                            name="after"
                            value={after}
                            onChange={setAfter}
                            choices={[
                                { value: 'record', title: t.record, description: t.recordLine },
                                { value: 'apply', title: t.applyNow, description: t.applyNowLine },
                            ]}
                        />
                        <Field data-invalid={errors.reason ? true : undefined}>
                            <FieldLabel htmlFor="import-reason">{t.reason}</FieldLabel>
                            <Input
                                id="import-reason"
                                value={reason}
                                maxLength={200}
                                placeholder={t.importReasonHint}
                                onChange={(event) => setReason(event.target.value)}
                            />
                            <FieldDescription>{errors.reason ?? t.reasonHint}</FieldDescription>
                        </Field>
                    </div>
                    <SheetFooter>
                        <Button type="submit" disabled={processing || archive === null || reason.trim() === ''}>
                            {t.import}
                        </Button>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                    </SheetFooter>
                </form>
            </SheetContent>
        </Sheet>
    );
}

/** The confirmation of an apply or a roll back, with the reason the bridge records in its audit trail. */
function ApplyDialog({
    revision,
    running,
    rollBack,
    open,
    onOpenChange,
}: Readonly<{
    revision: RevisionSummary;
    running: string | null;
    rollBack: boolean;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useConsoleMessages().versions;
    const [reason, setReason] = useState('');
    const [processing, setProcessing] = useState(false);
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={rollBack ? t.rollBackTitle(revision.id) : t.applyTitle(revision.id)}
            description={t.applyLine(revision.id, running)}
            confirmLabel={rollBack ? t.rollBack : t.apply}
            processing={processing || reason.trim() === ''}
            onConfirm={() =>
                router.post(
                    `/versions/${revision.id}/apply`,
                    { reason: reason.trim(), ...(running ? { running } : {}) },
                    {
                        onStart: () => setProcessing(true),
                        onFinish: () => {
                            setProcessing(false);
                            onOpenChange(false);
                        },
                    },
                )
            }
        >
            <Field>
                <FieldLabel htmlFor="apply-reason">{t.reason}</FieldLabel>
                <Input
                    id="apply-reason"
                    value={reason}
                    maxLength={200}
                    onChange={(event) => setReason(event.target.value)}
                />
            </Field>
        </ConfirmDialog>
    );
}

/** The refusal of an apply or an import: the set does not compile with the revision's files. */
function Refusal({ report }: Readonly<{ report: LoadReport }>) {
    const t = useConsoleMessages().versions;
    return (
        <Alert variant="destructive">
            <CircleAlertIcon aria-hidden="true" />
            <AlertTitle>{t.refusedTitle}</AlertTitle>
            <AlertDescription>
                <DiagnosticList diagnostics={report.diagnostics.slice(0, 5)} />
            </AlertDescription>
        </Alert>
    );
}

/** The revisions of the mapping set, one beside the list with its changes, its apply and the import. */
export default function VersionsIndex({
    versions,
    check,
}: Readonly<{ versions: VersionsPage | null; check: LoadReport | null }>) {
    const t = useConsoleMessages().versions;
    const format = useFormat();
    const [importing, setImporting] = useState(() => new URLSearchParams(globalThis.location?.search).has('import'));
    const [applying, setApplying] = useState(false);
    setLayoutProps({ crumbs: [{ title: t.title }] });
    const author = (subject: string) => (subject === '-' ? t.system : subject);

    if (versions === null) {
        return (
            <>
                <Head title={t.title} />
                <PageHeader title={t.title} description={t.description} />
                <EmptyState icon={<CircleOffIcon aria-hidden="true" />} title={t.off} description={t.offLine} />
            </>
        );
    }
    const { running, revisions, selected } = versions;
    const picked = selected?.revision;
    const pickedState = picked ? stateOf(picked, running) : null;

    return (
        <>
            <Head title={picked ? `${t.title}: ${t.revision(picked.id)}` : t.title} />
            <PageHeader
                title={t.title}
                description={t.description}
                secondary={
                    <Button variant="outline" onClick={() => setImporting(true)}>
                        <UploadIcon aria-hidden="true" />
                        {t.import}
                    </Button>
                }
            />
            {check ? <Refusal report={check} /> : null}
            <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_22rem]">
                <div className="min-w-0 rounded-md border">
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.revisionColumn}</TableHead>
                                <TableHead>{t.origin}</TableHead>
                                <TableHead className="hidden md:table-cell">{t.author}</TableHead>
                                <TableHead className="hidden sm:table-cell">{t.recorded}</TableHead>
                                <TableHead>{t.state}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {revisions.map((revision) => {
                                const state = stateOf(revision, running);
                                const on = revision.id === picked?.id;
                                return (
                                    <TableRow key={revision.id} className={on ? 'bg-muted' : undefined}>
                                        <TableCell oneLine>
                                            <AppLink
                                                href={`/versions/${revision.id}`}
                                                aria-current={on ? 'page' : undefined}
                                                className="font-medium tabular-nums underline-offset-4 hover:underline"
                                            >
                                                {revision.id}
                                            </AppLink>
                                        </TableCell>
                                        <TableCell className="min-w-40">
                                            <span className="flex min-w-0 flex-col">
                                                <span>{t.origins[revision.origin]}</span>
                                                <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]">
                                                    {revision.reason}
                                                </span>
                                                <span className="text-xs text-muted-foreground sm:hidden">
                                                    {format.moment(revision.time)}
                                                </span>
                                            </span>
                                        </TableCell>
                                        <TableCell className="hidden md:table-cell">
                                            {author(revision.author)}
                                        </TableCell>
                                        <TableCell oneLine className="hidden sm:table-cell">
                                            {format.moment(revision.time)}
                                        </TableCell>
                                        <TableCell oneLine>
                                            <StatusBadge tone={stateTones[state]}>{t.states[state]}</StatusBadge>
                                        </TableCell>
                                    </TableRow>
                                );
                            })}
                        </TableBody>
                    </Table>
                </div>
                {picked && selected && pickedState ? (
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.revision(picked.id)}</CardTitle>
                            <CardDescription className="flex flex-wrap items-center gap-2">
                                <StatusBadge tone={stateTones[pickedState]}>{t.states[pickedState]}</StatusBadge>
                                <span>{format.moment(picked.time)}</span>
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-4">
                            <DefinitionList
                                items={[
                                    { id: 'origin', label: t.origin, value: t.origins[picked.origin] },
                                    { id: 'parent', label: t.recordedOver, value: picked.parent ?? t.none },
                                    ...(selected.source
                                        ? [{ id: 'source', label: t.restored, value: selected.source }]
                                        : []),
                                    { id: 'author', label: t.author, value: author(picked.author) },
                                    { id: 'reason', label: t.reason, value: picked.reason },
                                    { id: 'files', label: t.files, value: format.number(picked.files) },
                                ]}
                            />
                            <div className="flex flex-col gap-2">
                                <p className="text-sm font-medium">{t.against}</p>
                                {selected.changes.length === 0 ? (
                                    <p className="text-sm text-muted-foreground">{t.same}</p>
                                ) : (
                                    <ul className="flex flex-col gap-1 text-sm">
                                        {selected.changes.map((change) => (
                                            <li key={change.path} className="flex items-baseline gap-2">
                                                <span className="w-4 shrink-0 font-mono" aria-hidden="true">
                                                    {change.change === 'added'
                                                        ? '+'
                                                        : change.change === 'removed'
                                                          ? '−'
                                                          : '~'}
                                                </span>
                                                <span className="sr-only">{t.changes[change.change]}</span>
                                                <code className="min-w-0 flex-1 text-xs [overflow-wrap:anywhere]">
                                                    {change.path}
                                                </code>
                                                <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                                                    {t.lines(change.added, change.removed)}
                                                </span>
                                            </li>
                                        ))}
                                    </ul>
                                )}
                            </div>
                            <div className="flex flex-wrap gap-2">
                                {pickedState === 'running' ? null : (
                                    <>
                                        <Button onClick={() => setApplying(true)}>
                                            {pickedState === 'waiting' || pickedState === 'recorded'
                                                ? t.applyRevision(picked.id)
                                                : t.rollBackTo}
                                        </Button>
                                        <ApplyDialog
                                            revision={picked}
                                            running={running}
                                            rollBack={pickedState === 'ran'}
                                            open={applying}
                                            onOpenChange={setApplying}
                                        />
                                    </>
                                )}
                                <a
                                    href={`/versions/${picked.id}/export`}
                                    className={buttonVariants({ variant: 'outline' })}
                                    download
                                >
                                    <DownloadIcon aria-hidden="true" />
                                    {t.exportRevision}
                                </a>
                            </div>
                        </CardContent>
                    </Card>
                ) : null}
            </div>
            <ImportSheet open={importing} onOpenChange={setImporting} running={running} />
        </>
    );
}
