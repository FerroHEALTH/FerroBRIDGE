// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    DefinitionList,
    Label,
    Textarea,
} from '@ferrohealth/ui';
import { router } from '@inertiajs/react';
import { useId, useState } from 'react';

import { useConsoleMessages } from '@/lang';
import type { Asked, Failure, Says } from '@/types/failures';

/** The reason code of the entry on the words of one sender, whatever patient has them. */
const OF_SENDER = 'allergy-stored-in-words';

/** The confirmation of one answer, with the reason the bridge records in its audit trail. */
function AnswerDialog({
    failure,
    composition,
    says,
    onClose,
}: Readonly<{ failure: number; composition: string; says: Says; onClose: () => void }>) {
    const m = useConsoleMessages();
    const t = m.failure.allergy;
    const [reason, setReason] = useState('');
    const [processing, setProcessing] = useState(false);
    const field = useId();
    return (
        <ConfirmDialog
            open
            onOpenChange={(open) => (open ? undefined : onClose())}
            title={t.answers[says].button}
            description={composition}
            confirmLabel={t.confirm}
            processing={processing || reason.trim() === ''}
            onConfirm={() =>
                router.post(
                    `/failures/${failure}/answer`,
                    { composition, says, reason: reason.trim() },
                    {
                        preserveScroll: true,
                        onStart: () => setProcessing(true),
                        onFinish: () => setProcessing(false),
                        onSuccess: onClose,
                    },
                )
            }
        >
            <div className="grid gap-2">
                <Label htmlFor={field}>{m.failures.reasonField}</Label>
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

/** The two answers about `asked`, the first of which the answer names. */
function Question({
    failure,
    asked,
    ofSender,
}: Readonly<{ failure: number; asked: readonly [Asked, ...Asked[]]; ofSender: boolean }>) {
    const m = useConsoleMessages();
    const t = m.failure.allergy;
    const [says, setSays] = useState<Says | null>(null);
    const id = useId();
    const { composition } = asked[0];
    const answers: { says: Says; line: string }[] = [
        {
            says: 'names-an-allergen',
            line: ofSender ? t.answers['names-an-allergen'].ofSender : t.answers['names-an-allergen'].line,
        },
        { says: 'says-there-is-none', line: t.answers['says-there-is-none'].line },
    ];
    return (
        <div role="group" aria-label={composition} className="flex flex-col gap-4">
            {asked.map((one) => (
                <div key={one.composition} className="flex flex-col gap-2">
                    <DefinitionList
                        items={[
                            {
                                id: 'composition',
                                label: m.failure.composition,
                                value: <code className="break-all">{one.composition}</code>,
                            },
                            {
                                id: 'ehr',
                                label: t.ehr,
                                value: one.ehr ? <code className="break-all">{one.ehr}</code> : t.unknownEhr,
                            },
                        ]}
                    />
                    {one.is_answered ? (
                        <div>
                            <Badge variant="outline">{t.answered}</Badge>
                        </div>
                    ) : null}
                </div>
            ))}
            {asked[0].is_answered ? <p className="text-sm text-muted-foreground">{t.again}</p> : null}
            <div className="grid gap-4 sm:grid-cols-2">
                {answers.map((answer) => (
                    <div key={answer.says} className="flex flex-col items-start gap-2">
                        <Button
                            variant="outline"
                            className="h-auto whitespace-normal"
                            aria-describedby={`${id}-${answer.says}`}
                            onClick={() => setSays(answer.says)}
                        >
                            {t.answers[answer.says].button}
                        </Button>
                        <p id={`${id}-${answer.says}`} className="text-sm text-muted-foreground">
                            {answer.line}
                        </p>
                    </div>
                ))}
            </div>
            {says ? (
                <AnswerDialog failure={failure} composition={composition} says={says} onClose={() => setSays(null)} />
            ) : null}
        </div>
    );
}

/**
 * What a person is asked of allergies that came in words. The words stand in the record and not
 * here. The entry on the words of a sender has one question for all its patients, and the entry of
 * one patient has one for each allergy.
 */
export function AllergyQuestions({ failure }: Readonly<{ failure: Failure }>) {
    const t = useConsoleMessages().failure.allergy;
    const ofSender = failure.reason_code === OF_SENDER;
    // What still waits for an answer comes first.
    const asks = [...(failure.asks ?? [])].sort((one, other) => Number(one.is_answered) - Number(other.is_answered));
    const [first, ...rest] = asks;
    if (!first) {
        return null;
    }
    const questions: [Asked, ...Asked[]][] = ofSender ? [[first, ...rest]] : asks.map((one) => [one]);
    return (
        <Card>
            <CardHeader>
                <CardTitle>{t.heading}</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-6">
                <p className="text-sm">{t.line}</p>
                {questions.map((asked) => (
                    <Question key={asked[0].composition} failure={failure.id} asked={asked} ofSender={ofSender} />
                ))}
            </CardContent>
        </Card>
    );
}
