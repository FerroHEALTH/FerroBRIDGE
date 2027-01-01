// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    Checkbox,
    ConfirmDialog,
    DefinitionList,
    Label,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Textarea,
    type Tone,
} from '@ferrohealth/ui';
import { router } from '@inertiajs/react';
import { TriangleAlertIcon } from 'lucide-react';
import { useEffect, useState } from 'react';

import { useConsoleMessages } from '@/lang';
import type { Assignee, FailureState, FailureSummary, Merge } from '@/types/failures';

/** The tone each state of a failure takes: what needs a change, what waits, what is closed. */
export const stateTones: Record<FailureState, Tone> = {
    'needs-mapping-change': 'bad',
    'waiting-to-retry': 'info',
    parked: 'warn',
    'needs-decision': 'warn',
    resolved: 'ok',
    dismissed: 'neutral',
};

/** Whether a failure in `state` is open, and so may be retried, assigned or dismissed. */
export function isOpen(state: FailureState): boolean {
    return state !== 'resolved' && state !== 'dismissed';
}

/** The reason code of the entry on the words of one sender, whatever patient has them. */
export const WORDS_OF_SENDER = 'allergy-stored-in-words';

/** Whether the entry asks about allergies that came in words, also when it lists none any more. */
export function isOnWords(failure: FailureSummary): boolean {
    return [WORDS_OF_SENDER, 'allergy-in-words-beside-another'].includes(failure.reason_code);
}

/**
 * Whether the bridge blanked the last message of such an entry, since a patient of its sender was
 * erased (`failures` in `ferrobridge-server`).
 */
export function isMessageGone(failure: FailureSummary): boolean {
    return isOnWords(failure) && failure.record === 'erased';
}

/** A failure's number as the console shows it. */
export function failureLabel(id: number): string {
    return `F-${id}`;
}

/** The name an assignee goes by: the name their token carried, or the subject the bridge keeps. */
export function assigneeName(subject: string, assignees: readonly Assignee[]): string {
    return assignees.find((assignee) => assignee.subject === subject)?.name ?? subject;
}

/** What the read of the merge of one entry came to: `undefined` while it is under way. */
type MergeRead = { merge: Merge | null } | 'failed' | undefined;

/**
 * The merge the entry `id` is about, read each time `isAsked` turns true, since a row of the list does
 * not say it. `null` asks nothing.
 */
function useMergeOf(id: number | null, isAsked: boolean): MergeRead {
    const [read, setRead] = useState<MergeRead>();
    useEffect(() => {
        if (id === null || !isAsked) return;
        const leaving = new AbortController();
        fetch(`/failures/${id}/merge`, { credentials: 'same-origin', cache: 'no-store', signal: leaving.signal })
            .then(async (answer) => {
                if (!answer.ok) throw new Error(String(answer.status));
                const merge = (await answer.json()) as Merge | null;
                if (!leaving.signal.aborted) setRead({ merge });
            })
            .catch(() => {
                if (!leaving.signal.aborted) setRead('failed');
            });
        return () => {
            leaving.abort();
            setRead(undefined);
        };
    }, [id, isAsked]);
    return read;
}

/** The two numbers of a merge that nobody compares, and the box an operator ticks who did. */
function TwoNumbers({
    merge,
    isCompared,
    onCompared,
}: Readonly<{ merge: Merge; isCompared: boolean; onCompared: (isCompared: boolean) => void }>) {
    const { failures: t, failure } = useConsoleMessages();
    return (
        <>
            <DefinitionList
                items={[
                    { id: 'from', label: failure.merge.from, value: <span className="font-mono">{merge.from}</span> },
                    { id: 'into', label: failure.merge.into, value: <span className="font-mono">{merge.into}</span> },
                ]}
            />
            {merge.into_applied_since ? (
                <Alert>
                    <TriangleAlertIcon aria-hidden="true" className="stroke-warn" />
                    <AlertTitle>{failure.merge.since}</AlertTitle>
                    <AlertDescription>{failure.merge.sinceLine}</AlertDescription>
                </Alert>
            ) : null}
            <Label className="items-start gap-3 py-1 leading-normal">
                <Checkbox
                    className="mt-0.5"
                    checked={isCompared}
                    onCheckedChange={(checked) => onCompared(checked === true)}
                />
                {t.confirming.compared}
            </Label>
        </>
    );
}

/**
 * The confirmation of a retry, a dismissal, a move or that two are one patient, with the reason the
 * bridge records in its audit trail. A merge that the bridge compares with nobody shows its two numbers
 * and waits until the operator says that they did. `merge` is that of the one entry, and a retry from the
 * list, which leaves it out, reads it when the dialog opens. The bridge goes back to the page with a notice of what became of each failure.
 */
export function SettleDialog({
    action,
    ids,
    merge: shown,
    open,
    onOpenChange,
    onDone,
}: Readonly<{
    action:
        | 'retry'
        | 'dismiss'
        | 'close'
        | 'settled'
        | 'some-unstored'
        | 'move'
        | 'same-patient'
        | 'other-has-own-number'
        | 'was-one-patient';
    ids: readonly number[];
    merge?: Merge | null;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onDone?: () => void;
}>) {
    const t = useConsoleMessages().failures;
    const [reason, setReason] = useState('');
    const [processing, setProcessing] = useState(false);
    const words = {
        retry: t.retrying,
        dismiss: t.dismissing,
        close: t.closing,
        settled: t.settled,
        'some-unstored': t.someUnstored,
        move: t.moving,
        'same-patient': t.samePatient,
        'other-has-own-number': t.otherHasOwnNumber,
        'was-one-patient': t.wasOnePatient,
    }[action];
    // Both say that the number of a dismissed question has one patient now, and why.
    const because = action === 'other-has-own-number' || action === 'was-one-patient' ? action : null;
    // Closing an entry that a person looked into is a dismissal in the operator API.
    const route = because
        ? 'one-patient-now'
        : ['close', 'settled', 'some-unstored'].includes(action)
          ? 'dismiss'
          : action;
    const asks = action === 'retry' && shown === undefined && ids.length === 1;
    const read = useMergeOf(asks ? (ids[0] ?? null) : null, open);
    const one = shown ?? (typeof read === 'object' ? read.merge : null);
    const merge = one?.needs_confirmation ? one : null;
    // Another state of the merge is another object, so what was ticked for the one before does not hold.
    const [compared, setCompared] = useState<Merge | null>(null);
    const isReady = merge ? compared === merge : !asks || typeof read === 'object';
    const change = (next: boolean) => {
        setCompared(null);
        onOpenChange(next);
    };
    const field = `failure-${action}-reason`;
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={change}
            title={merge ? t.confirming.title : words.title(ids.length)}
            description={merge ? t.confirming.line : words.line}
            confirmLabel={merge ? t.confirming.confirm : words.confirm}
            destructive={action === 'dismiss'}
            processing={processing || !isReady || reason.trim() === ''}
            onConfirm={() =>
                router.post(
                    action === 'move' ? `/failures/${ids[0]}/move` : `/failures/${route}`,
                    action === 'move'
                        ? { reason: reason.trim() }
                        : {
                              ids: [...ids],
                              reason: reason.trim(),
                              ...(because ? { because } : {}),
                              ...(merge ? { confirmed: merge } : {}),
                          },
                    {
                        onStart: () => setProcessing(true),
                        onFinish: () => setProcessing(false),
                        onSuccess: () => {
                            setReason('');
                            change(false);
                            onDone?.();
                        },
                    },
                )
            }
        >
            <div className="grid gap-2">
                {merge ? (
                    <TwoNumbers
                        merge={merge}
                        isCompared={compared === merge}
                        onCompared={(isCompared) => setCompared(isCompared ? merge : null)}
                    />
                ) : null}
                {asks && read === 'failed' ? (
                    <Alert variant="destructive">
                        <AlertTitle>{t.confirming.unread}</AlertTitle>
                        <AlertDescription>{t.confirming.unreadLine}</AlertDescription>
                    </Alert>
                ) : null}
                {because ? (
                    <Alert variant="destructive">
                        <AlertDescription>{t.onePatientNowHarm}</AlertDescription>
                    </Alert>
                ) : null}
                <Label htmlFor={field}>{t.reasonField}</Label>
                <Textarea
                    id={field}
                    value={reason}
                    maxLength={200}
                    required
                    aria-describedby={`${field}-hint`}
                    onChange={(event) => setReason(event.target.value)}
                />
                <p id={`${field}-hint`} className="text-sm text-muted-foreground">
                    {t.reasonHint}
                </p>
            </div>
        </ConfirmDialog>
    );
}

/**
 * Whether nothing of the message `failure` is about is stored, and nobody keeps a copy of it: its number is another
 * patient's now.
 */
export function isUnstored(failure: FailureSummary): boolean {
    return failure.lane !== 'patient-record' && failure.reason_code === 'number-of-another-patient-now';
}

/** The assignment of the selected failures to an operator the bridge knows, or to nobody. */
export function AssignDialog({
    ids,
    assignees,
    current,
    open,
    onOpenChange,
    onDone,
}: Readonly<{
    ids: readonly number[];
    assignees: readonly Assignee[];
    current?: string | null;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onDone?: () => void;
}>) {
    const t = useConsoleMessages().failures;
    const nobody = '';
    const [chosen, setChosen] = useState<string>(current ?? nobody);
    const [processing, setProcessing] = useState(false);
    const items = [
        { value: nobody, label: t.nobody },
        ...assignees.map((assignee) => ({ value: assignee.subject, label: assignee.name ?? assignee.subject })),
    ];
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.assigning.title(ids.length)}
            description={t.assigning.line}
            confirmLabel={t.assigning.confirm}
            processing={processing}
            onConfirm={() =>
                router.post(
                    '/failures/assign',
                    { ids: [...ids], assignee: chosen === nobody ? null : chosen },
                    {
                        onStart: () => setProcessing(true),
                        onFinish: () => setProcessing(false),
                        onSuccess: () => {
                            onOpenChange(false);
                            onDone?.();
                        },
                    },
                )
            }
        >
            <div className="grid gap-2">
                <Label id="failure-assignee-label">{t.assignTo}</Label>
                <Select items={items} value={chosen} onValueChange={(value) => setChosen(String(value ?? nobody))}>
                    <SelectTrigger aria-labelledby="failure-assignee-label" className="w-full">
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
            </div>
        </ConfirmDialog>
    );
}
