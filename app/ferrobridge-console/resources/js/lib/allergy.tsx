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
import { isOpen } from '@/lib/failures';
import type { Asked, Failure, Says } from '@/types/failures';

/** The reason code of the entry on the words of one sender, whatever patient has them. */
const OF_SENDER = 'allergy-stored-in-words';

/** The two answers, in the order the page shows them. */
const ANSWERS: readonly Says[] = ['names-an-allergen', 'says-there-is-none'];

/** The confirmation of one answer, with the reason the bridge records in its audit trail. */
function AnswerDialog({
    failure,
    composition,
    says,
    line,
    onClose,
}: Readonly<{ failure: number; composition: string; says: Says; line: string; onClose: () => void }>) {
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
            description={`${composition}. ${line}`}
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

/** The question about one allergy of one patient, with the answers a person can still give. */
function Question({
    failure,
    asked,
    lines,
}: Readonly<{ failure: number; asked: Asked; lines: Readonly<Record<Says, string>> }>) {
    const m = useConsoleMessages();
    const t = m.failure.allergy;
    const [says, setSays] = useState<Says | null>(null);
    return (
        <div role="group" aria-label={asked.composition} className="flex flex-col gap-3 border-t pt-4">
            <DefinitionList
                items={[
                    {
                        id: 'composition',
                        label: m.failure.composition,
                        value: <code className="break-all">{asked.composition}</code>,
                    },
                    { id: 'ehr', label: t.ehr, value: <code className="break-all">{asked.ehr}</code> },
                ]}
            />
            {asked.says ? (
                <div className="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
                    <Badge variant="outline">{t.answers[asked.says].button}</Badge>
                    {t.again}
                </div>
            ) : null}
            <div className="flex flex-wrap gap-2">
                {ANSWERS.filter((one) => one !== asked.says).map((one) => (
                    <Button
                        key={one}
                        variant="outline"
                        className="h-auto whitespace-normal"
                        onClick={() => setSays(one)}
                    >
                        {t.answers[one].button}
                    </Button>
                ))}
            </div>
            {says ? (
                <AnswerDialog
                    failure={failure}
                    composition={asked.composition}
                    says={says}
                    line={lines[says]}
                    onClose={() => setSays(null)}
                />
            ) : null}
        </div>
    );
}

/**
 * What a person is asked of allergies that came in words, one by one. The words stand in the
 * record and not here.
 */
export function AllergyQuestions({ failure }: Readonly<{ failure: Failure }>) {
    const t = useConsoleMessages().failure.allergy;
    const asks = failure.asks ?? [];
    const names = t.answers['names-an-allergen'];
    const lines: Record<Says, string> = {
        'names-an-allergen': failure.reason_code === OF_SENDER ? names.ofSender : names.line,
        'says-there-is-none': t.answers['says-there-is-none'].line,
    };
    const more = failure.waiting - asks.filter((one) => !one.says).length;
    return (
        <Card>
            <CardHeader>
                <CardTitle>{t.heading}</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                <p className="text-sm">{t.line}</p>
                <dl className="grid gap-4 text-sm sm:grid-cols-2">
                    {ANSWERS.map((one) => (
                        <div key={one}>
                            <dt className="font-medium">{t.answers[one].button}</dt>
                            <dd className="text-muted-foreground">{lines[one]}</dd>
                        </div>
                    ))}
                </dl>
                {!isOpen(failure.state) && failure.waiting > 0 ? <p className="text-sm">{t.closed}</p> : null}
                {asks.map((one) => (
                    <Question key={one.composition} failure={failure.id} asked={one} lines={lines} />
                ))}
                {more > 0 ? <p className="text-sm text-muted-foreground">{t.more(more)}</p> : null}
            </CardContent>
        </Card>
    );
}
