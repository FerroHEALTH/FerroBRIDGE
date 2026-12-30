// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    ConfirmDialog,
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
import { useState } from 'react';

import { useConsoleMessages } from '@/lang';
import type { Assignee, FailureState, FailureSummary } from '@/types/failures';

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

/**
 * The confirmation of a retry, a dismissal, a move or that two are one patient, with the reason the
 * bridge records in its audit trail. The bridge goes back to the page with a notice of what became of each failure.
 */
export function SettleDialog({
    action,
    ids,
    open,
    onOpenChange,
    onDone,
}: Readonly<{
    action: 'retry' | 'dismiss' | 'move' | 'same-patient';
    ids: readonly number[];
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onDone?: () => void;
}>) {
    const t = useConsoleMessages().failures;
    const [reason, setReason] = useState('');
    const [processing, setProcessing] = useState(false);
    const words = { retry: t.retrying, dismiss: t.dismissing, move: t.moving, 'same-patient': t.samePatient }[action];
    const field = `failure-${action}-reason`;
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={words.title(ids.length)}
            description={words.line}
            confirmLabel={words.confirm}
            destructive={action === 'dismiss'}
            processing={processing || reason.trim() === ''}
            onConfirm={() =>
                router.post(
                    action === 'move' ? `/failures/${ids[0]}/move` : `/failures/${action}`,
                    action === 'move' ? { reason: reason.trim() } : { ids: [...ids], reason: reason.trim() },
                    {
                        onStart: () => setProcessing(true),
                        onFinish: () => setProcessing(false),
                        onSuccess: () => {
                            setReason('');
                            onOpenChange(false);
                            onDone?.();
                        },
                    },
                )
            }
        >
            <div className="grid gap-2">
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
