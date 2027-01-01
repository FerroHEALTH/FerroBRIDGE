// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    AppLink,
    Badge,
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    DefinitionList,
    JsonBlock,
    Label,
    PageHeader,
    StatusBadge,
    Textarea,
    buttonVariants,
    useFormat,
    type Definition,
} from '@ferrohealth/ui';
import { Head, router, setLayoutProps } from '@inertiajs/react';
import {
    ArrowRightLeftIcon,
    CheckIcon,
    CircleAlertIcon,
    FileCode2Icon,
    RotateCcwIcon,
    UserCheckIcon,
} from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { useConsoleMessages } from '@/lang';
import { AllergyQuestions } from '@/lib/allergy';
import {
    AssignDialog,
    SettleDialog,
    assigneeName,
    failureLabel,
    isMessageGone,
    isOnWords,
    isOpen,
    isUnstored,
    stateTones,
} from '@/lib/failures';
import { shortId } from '@/lib/runs';
import type { Assignee, Failure } from '@/types/failures';

/** The note an operator leaves on the failure for the next one. */
function NoteForm({ id }: Readonly<{ id: number }>) {
    const t = useConsoleMessages().failure;
    const [text, setText] = useState('');
    const [processing, setProcessing] = useState(false);
    const submit = (event: FormEvent<HTMLFormElement>) => {
        event.preventDefault();
        router.post(
            `/failures/${id}/notes`,
            { text: text.trim() },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onSuccess: () => setText(''),
            },
        );
    };
    return (
        <form onSubmit={submit} className="flex flex-col gap-3">
            <Label htmlFor="failure-note">{t.noteLabel}</Label>
            <Textarea
                id="failure-note"
                value={text}
                maxLength={2000}
                required
                onChange={(event) => setText(event.target.value)}
            />
            <div>
                <Button type="submit" variant="outline" disabled={processing || text.trim() === ''}>
                    {t.addNote}
                </Button>
            </div>
        </form>
    );
}

/** What an operator does with the failure in a dialog of its own. */
type Dialog = 'retry' | 'move' | 'assign' | 'dismiss' | 'same-patient' | 'other-has-own-number' | 'was-one-patient';

/** One failure whole: why, what to do, where it failed, the record by id, the history and the note. */
export default function FailuresShow({
    failure,
    assignees,
    mappingFile,
}: Readonly<{ failure: Failure; assignees: Assignee[]; mappingFile: string | null }>) {
    const m = useConsoleMessages();
    const t = m.failure;
    const f = m.failures;
    const format = useFormat();
    const [open, setOpen] = useState<Dialog | null>(null);
    const toggle = (action: Dialog) => (next: boolean) => setOpen(next ? action : null);
    const label = failureLabel(failure.id);
    setLayoutProps({ crumbs: [{ title: f.title, href: '/failures' }, { title: label }] });
    const lane = f.lanes[failure.lane];
    const live = isOpen(failure.state);
    // Its question was dismissed, and results under its number are held until somebody says why it has one patient.
    const heldBack = !live && failure.holds_results === true;
    // No run can read these again: nothing names the record, or it was in a file a load was given.
    const unreadable =
        failure.reason_code === 'record-unnamed'
            ? t.unnamed
            : failure.reason_code === 'resource-refused'
              ? t.fromFile
              : null;
    // A person decides these: one that belongs to another person is moved, and nothing is retried.
    const decided = failure.lane === 'patient-record';
    const movable = failure.reason_code === 'another-persons-record';
    // Its number is another patient's now, and nothing says that the two were one: a person looks whose it is.
    const passedOn = decided && failure.reason_code === 'number-of-another-patient-now';
    // A message about such a composition: nothing of it is stored, and nobody keeps a copy of it.
    const unstored = isUnstored(failure);
    const onNumber = passedOn ? t.passedOn : unstored ? t.unstored : null;
    // An answer alone closes an entry on allergies in words.
    const asks = isOnWords(failure);
    // A source removed the patient: nothing was refused, and a person looks whether that is right.
    const removed = failure.reason_code === 'patient-removed-at-source';
    // The number names another person in the patient index, and a person says whether both are one.
    const another = failure.reason_code === 'number-of-another-person';
    // The patient index is asked whose the number is, or decides it, so nobody says it here.
    const index = t.index.fix[failure.reason_code] ?? null;
    // Its sender sends a held message again, so there is nothing to retry.
    const resent = unstored || failure.reason_code === 'number-decided-in-the-patient-index';
    // The entry is about a merge, which a retry applies: its page says which two numbers, and what it waits for.
    const merge = failure.merge ?? null;
    const held = merge ? (t.merge.held[failure.reason_code] ?? t.merge.held.parked) : null;
    // Nobody has the words any more, as far as the bridge finds: there is nothing to answer.
    const unasked = asks && (failure.asks ?? []).length === 0;
    const title = asks
        ? t.allergy.title
        : onNumber
          ? onNumber.title
          : index
            ? (t.index.title[failure.reason_code] ?? failure.reason)
            : merge && failure.reason_code !== 'parked'
              ? t.merge.title
              : failure.reason;
    const name = (subject: string) => assigneeName(subject, assignees);
    const column = [failure.place.table, failure.place.column].filter(Boolean).join('.');
    const where: Definition[] = [
        ...(failure.mapping ? [{ id: 'mapping', label: t.mapping, value: <code>{failure.mapping}</code> }] : []),
        ...(column ? [{ id: 'column', label: t.column, value: <code>{column}</code> }] : []),
        ...(failure.place.element
            ? [{ id: 'element', label: t.element, value: <code className="break-all">{failure.place.element}</code> }]
            : []),
    ];
    const record: Definition[] = [
        isMessageGone(failure)
            ? { id: 'record', label: t.lastMessage, value: t.notKept }
            : {
                  id: 'record',
                  label: merge ? t.merge.from : t.record,
                  value: <code className="break-all">{failure.record}</code>,
              },
        ...(merge
            ? [
                  {
                      id: 'into',
                      label: t.merge.into,
                      value: <code className="break-all">{merge.into}</code>,
                  },
              ]
            : []),
        // The record of a decision, and the question on an allergy, name the composition already.
        ...(failure.composition && !decided && !asks
            ? [
                  {
                      id: 'composition',
                      label: t.composition,
                      value: <code className="break-all">{failure.composition}</code>,
                  },
              ]
            : []),
        ...(failure.run
            ? [
                  {
                      id: 'run',
                      label: t.run,
                      value: (
                          <AppLink href={`/runs/${failure.run}`} className="font-mono underline">
                              {shortId(failure.run)}
                          </AppLink>
                      ),
                  },
              ]
            : []),
    ];
    const history = [...failure.history].reverse();

    return (
        <>
            <Head title={`${label}: ${title}`} />
            <PageHeader
                title={title}
                description={
                    decided
                        ? (passedOn ? t.passedOn.told : t.found)(label)
                        : asks
                          ? t.allergy.asked(label, lane)
                          : removed
                            ? t.removed.told(label)
                            : failure.run
                              ? t.refusedIn(label, lane, shortId(failure.run))
                              : t.refused(label, lane)
                }
                primary={
                    live && movable ? (
                        <Button onClick={() => setOpen('move')}>
                            <ArrowRightLeftIcon aria-hidden="true" />
                            {f.move}
                        </Button>
                    ) : live && passedOn ? (
                        <Button onClick={() => setOpen('dismiss')}>
                            <CheckIcon aria-hidden="true" />
                            {t.passedOn.close}
                        </Button>
                    ) : live && another ? (
                        <Button onClick={() => setOpen('same-patient')}>
                            <UserCheckIcon aria-hidden="true" />
                            {t.another.same}
                        </Button>
                    ) : live && unreadable === null && !decided && !asks && !resent ? (
                        <Button onClick={() => setOpen('retry')}>
                            <RotateCcwIcon aria-hidden="true" />
                            {f.retry}
                        </Button>
                    ) : heldBack ? (
                        <Button onClick={() => setOpen('other-has-own-number')}>
                            <UserCheckIcon aria-hidden="true" />
                            {t.holdsResults.own}
                        </Button>
                    ) : undefined
                }
                more={
                    live
                        ? [
                              // The number can be corrected at the source instead, which is then read again.
                              ...(another && failure.lane === 'inbound'
                                  ? [{ id: 'retry', label: `${f.retry}…`, onSelect: () => setOpen('retry') }]
                                  : []),
                              { id: 'assign', label: `${f.assign}…`, onSelect: () => setOpen('assign') },
                              ...((asks && !unasked) || passedOn
                                  ? []
                                  : [
                                        {
                                            id: 'dismiss',
                                            label: `${unstored ? t.passedOn.close : decided ? f.leave : f.dismiss}…`,
                                            destructive: true,
                                            onSelect: () => setOpen('dismiss'),
                                        },
                                    ]),
                          ]
                        : undefined
                }
                secondary={
                    heldBack ? (
                        <Button variant="outline" onClick={() => setOpen('was-one-patient')}>
                            {t.holdsResults.one}
                        </Button>
                    ) : mappingFile ? (
                        <AppLink
                            href={`/mappings/source/${mappingFile}`}
                            className={buttonVariants({ variant: 'outline' })}
                        >
                            <FileCode2Icon aria-hidden="true" />
                            {t.openMapping}
                        </AppLink>
                    ) : undefined
                }
            >
                <div className="flex flex-wrap items-center gap-2">
                    <StatusBadge tone={stateTones[failure.state]}>{f.states[failure.state]}</StatusBadge>
                    <Badge variant="outline">{lane}</Badge>
                    <Badge variant="outline">{t.tries(failure.tries)}</Badge>
                    {failure.assignee ? <Badge variant="outline">{t.assignedTo(name(failure.assignee))}</Badge> : null}
                </div>
            </PageHeader>
            <Alert variant={failure.state === 'needs-mapping-change' ? 'destructive' : 'default'}>
                <CircleAlertIcon aria-hidden="true" />
                <AlertTitle>{f.states[failure.state]}</AlertTitle>
                <AlertDescription>
                    {live && asks
                        ? unasked
                            ? t.allergy.nobody
                            : t.allergy.fix
                        : live && onNumber
                          ? onNumber.fix
                          : live && unreadable
                            ? unreadable
                            : live && removed && failure.state === 'needs-decision'
                              ? t.removed.fix
                              : live && another
                                ? failure.lane === 'inbound'
                                    ? t.another.registration
                                    : t.another.message
                                : live && index
                                  ? index
                                  : live && held
                                    ? `${held} ${t.merge.fix}`
                                    : t.fix[failure.state]}
                </AlertDescription>
            </Alert>
            {heldBack ? (
                <Alert>
                    <CircleAlertIcon aria-hidden="true" />
                    <AlertTitle>{t.holdsResults.title}</AlertTitle>
                    <AlertDescription>
                        <p>{t.holdsResults.line}</p>
                        <p>{t.holdsResults.ownLine}</p>
                        <p>{t.holdsResults.oneLine}</p>
                    </AlertDescription>
                </Alert>
            ) : null}
            {failure.not_seen ? (
                <Alert>
                    <CircleAlertIcon aria-hidden="true" />
                    <AlertTitle>{t.notSeen}</AlertTitle>
                    <AlertDescription>{t.notSeenLine}</AlertDescription>
                </Alert>
            ) : null}
            {live && merge?.into_applied_since ? (
                <Alert>
                    <CircleAlertIcon aria-hidden="true" />
                    <AlertTitle>{t.merge.since}</AlertTitle>
                    <AlertDescription>{t.merge.sinceLine}</AlertDescription>
                </Alert>
            ) : null}
            {live && index && failure.sent_again_at ? (
                <Alert>
                    <CircleAlertIcon aria-hidden="true" />
                    <AlertTitle>{t.index.again}</AlertTitle>
                    <AlertDescription>
                        <time dateTime={failure.sent_again_at}>{format.moment(failure.sent_again_at)}</time>
                    </AlertDescription>
                </Alert>
            ) : null}
            {live && failure.behind ? (
                <Alert>
                    <CircleAlertIcon aria-hidden="true" />
                    <AlertTitle>
                        {failure.behind.messages > 0
                            ? t.behind.title(failure.behind.messages, failure.behind.merges)
                            : t.behind.gone}
                    </AlertTitle>
                    <AlertDescription>
                        {failure.behind.deaths > 0 ? <p>{t.behind.death(failure.behind.deaths)}</p> : null}
                        {failure.behind.deaths_gone > 0 ? (
                            <p>{t.behind.deathGone(failure.behind.deaths_gone)}</p>
                        ) : null}
                        {failure.behind.messages > 0 ? (
                            <p>{failure.behind.merges > 0 ? t.behind.merge : t.behind.updates}</p>
                        ) : null}
                    </AlertDescription>
                </Alert>
            ) : null}
            {asks && !unasked ? <AllergyQuestions failure={failure} /> : null}
            <div className={decided || asks ? 'grid gap-4' : 'grid gap-4 lg:grid-cols-2'}>
                {decided || asks ? null : (
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.where}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            {where.length === 0 ? (
                                <p className="text-sm text-muted-foreground">{t.nowhere}</p>
                            ) : (
                                <DefinitionList items={where} />
                            )}
                        </CardContent>
                    </Card>
                )}
                <Card>
                    <CardHeader>
                        <CardTitle>{t.theRecord}</CardTitle>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-3">
                        <DefinitionList items={record} />
                        <p className="text-sm text-muted-foreground">{t.noValues}</p>
                    </CardContent>
                </Card>
            </div>
            <Card>
                <CardHeader>
                    <CardTitle>{t.diagnostic}</CardTitle>
                </CardHeader>
                <CardContent>
                    <JsonBlock label={t.diagnostic} text={`${failure.reason_code}: ${failure.reason}`} />
                </CardContent>
            </Card>
            <div className="grid gap-4 lg:grid-cols-2">
                <Card>
                    <CardHeader>
                        <CardTitle>{t.similar}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        {failure.similar.length === 0 ? (
                            <p className="text-sm text-muted-foreground">{t.similarNone}</p>
                        ) : (
                            <p className="text-sm">
                                {t.similarLine(failure.similar.length)}{' '}
                                {failure.similar.map((id, index) => (
                                    <span key={id}>
                                        {index > 0 ? ', ' : null}
                                        <AppLink href={`/failures/${id}`} className="font-mono underline">
                                            {failureLabel(id)}
                                        </AppLink>
                                    </span>
                                ))}
                            </p>
                        )}
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{t.note}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <NoteForm id={failure.id} />
                    </CardContent>
                </Card>
            </div>
            <Card>
                <CardHeader>
                    <CardTitle>{t.history}</CardTitle>
                </CardHeader>
                <CardContent>
                    <ol className="flex flex-col gap-3">
                        {history.map((entry, index) => {
                            const detail =
                                entry.kind === 'assigned'
                                    ? entry.detail
                                        ? t.assignedTo(name(entry.detail))
                                        : t.unassigned
                                    : entry.detail;
                            const at = format.moment(entry.at);
                            return (
                                <li key={`${entry.at}-${index}`} className="flex flex-col gap-0.5 text-sm">
                                    <span className="font-medium">
                                        {decided && index === history.length - 1
                                            ? t.foundStep
                                            : asks && entry.kind === 'refused'
                                              ? t.allergy.askedStep
                                              : removed && entry.kind === 'refused' && entry.detail === failure.reason
                                                ? t.removed.step
                                                : t.kinds[entry.kind]}
                                        {detail ? <span className="font-normal">: {detail}</span> : null}
                                    </span>
                                    <span className="text-muted-foreground">
                                        {entry.by ? t.by(at, name(entry.by)) : at}
                                    </span>
                                </li>
                            );
                        })}
                    </ol>
                </CardContent>
            </Card>
            {heldBack ? (
                <>
                    <SettleDialog
                        action="other-has-own-number"
                        ids={[failure.id]}
                        open={open === 'other-has-own-number'}
                        onOpenChange={toggle('other-has-own-number')}
                    />
                    <SettleDialog
                        action="was-one-patient"
                        ids={[failure.id]}
                        open={open === 'was-one-patient'}
                        onOpenChange={toggle('was-one-patient')}
                    />
                </>
            ) : null}
            {live ? (
                <>
                    <SettleDialog
                        action="move"
                        ids={[failure.id]}
                        open={open === 'move'}
                        onOpenChange={toggle('move')}
                    />
                    <SettleDialog
                        action="retry"
                        ids={[failure.id]}
                        merge={merge}
                        open={open === 'retry'}
                        onOpenChange={toggle('retry')}
                    />
                    <AssignDialog
                        ids={[failure.id]}
                        assignees={assignees}
                        current={failure.assignee}
                        open={open === 'assign'}
                        onOpenChange={toggle('assign')}
                    />
                    <SettleDialog
                        action="same-patient"
                        ids={[failure.id]}
                        merge={merge}
                        open={open === 'same-patient'}
                        onOpenChange={toggle('same-patient')}
                    />
                    <SettleDialog
                        action={passedOn ? 'close' : unstored ? 'settled' : 'dismiss'}
                        ids={[failure.id]}
                        open={open === 'dismiss'}
                        onOpenChange={toggle('dismiss')}
                    />
                </>
            ) : null}
        </>
    );
}
