---
paths: ["app/ferrobridge-console/**"]
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The FerroBRIDGE console's own rules (`app/ferrobridge-console`)

The console is a Laravel for Rust app (`laravel-rust`, the app's library is
named `app`) whose pages are React components that Inertia hands their
props, drawn with `@ferrohealth/ui`, the family's React library on shadcn
(FerroHEALTH/FerroUI). `docs/architecture.md` section 4.10 is the design;
the pins are in the console's stack table of `docs/VERSIONS.md`. The design
of record is the approved 58-screen canvas named on #2815. No specification
governs the rendering stack: the owner's decision of 2026-12-18 for every
FerroHEALTH console.

The family's console rules come first and are not repeated here:
`AGENTS.md`, the playbook `.claude/rules/console-laravel.md`, the skills
`console-components`, `console-i18n`, `console-props-privacy`,
`console-sign-in` and `console-screens-in-ci`, and FerroUI's `docs/api.md`
and component rules at the tag of the pinned version. This file keeps what
is particular to FerroBRIDGE's console.

## 1. The library leads the UI

- **FerroBRIDGE writes its own pages and the parts only it has** (the
  mapping flow on FerroUI's React Flow layer, the mapping editor, the run
  report), composed from the library's primitives. Everything else is
  `@ferrohealth/ui`'s, and a gap is an issue on FerroHEALTH/FerroUI named
  on the FerroBRIDGE issue that waits on it: never a local copy, a
  wrapper, a stylesheet override or a second component.

## 2. The shape

- **A route is a controller that renders an Inertia page**
  (`src/routes.rs`, `src/http/handlers/`): it reads what the page needs
  from the bridge through `crate::bridge` with the operator's own token,
  then renders the page component under `resources/js/pages/` with typed
  props. The props are view models of `crate::views` or the operator API's
  own types, never a `serde_json::Value`.
- **Pages render in the browser.** There is no server-side rendering and no
  Node runtime in the image: the release ships the Vite bundle under
  `public/build/` and the root view `resources/views/app.html` beside the
  binary (`docker/console/Dockerfile`).
- **The locale is a session value** set by `PUT /language`, and every word
  is a message of `resources/js/lang/<locale>.ts`, English and Dutch.

## 3. Privacy, each guarantee held by a test

- **No token in any answer**: `tests/it/privacy.rs` walks every answer of
  a sign-in.
- **No clinical value in a prop, an address or a log line.** The console
  shows mapping files, run reports, counts and states, never a record's
  values. A path carries only ids the bridge mints and file paths of the
  mapping set; a refusal from the bridge is logged by its status and kind
  only, and an indicator's detail never reaches a page.

## 4. The bridge boundary

- **The console is a client of the bridge's operator API, its `/health`
  documents, the facade's `/fhir/metadata` and the direct forms of
  `$tofhir` and `$toopenehr` the test pages run, and nothing else.**
  `crate::bridge` is the one place it calls the bridge, and
  `tests/it/boundary.rs` holds it to `ferrobridge-operator-api`,
  `openehr-mapping-core` and `fhir-types` of the workspace's crates. A
  page that needs what the bridge does not serve gets an operator API issue
  on the bridge first, linked as blocking the console issue.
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
- **Browser:** the CI job `console` runs Playwright (`tests/e2e/`) against
  `cargo run --example screens`, which serves invented data; the
  `console-screens` artifact holds the captures.
- **Every page is checked on its CI screenshots against the approved
  canvas** before its pull request merges, and improved where it differs.
