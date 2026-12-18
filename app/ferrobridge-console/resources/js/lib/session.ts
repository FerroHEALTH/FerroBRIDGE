// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { SignOut } from '@ferrohealth/ui';
import { router } from '@inertiajs/react';

/**
 * Where Log out posts, with the CSRF token the root view wrote: a full-page form post, so the
 * answer may send the browser on to the provider's end-session endpoint.
 */
export function signOut(): SignOut {
    const token = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content ?? '';
    return { action: '/logout', fields: { _token: token } };
}

/** Whether the session still holds, as `GET /session` answers. */
export async function isSignedIn(): Promise<boolean> {
    const answer = await fetch('/session', { credentials: 'same-origin', cache: 'no-store' });
    return answer.ok;
}

/** Keeps the operator's language in the session and redraws the page in it. */
export function changeLanguage(locale: string) {
    router.put('/language', { locale }, { preserveScroll: true });
}
