---
name: reactive-console-ui
description: History; superseded twice, last on 2026-12-18 by the Laravel for Rust and React consoles; FerroUI #510 had made every console server-rendered on 2026-10-29
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

The owner ruled on 2026-10-29 (FerroUI #510) that every FerroHEALTH console
moves to the VernumBOEK model: server-rendered HTML from FerroUI's Askama
components, a little plain JavaScript, no WebAssembly and no Leptos
hydration. It supersedes the ruling of 2026-10-25, which kept the consoles
reactive with WebAssembly as the normal path (FerroUI #410).

**Why:** the hydrated consoles flickered on every click, lost what the
operator had selected, and redrew the whole page for a tree node or a tab,
because every in-page action was a router navigation that rebuilt its route
and asked the server again. A navigation as one document the browser paints
whole, and an in-page change as a module toggling what the server drew,
keep the state and need no WebAssembly before a click works.

**How to apply:** history only. Since 2026-12-18 every console is a Laravel
for Rust app whose pages are React components drawn with `@ferrohealth/ui`
([[ferroui]]); FerroBRIDGE moved with #2816. The lesson still holds: an
in-page change keeps its state and loads no document.