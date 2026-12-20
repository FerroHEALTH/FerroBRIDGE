<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# ferrobridge-console

The operator console. The console discipline is `.claude/rules/console-ui.md`,
which loads for every file here and leads with FerroUI; this file is what is
particular to the app.

- **`main.rs` never grows.** It runs `healthcheck`, `config check` or
  `console::boot`; the tests drive `console::configure` through
  `testing::configure`, `Config::from_sources` and `Bridge`.
- **`crate::bridge` owns every call to the bridge**, and a page draws only
  what a call brought back; a refusal goes through
  `http::handlers::refused`.
- **Every configuration default lives inline in its struct's `Default`
  impl**, with container-level `#[serde(default, deny_unknown_fields)]`. A
  refusal names the key, never the value.
- **A page is a route in `routes.rs`, a handler under `src/http/handlers/`,
  a view model under `src/views/` and a component under
  `resources/js/pages/`**, with its words in every catalog of
  `resources/js/lang/`, its Rust tests in `tests/it/` and its screen in
  `tests/e2e/screens.spec.ts`, served by `examples/screens/`, one fixture module per area.
- **The sidebar is the canvas's**: Bridge (Overview, Connections and its
  five pages), Mapping (Mappings, Templates, Test, Versions) and Operations
  (Runs, Failures, Audit trail), with Settings and Help at the foot
  (`resources/js/layouts/ConsoleLayout.tsx`).
