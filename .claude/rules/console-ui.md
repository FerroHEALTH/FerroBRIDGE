---
paths: ["app/ferrobridge-console/**"]
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Operator console rules (`app/ferrobridge-console`)

The console is a Laravel for Rust app (`laravel-rust`, the app's library is
named `app`) whose pages are React components that Inertia hands their
props, drawn with `@ferrohealth/ui`, the family's React library on shadcn
(FerroHEALTH/FerroUI). `docs/architecture.md` section 4.10 is the design;
the pins are in the console's stack table of `docs/VERSIONS.md`. The design
of record is the approved 58-screen canvas named on #2815. No specification
governs the rendering stack: the owner's decision of 2026-12-18 for every
FerroHEALTH console.

## 1. The library leads the UI

- **The shell, the common pages and every generic block are
  `@ferrohealth/ui`'s**: `AppShell` (sidebar, top bar with its status pill,
  ⌘K, the `?` legend, the account menu), the sign-in, signed-out, expired
  and sign-in-stopped pages, Forbidden, Not found and Unavailable,
  Preferences, Help, the audit trail, the settings sections, `DataTable`,
  `PageHeader`, `StatCards`, `NeedsAttention`, `ConfirmDialog`, the flow
  layer (`@ferrohealth/ui/flow`) and the rest of FerroUI's `docs/api.md`.
  The console writes its own pages and the parts only FerroBRIDGE has,
  composed from the library's primitives.
- **A gap is an issue on FerroHEALTH/FerroUI**, named on the FerroBRIDGE
  issue that waits on it: never a local copy, a wrapper, a stylesheet
  override or a second component. Until the release lands, the page uses
  what exists.
- **`@ferrohealth/ui` is pinned exactly** in `package.json` at the version
  of `docs/VERSIONS.md`; `package-lock.json` is committed and CI installs
  with `npm ci`. A `file:` or git dependency is never committed.

## 2. The shape

- **A route is a controller that renders an Inertia page**
  (`src/routes.rs`, `src/http/handlers/`): it reads what the page needs
  from the bridge through `crate::bridge` with the operator's own token,
  then renders the page component under `resources/js/pages/` with typed
  props. The props are view models of `crate::views` or the operator API's
  own types, never a `serde_json::Value`.
- **Every word is a message** of `resources/js/lang/<locale>.ts`, English
  and Dutch, typed by the English catalog and read through
  `useConsoleMessages()`; the library's own words come from its
  `I18nProvider`. The locale is a session value set by `PUT /language`.
- **Pages render in the browser.** There is no server-side rendering and no
  Node runtime in the image: the release ships the Vite bundle under
  `public/build/` and the root view `resources/views/app.html` beside the
  binary (`docker/console/Dockerfile`).
- **A form is an Inertia form** that posts to the console and is answered
  with a `303` back to its page, the outcome as a flash notice and a
  refusal as validation errors. A destructive act goes through
  `ConfirmDialog`. Log out is the library's real form post to `/logout`
  with the CSRF token, so the session's redirect to the provider's
  end-session endpoint is followed.

## 3. Privacy guarantees, each held by a test

- **No token in any answer**: the access token, the refresh token, a code
  and a verifier stay in the server-side session (`ferrohealth-session`).
  `tests/it/privacy.rs` walks every answer of a sign-in.
- **`Cache-Control: no-store` and `Referrer-Policy: no-referrer` on every
  answer**, the global `privacy_headers` middleware (RFC 9111 §5.2.2.5),
  and Inertia history encryption on every page, cleared on the sign-in
  pages. No link prefetches.
- **No clinical value in a prop, an address or a log line.** The console
  shows mapping files, run reports, counts and states, never a record's
  values. A path carries only ids the bridge mints and file paths of the
  mapping set; a refusal from the bridge is logged by its status and kind
  only, and an indicator's detail never reaches a page.
- **A nonce-based Content-Security-Policy** (`strict-dynamic`), report-only
  in debug.

## 4. The bridge boundary

- **The console is a client of the bridge's operator API and `/health`
  documents, and nothing else.** `crate::bridge` is the one place it calls
  the bridge, and `tests/it/boundary.rs` holds it to
  `ferrobridge-operator-api` and `openehr-mapping-core` of the workspace's
  crates. A page that needs what the bridge does not serve gets an operator
  API issue on the bridge first, linked as blocking the console issue.
- **A page never draws data the bridge did not send.** A figure the
  operator API cannot answer yet is left off the page, never filled with a
  placeholder. A refusal is the library's Forbidden or Unavailable page, or
  the block's inline error state, with the request id.

## 5. Tests and screens

- **Rust:** `cargo nextest run -p ferrobridge-console` drives the app
  in-process (`laravel::testing`) against the testkit's OpenID Provider and
  a `wiremock` bridge: sign-in, the guards, the privacy guarantees, each
  page's props with refusals, and the console's client offering
  X25519MLKEM768.
- **Browser:** the CI job `console` runs `npm run check`, the type check,
  the build and `npm audit`, then Playwright (`tests/e2e/`) against
  `cargo run --example screens`, which serves invented data. Each page is
  captured on desktop and phone and checked with axe at WCAG 2.2 AA; the
  `console-screens` artifact holds the captures.
- **Every page is checked on its CI screenshots against the approved
  canvas** before its pull request merges, and improved where it differs.
- Locally: `npm ci`, `npm run check`, `npm run types:check` and
  `npm run build` in `app/ferrobridge-console`. The browser run is CI's.
