<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Memory index

- [Family architecture](family-architecture.md): five separate servers that
  reach each other only over published protocols, shared crates for
  cross-cutting work, nothing hand-written that a shared crate covers,
  server-rendered consoles; FerroFORMS, the umbrella and Veredictum out of scope;
  owner 2026-10-25
- [Product scope](product-scope.md): the owner's product statement is the
  ceiling on what this repository may claim; standalone server and
  mapping-driven are decided, the rest is the architecture of record from
  issue #1; FHIR and OMOP are FerroBRIDGE's lane, FerroEHR carries none
- [OMOP target](omop-target.md): the owner confirmed OMOP as a first-class
  target beside FHIR on 2026-09-03; FHIRconnect covers FHIR (openFHIR is its
  reference implementation) and OMOCL covers OMOP (Eos is its reference
  implementation); origin FerroEHR #2652, now FerroBRIDGE #2; claim nothing
  about OMOP beyond the product statement
- [Owner work style](owner-work-style.md): research-first and evidence-based,
  from first principles; confirm foundational decisions before scaffolding; no
  code while the design is open
- [Licence: BUSL 1.1](license-busl.md): owner decision 2026-09-04 (#12), the
  Business Source License 1.1 on FerroEHR's and FerroTERM's terms, replacing
  the 2026-09-03 Apache 2.0 choice; non-commercial production free, commercial
  production needs a licence, Apache 2.0 four years after each version;
  inbound equals outbound, no contributor licence agreement
- [Sibling projects](sibling-projects.md): FerroEHR at `../ferroehr` is the
  reference CDR and FerroTERM at `../FerroTERM` the reference terminology
  server, FerroFED and FerroPIX the other products; all are read-only prior
  art reached over their protocols, never edited from this repository; a
  tracker issue in a sibling may be filed from here when the owner asks
  (2026-09-05, FerroTERM #300)
- [Domain ferrobridge.eu](domain-ferrobridge-eu.md): the public domain is a
  Pages setting mirroring ferroterm.eu, never a `CNAME` file; owner 2026-09-04
- [Milestones 0.0.x](milestones-0-0-x.md): milestones start at v0.0.1 and step
  by a patch number, never a v0.1.0 opener; owner 2026-09-04
- [PR auto-merge](pr-auto-merge.md): enable auto-merge on every pull request
  the moment it is opened (`gh pr merge <n> --auto`);
  owner 2026-09-04
- [Memory lives in the repo](memory-lives-in-repo.md): every learning is a
  tracked file in `.claude/memory/`, never a per-user note; owner 2026-09-04
- [Standalone product](standalone-product.md): public documents never name
  FerroEHR or FerroTERM; any CDR, any terminology server, crates by crate name;
  the licence framing stands on its own; owner 2026-09-04
- [Crates published](crates-published.md): owner decision 2026-09-05, the
  library crates are published to crates.io on the sibling model (`crates/*`
  published, `app/*` and `tools/*` never), so the release lane carries a
  crates.io leg and every `pub` surface is designed as API from the start
- [Subagent reports go to a file](subagent-reports-to-file.md): a long
  agent report is written to the scratchpad by the agent, because a truncated
  result is lost and a finished agent cannot be resumed; 2026-09-12
- [Mermaid diagrams](mermaid-diagrams.md): every diagram is a mermaid block, never ASCII
  art; render each fence before a PR; owner 2026-11-24
- [CI runner memory](ci-runner-memory.md): a workspace-wide check or clippy
  is killed with exit 143 when two generated giants compile together; lint
  per package with cargo hack, never the all-features union of fhir-types;
  2026-09-12
- [PostgreSQL 19](postgresql-19.md): every family product with a database
  runs, tests against and documents PostgreSQL 19, and 19 is the minimum the
  CDM clients start against; owner 2026-11-21
- [End-to-end gate](e2e-gate.md): container tests run only with
  `FERROBRIDGE_E2E=1` through the testkit harness; images pinned by digest and
  checked by the versions guard; 2026-09-12
- [Merge queue and signed commits](merge-queue-signed.md): main merges through the merge queue since 2026-10-17; arm with gh pr merge --auto, never update-branch --rebase
- [Release tag is mine](release-tag-is-mine.md): the session merges every release PR (auto-merge), pushes every tag without a local preflight, and approves every `crates-io` environment; nothing in a cut waits on the owner
- [Upstream reports carry no milestone](upstream-reports-no-milestone.md): an upstream-report issue is never in a milestone; the in-repo decision it forces is a separate, milestoned issue
- [Upstream reports stay here](upstream-reports-stay-here.md): the issue is the record; nothing is filed on external trackers and no owner-action issue for filing is created
- [Dependency sweep to latest](deps-latest-sweep.md): every session compares the workspace pins with crates.io and the sibling's crate list (openehr-sdt split off openehr-its on 2026-09-24); the family lands together by hand; owner 2026-09-24
- [openEHR crates are the model](openehr-crates-are-the-model.md): never restate RM, AM, BASE or FLAT knowledge; `|raw` writes and `openehr_rm::v1_2::model` lookups; owner flag 2026-09-25, #241
- [Legacy standards are first class](legacy-standards-first-class.md): the bridge spans the oldest wire formats (HL7 v2.x first) to the newest; built in from the start and scheduled into the current milestone; owner 2026-09-25, research on #248

- [openehr-its rest-client upstream](openehr-its-rest-client-upstream.md): the generated client since 0.0.71; the #293 workarounds went at 0.0.72
- [HL7 v2 test corpora](hl7v2-test-corpora.md): the vendored v2 message sets, their licences, and that no real traffic is public
- [File-length rule](file-length-rule.md): hand-written .rs ≤ 1000 lines, split at 750 into module folders; guard with ratchet allow-list (#351)
- [Repo moved to FerroHEALTH](repo-moved-to-ferrohealth.md): 2026-10-01 transfer; ghcr.io/ferrohealth image, org board #3, what keeps the old owner
- [Native issue types and fields](native-issue-types-and-priority.md): type, priority and effort are the native issue type and the FerroHEALTH Priority and Effort fields, set with scripts/gh/fields.sh; bug, enhancement and P0 to P3 retired; owner 2026-10-08 (#416)
- [Remove worktrees after merge](remove-worktrees-after-merge.md): remove each worktree, its branches and its target/ as soon as its PR merges, in every FerroHEALTH repository; cargo clean the locked ones; owner 2026-10-15 and 2026-10-19
- [Worktree target dir](worktree-target-dir.md): each worktree builds into its own target/; a shared CARGO_TARGET_DIR mixes two checkouts' builds; 2026-10-19
- [PR merge watch](pr-merge-watch.md): watch every PR until merged with scripts/gh/watch-prs.sh; fix red checks, conflicts and BEHIND at once; owner 2026-10-15
- [Worker wait loops](worker-wait-loops.md): worker briefs forbid self-matching pgrep waits; find and kill stuck shells by working directory; owner 2026-10-16
- [PR backlog discipline](pr-backlog-discipline.md): several open PRs are fine if each merges cleanly; no stacked PRs, overlapping work in sequence, every open PR tracked to its merge; owner 2026-10-17
- [Autonomous loop](autonomous-loop.md): never stop, never wait idle, never ask the owner; keep working the issues while PRs drain; owner 2026-10-17
- [FerroUI](ferroui.md): one shared UI component library for every console, pinned Cargo dependency, server-rendered since 0.6 (#510), owner sign-off to migrate the siblings; owner 2026-10-18
- [One milestone at a time](one-milestone-at-a-time.md): every worker on the current milestone until it is cut; an externally blocked straggler moves to the next
- [Release closes milestone](release-closes-milestone.md): release.yml refuses a tag whose milestone is missing or not empty and closes it after every leg; check it after a manual or recovery release; owner 2026-10-19 (#983)
- [Worker scratch subfolders](worker-scratch-subfolders.md): each worker writes scratch files under its own scratchpad subfolder, never the root; check a file is yours before `--body-file` and re-read the PR body after; 2026-10-20 (#1021)
- [Admin bypass stays](admin-bypass-stays.md): the org-admin bypass on main stays in every family repo; never remove it, and no worker merges through it; owner 2026-10-21
- [Family toolchain](family-toolchain.md): newest stable Rust as toolchain, the toolchain minus one as MSRV (1.99.1 and 1.98 on 2026-10-21); check the Rust blog first; never lower an MSRV; owner 2026-10-21
- [Worktrees in the repo](worktrees-in-repo.md): every worktree at <repo>/.claude/worktrees/<name>, never a sibling folder; owner 2026-10-21
- [Console redesign program](console-redesign-program.md): design-first, PIX, FED, BRIDGE, TERM, then EHR, the orchestrator reviews and moves on, then FerroUI finished across 0.3.0 to 0.3.2 before one lockstep console rollout (FerroUI#161, v0.4.0); owner 2026-10-21 and 2026-10-22
- [Reactive console UI](reactive-console-ui.md): superseded by the owner on
  2026-10-29 (FerroUI #510): server-rendered consoles, plain script modules,
  no WebAssembly; a navigation is one document
- [No workflows for workers](no-workflows-for-workers.md): start workers with the Agent tool only, since a workflow agent cannot be messaged; owner 2026-11-01
- [No compatibility shims](no-compat-shims.md): refactors break APIs freely, leave no deprecated/alias/re-export/stub, and run bottom-up; a removal refusal lives ONE release, then is deleted (owner 2026-11-01, 2026-11-09)
- [Check open PRs proactively](check-open-prs-proactively.md): list every open PR for conflicts and failing checks after each merge and hand-back, fix a red main first, keep a watcher running, and work the issue list autonomously; owner 2026-11-01
- [Product focus](focus-ferroehr-refactor.md): from 2026-11-02 every product is open; keep all five worker slots busy across them
- [FerroEHR has no production installs](ferroehr-no-production-installs.md): as of 2026-11-01 nobody runs FerroEHR in production; skip data-preserving upgrade work for old data unless the owner says otherwise
- [Ratchet PR without a token](ratchet-pr-no-token.md): close and reopen FerroEHR's daily ratchet PR so CI runs; no PAT secret
- [Preflight the merge commit before tagging](preflight-merge-commit-before-tag.md): run preflight.sh on the release merge commit before any FerroEHR tag; rc8 and rc9 burnt on 2026-11-02
- [Ten worker slots](worker-cap-ten.md): from 2026-11-03 up to 10 concurrent workers, replacing the cap of 5
- [Always a next milestone](next-milestone-always.md): every repo keeps a milestone after the active one, for work that cannot finish in time
- [Tag and approve releases autonomously](release-tag-and-approve-autonomously.md): sign and push release tags and approve the crates-io gate without asking
- [Workers never idle on the merge queue](workers-never-idle-on-merge-queue.md): start the next independent issue while a PR waits in a queue
- [Decide, do not ask](decide-dont-ask.md): make tracker, design and release calls yourself and act; ask the owner only when a tool is refused
- [Workers own every open PR](workers-own-every-open-pr.md): drive all your open PRs to merge; the watcher shepherds auto-merge and bot PRs
- [Shared-crate blockers](shared-crate-blockers.md): every filed issue gets a milestone (create it if missing); a shared-crate issue that blocks the current release gets its milestone and a worker at once; owner 2026-11-07
- [EHR crates publish approved](ehr-crates-publish-approved.md): run FerroEHR publish-crates.yml (publish=true) and approve its crates-io gate yourself when an openehr-* fix has a waiting consumer; owner 2026-11-08
- [No half solutions](no-half-solutions.md): build what the issue asks the proper way; a breaking change moves the minor version, never shape a design to dodge semver; owner 2026-11-08
- [EHDS above openEHR](ehds-above-openehr.md) — never revert EHDS behaviour to pass a conformance row; record a regulatory deviation
- [Terminology via the server](terminology-via-server.md) — production code translation always through the terminology server; embedded maps are test-only
- [FerroUI paused](ferroui-paused.md): no FerroUI work, PR, merge or
  release until the owner lifts it; owner 2026-11-10
- [Cargo SemVer everywhere](cargo-semver-everywhere.md): every crate-publishing
  repo checks with cargo-semver-checks against the Cargo SemVer chapter;
  owner 2026-11-10
- [Orchestrator files cross-repo gaps](orchestrator-files-cross-repo-gaps.md):
  file every gap a worker finds in another repo without asking; owner 2026-11-10
- [Publish dispatch approved](publish-dispatch-approved.md): dispatch publish-crates
  and publish-chart myself when ready; owner 2026-11-10
- [Best code over SemVer bumps](best-code-over-semver-bumps.md): take the breaking
  change and its bump, never shape an API to stay a patch; owner 2026-11-10
- [FerroPULSE private, no public logs](ferropulse-private-no-public-logs.md): L1
  in-index provenance only, nothing to Rekor; owner 2026-11-10
- [Focus on the current cut](focus-on-the-current-cut.md): current milestone and its patch line
  first; no later-milestone merges before a pending tag; owner 2026-11-10
- [FerroHEALTH umbrella on hold](ferrohealth-umbrella-hold.md): no work there; main
  products first; owner 2026-11-10
- [Watcher always on](watcher-always-on.md): restart the PR watcher first after any
  shell cleanup; it also flags unarmed PRs; owner 2026-11-10
- [Websites consistency pass](websites-consistency-pass.md) — after FerroPIX #594, one worker aligns every product website
- [Quick start from the release download](quickstart-from-release-download.md) — one self-contained compose.yaml per product, curled from the latest release; no clone, no bundle
- [backlog-fix-comments](backlog-fix-comments.md) — When a fix for a Cadasto/FerroHEALTH-backlog issue merges, post a proper comment on the backlog issue
- [capacity-target-2000-rps](capacity-target-2000-rps.md) — The owner wants FerroEHR to sustain 3000 requests per second at very low latency (raised from 2000 on 2026-11-16) with the full access path and access log on; measure capacity (the knee), not only head-against-base (owner, 2026-11-15)
- [cdr-mechanism-app-policy](cdr-mechanism-app-policy.md) — The CDR provides the generic mechanism; national rules and controller policy come from the deployment or the application on top as content, never from code (owner, 2026-11-15)
- [core-rewrite-one-pr](core-rewrite-one-pr.md) — FerroEHR's hot-core rewrite (#6001) lands as one breaking PR; the branch may be broken while it is built, but it merges only green
- [definitions-change-in-place](definitions-change-in-place.md) — Until FerroEHR has a production release, shipped definitions (archetypes, templates) change in place at v1.0.0; never bump to v1.1.0 because an rc published them (owner, 2026-11-14)
- [draft-classes-apache](draft-classes-apache.md) — The generated openEHR draft classes (ABAC, access log) ship in openehr-rm behind feature `draft` under Apache-2.0, published to crates.io (owner, 2026-11-14)
- [efficiency-first-rust](efficiency-first-rust.md) — The owner wants FerroEHR (and the family) stable, fast, low on storage, CPU and RAM; idiomatic Rust without needless clones, allocations or layered indirection; external suites (Cadasto aql-conformance, cdr-benchmark) measure it too (owner, 2026-11-16)
- [fable-design-review-after-rewrite](fable-design-review-after-rewrite.md) — When the FerroEHR core rewrite (#6001) is finished, run ONE Fable worker on #6019, a whole-system performance review (open scope, research AND test)
- [ferroehr-v6-major](ferroehr-v6-major.md) — The FerroEHR release now worked on as v5.7.2 will be renamed v6.0.0, a major release where everything is done the clean, proper, new way; older minor milestones (v5.8.0, v5.9.0) are emptied into it after a relevance check (owner, 2026-11-16)
- [ferrosmart-in-v6](ferrosmart-in-v6.md) — Owner decisions 2026-11-16 on FerroSMART, the family's own SMART App Launch 2.x authorization server
- [findings-drive-redesign](findings-drive-redesign.md) — A real-world scenario or test that our design can't handle is a design finding (draft model or code), never something to work around in a fixture or probe (owner, 2026-11-14)
- [new-design-no-legacy](new-design-no-legacy.md) — In a breaking release, build the new design in full and keep nothing of the old one; never relay a worker's "kept for compatibility" choice as a question (owner, 2026-11-14)
- [owner-voice-outward-text](owner-voice-outward-text.md) — Text the owner sends under their own name (Discourse, email to openEHR people) is written plainly in their voice, short paragraphs, few headings or bullets (owner, 2026-11-14)
- [quiet-host-perf-runs](quiet-host-perf-runs.md) — A baseline capacity run of FerroEHR runs on a quiet host, with every worker stopped and Podman empty, and perf fixes come only after it
- [spec-over-test-suites](spec-over-test-suites.md) — External conformance suites (Cadasto aql-conformance etc.) are regression signals, never the oracle; the spec decides
- [verify-before-implementing-old-issues](verify-before-implementing-old-issues.md) — Before assigning or building an older issue, check it against current main and the current spec; close what is done or obsolete with evidence, implement only what is still open (owner, 2026-11-16)
- [FerroHEALTH not in production](ferrohealth-not-in-production.md) — no product runs in production (2026-11-19): fix designs by full refactor, no compat layer
- [hosted-ops-approved](hosted-ops-approved.md) — The orchestrator may operate the hosted sandbox and its database server over SSH when work needs it, plan and rollback first (owner, 2026-11-22)
- [Lean comments, no history](lean-comments-no-history.md) — comments rare and short, describe only the current code, rewrite whole on change; never the old way (owner hard rule 2026-11-23)
- [Family memories in every repo](family-memories-every-repo.md) — a family-wide owner rule goes into every FerroHEALTH repo's .claude/memory through a merged PR (owner 2026-11-23)
- [Merge queue is light](merge-queue-light.md): the merge-group run is the guards, rustfmt, cargo-deny, clippy and the reached packages' unit tests; the full suite runs on the pull request and on main (owner 2026-11-25, clippy back 2026-12-09)
- [Act on the named scope](act-on-the-named-scope.md): a bulk action on
  issues, PRs or repos covers only the repository or set the owner named; it
  is never widened to the whole family on the orchestrator's own reading
  (owner 2026-11-23)
- [Active milestone only](active-milestone-only.md): every workable issue goes
  into the release being worked on now; the far milestones (v0.1.0, v1.0.0)
  only hold work blocked on another release or upstream (owner 2026-11-24,
  every family repo)
- [Benchmark before stable](benchmark-before-stable.md): Benchmarks never
  block a release candidate, but every product measures performance against
  its previous release before a stable release; FerroHEALTH ships
  enterprise-grade, not slow, software
- [Challenge every conformance gap](challenge-every-conformance-gap.md): Every
  conformance badge, self-assessment or pass list below 100% is challenged,
  including rows marked not-applicable, upstream or partly met; none is
  accepted without spec evidence
- [Every measure a badge](every-measure-a-badge.md): Every conformance
  measurement a FerroHEALTH product makes shows as a README badge generated
  from the committed data and held by CI, as FerroBRIDGE does
- [FerroEHR v6 RC first](ferroehr-v6-rc-first.md): FerroEHR v6.0.0 ships as
  release candidates first; the stable tag waits for the owner after
  hosted-box testing
- [FerroSMART v1 not yet](ferrosmart-v1-not-yet.md): Do not start work on
  FerroSMART's ferrosmart-v1.0.0 milestone until the owner says so
- [FerroTASK owner decisions](ferrotask-owner-decisions.md): FerroTASK is a
  generic engine with no clinical content, contains no AI, self-hostable or
  Cadasto-hosted, BUSL-1.1 (owner 2026-12-09)
- [FerroUI in scope for components](ferroui-in-scope-for-components.md):
  Workers may change FerroUI to add or improve components a product needs;
  FerroUI is no longer excluded for that
- [File upstream reports](file-upstream-reports.md): upstream reports are
  filed on the upstream's own tracker, after an independent check against the
  current spec text (owner 2026-12-08)
- [Never delete tags](never-delete-tags.md): A pushed release tag is never
  deleted or moved; a wrong tag is superseded by the next patch version
- [No openEHR SM citations](no-openehr-sm-citations.md): the openEHR SM
  (Service Model) is never cited as an authority in any family repo, because
  SM is being deprecated (owner 2026-12-01)
- [No parking behind cascades](no-parking-behind-cascades.md): Never park
  finished work because it forces a family version cascade (a fhir-types
  minor, ihe-* bumps); run the cascade at once across the repos
- [No stacked PRs on a squash queue](no-stacked-prs-squash-queue.md): The
  FerroHEALTH merge queues squash, so stacked PRs conflict once the lower one
  lands; land one PR at a time, or let the top PR carry the stack and close
  every issue it delivers
- [No unencrypted DB traffic](no-unencrypted-db-traffic.md): No shipped
  config, compose file, probe or hosted box in the family connects to
  PostgreSQL without verified TLS; unverified_transport is an operator escape
  hatch only
- [Official specs lead](official-specs-lead.md): the EU texts and the official
  HL7, IETF and OpenID specifications lead every design; a product's own
  architecture document only records what was built and never decides (owner
  2026-11-23, every family repo)
- [Podman load lock](podman-load-lock.md): workers that run containers or a
  kind cluster on the shared podman machine take turns through one lock file;
  how to take, hold and release it
- [An RC needs a Kubernetes test](rc-needs-kubernetes-test.md): No FerroEHR
  release candidate is cut until the Helm chart is proven on a local
  Kubernetes cluster run under podman
- [Re-check blocked issues](recheck-blocked-issues.md): Blocked and
  upstream-report issues are re-checked against upstream on a cadence; the
  open list never only grows
- [Releases before v0.1.0](releases-before-v0-1-0.md): Products heading to
  v0.1.0 keep cutting v0.0.x releases for work that must ship before it;
  v0.1.0 holds the stable release with full docs
- [The viewer is a demo](viewer-is-a-demo.md): The FerroEHR Viewer is a demo
  and showcase only, never an EPD in production; integrators build their own
  EPD on the FerroEHR CDR, so viewer work stays simple
- [Workers on Opus only](workers-on-opus-only.md): Every subagent and workflow
  agent runs on Opus; Fable is never used as a worker model
- [xShare Bronze in v6](xshare-bronze-in-v6.md): the xShare industry label
  Bronze (EEHRxF Yellow Button Download and One-time Share) is part of
  FerroEHR v6.0.0, with eIDAS- and GDPR-compliant authentication; Silver
  follows (owner 2026-11-23)
- [Badge icons](badge-icons.md): every README badge shows an icon and a label from the family vocabulary (githubactions, github, the scale and shield-check pictograms, rust, docsdotrs, docker, mdbook, sonarqubecloud, europeanunion, openid, the badge-logos pictograms for specifications), held by `badge_logo_readme` in CI; owner 2026-12-09
- [Check before replacing a worker](check-before-replacing-a-worker.md): a
  resumed worker may still act after a "finished" notification; look for its
  PRs, commits and worktree, and stop it first, before starting a replacement
- [Close superseded PRs](close-superseded-prs.md): the orchestrator closes a PR
  whose work another merged PR delivered, with a "Delivered by #N" comment
  (owner 2026-12-13, every family repo)
