// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button, EmptyState, ForbiddenPage, NotFoundPage, UnavailablePage } from '@ferrohealth/ui';
import { Head, router, usePage } from '@inertiajs/react';
import { KeyRoundIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { ConsoleLayout } from '@/layouts/ConsoleLayout';
import { useConsoleMessages } from '@/lang';
import { signOut } from '@/lib/session';

/** The way out of a sign-in the bridge refuses: it ends the console's own session first. */
function SignInAgain({ label }: Readonly<{ label: string }>) {
    const { action, fields } = signOut();
    return (
        <form method="post" action={action}>
            {Object.entries(fields ?? {}).map(([name, value]) => (
                <input key={name} type="hidden" name={name} value={value} />
            ))}
            <Button type="submit">{label}</Button>
        </form>
    );
}

/**
 * The page every error renders: a sign-in the bridge no longer accepts, 403, 404, or the server
 * unavailable; in the frame when signed in.
 */
export default function Error({ error }: Readonly<{ error: { status: number; message: string } }>) {
    const t = useConsoleMessages().error;
    const { operator, requestId } = usePage().props;
    const common = { requestId: requestId ?? undefined, at: new Date().toISOString() };
    let page: ReactNode;
    let title: string;
    if (error.status === 401) {
        title = t.signInRefused;
        page = (
            <EmptyState
                icon={<KeyRoundIcon aria-hidden="true" />}
                title={t.signInRefused}
                description={t.signInRefusedLine}
                action={<SignInAgain label={t.signInAgain} />}
            />
        );
    } else if (error.status === 403) {
        title = t.forbidden;
        page = (
            <ForbiddenPage
                {...common}
                title={t.forbidden}
                description={t.forbiddenLine}
                back={{ label: t.back, href: '/' }}
            />
        );
    } else if (error.status === 404) {
        title = t.notFound;
        page = (
            <NotFoundPage
                {...common}
                title={t.notFound}
                description={t.notFoundLine}
                links={[{ label: t.back, href: '/' }]}
            />
        );
    } else {
        title = t.unavailable;
        page = (
            <UnavailablePage
                {...common}
                code={error.status === 500 ? 500 : 503}
                title={t.unavailable}
                description={t.unavailableLine}
                onRetry={() => router.reload()}
            />
        );
    }
    const body = (
        <>
            <Head title={title} />
            {page}
        </>
    );
    return operator ? <ConsoleLayout crumbs={[{ title }]}>{body}</ConsoleLayout> : body;
}
