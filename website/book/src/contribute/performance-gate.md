<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The performance gate

Every pull request that changes what the bridge is built from runs the
`perf` job, and so does every push to `main` and every release. The merge
queue does not run it: there the job passes at once and its summary says so,
since the pull request was judged and the push to `main` is judged again. The job fails
when the bridge does work while idle, or when the change makes it slower,
heavier or busier under load than its base, measured beside it on the same
runner. FerroPIX shipped an outbox sender that busy-looped at about 8,000
PostgreSQL transactions a second while idle, and nothing caught it before
release; this gate catches that shape. No specification governs it: it is
FerroBRIDGE's own design over the family's measuring tool,
`ferrohealth-perf`, in its A/B mode.

## Why the base runs beside the head

GitHub's hosted runners that report the same CPU model and memory differ by
25 to 45 % in latency and CPU per request, so a baseline stored on one
machine fails unchanged code on another. The gate builds the change, the
head, and its base, and measures both on one runner in one job, so the
difference between machines cancels. The base is the merge base of the
change with the pull request's base (with the merge group's), on a push to
`main` the newest commit of `main` whose own push run passed the gate, and
on a release the previous release that was published. A tag whose release
run stopped before it published a GitHub release, as `v0.0.30` did at this
gate, is skipped: users never ran it, so the next release is judged against
the last one they did, and the reason names each tag skipped. GitHub keeps one pending run per
concurrency group and cancels the one it replaces, so many commits on `main`
get no run; measuring from the last commit that passed puts every change
since into the push run, and a breach fails every later push until it is
fixed. A previous
release that carries no gate contract (neither `perf/arm.env` nor
`scripts/perf/gate.sh`) gives way to the oldest commit after it that carries
one, the nearest point both arms can be booted from. When the head asks an
identity source and that base asks none, the base moves on to the oldest
commit after it whose `perf/ferrobridge.toml` names `[identity_source]`, so
both arms make the ITI-83 round trip and the gate compares like with like;
the commits it skips are left out of that measurement, and the reason says
so. A head that is itself the first commit with an identity source keeps
its base, and the gate judges its figures with the round trip in them. An
explicit base is measured as given. The build prints which commit it chose
and why, and the release notes' performance line names it.
A manual dispatch of the `Perf` workflow on `main` with an empty `base`
resolves and measures the base the next release will take, so the base is
proven before the tag.

## What runs

The `perf` workflow builds the release binary of the base and of the head in
two jobs on two runners at once, so the release lane, which restores no build
cache, waits for the slower arm's build alone. When a push run of `main` built
the base's commit in the last seven days, the base's job takes the binary that
run measured (`gate.sh take-base`); the release lane never does. Otherwise it
builds the base in
`target/perf-build` from `git archive` of its commit, with that tree's own
toolchain pin (`gate.sh build-base`), installs `ferrohealth-perf` at its pin
in `docs/VERSIONS.md`, and packs the binary, the commit, why it is the base
and the tool into the artifact `perf-arm-base`; that build finishes first, so
the install stays off the slower arm. The head's job builds the checkout
(`gate.sh build-head`) and packs the binary into `perf-arm-head`. Each attempt job downloads both on its own runner, extracts
the base's tree again from its commit, and runs `scripts/perf/gate.sh run`,
so a retry measures the same binaries and builds nothing:

1. starts two instances of each arm, `head` and `head-2`, `base` and
   `base-2`, each with a FerroEHR CDR over its own PostgreSQL and a state
   store of its own, with one RabbitMQ and one FerroTERM over the v2-to-FHIR
   guide's table ConceptMaps on loopback, each at its pin in
   `docs/VERSIONS.md`, and loads the testkit's synthetic
   `ferrobridge.diagnoses.v1` and `ferrobridge.diagnose.v1` templates into
   each CDR;
   then starts the identity source: a FerroPIX over its own PostgreSQL,
   its tokens signed by a stub OpenID Provider, both at their pins, and
   feeds it the plan's subjects over ITI-104: the facade's two and the
   three of the ORU^R01s, whose PID-3 names its assigning authority by an ISO OID so
   the face settles its system with no registry lookup. Each arm whose
   `perf/ferrobridge.toml` names `[identity_source]` asks it over ITI-83
   for the pseudonym of every subject it resolves, renders a subject as its
   pseudonym reference, and is searched by that reference. A base from
   before the facade needed an identity source asks nothing and is searched
   by the subject's identifier, so a head-over-base rise in the facade
   groups then includes the ITI-83 round trip, and the gate's summary says
   so;
   then measures the head's CDR alone: the idle phase of
   `perf/cdr-alone.toml`, whose `[idle]` table is the gate's own, counts
   the transactions of the head's CDR database over the same 60 seconds
   before any bridge reaches it;
2. starts each instance's `ferrobridge` in its arm's tree under that tree's
   configuration contract: its `perf/ferrobridge.toml` and the
   `FERROBRIDGE__` overrides of its `perf/arm.env`, or, in a tree from
   before that file, the overrides its own copy of the gate set. A pull
   request that renames a configuration key changes both files for the head
   alone, and the base boots on the keys its binary reads; a base that still
   cannot start ends the run with exit 2, quoting its log. Each instance runs the
   FHIR facade over the facade tests' mapping set, the HL7 v2 face over TLS
   through the face tests' Observation context, and the change feed with its
   events lane following its CDR's outbox;
3. creates one Condition through each facade, the record the read and the
   search keep to; each CDR assigns its own composition uid, so each
   instance's Condition has its own id, which the gate hands to that
   instance as `READ_ID`;
4. runs `ferrohealth-perf ab` with `perf/plan.toml` over both instances of
   each arm, counting the transactions of each instance's CDR database, and
   judges its report again with `ferrohealth-perf compare`, the head's idle
   transactions replaced by the bridge's part;
5. plants a poller of the head's CDR database that never waits, and runs
   the idle phase of `perf/busy-loop.toml` beside it, judged the same way,
   which must fail on idle transactions.

The idle phase holds the head bridge to 2 % of one core, and what the bridge
adds to its CDR's database to five transactions a second, for 60 seconds,
while the HL7 v2 face and the events lane run with nothing to do; these are
absolute limits. The limit gates the bridge's own work, not the CDR's: a
FerroEHR 6.0.0-rc9 with no client makes about three transactions a second at
rest (replica lease renewal, access-log checkpoints, grant revision reads)
and about three for each read of its change feed, where 5.7.0 made about
one (#2755). So the gate counts the head's CDR alone in step 1 and the same
CDR with the bridge in step 4, each over the 60-second idle window, and
holds the difference, the second less the first, as
`idle.transactions_per_second`. The summary shows both counts and the
difference above the verdict. The report the tool wrote stays in
`target/perf/latest.json`, the one judged is `target/perf/bridge-part.json`,
and the CDR's own is `target/perf/cdr-alone/latest.json`. The planted
poller's run is judged the same way, so it still fails on what it adds.
Then four pairs of load phases run, each arm sending 40 arrivals a second for
177 seconds over the facade's hot paths, the `CapabilityStatement`, a create,
a read and a search, and over three ORU^R01 laboratory results sent over MLLP
with TLS as the `PERFLAB` sender, which the face must acknowledge `AA`:

- **`oru-repeated`:** one message sent again and again under one number (MSH-10).
  Its first delivery is stored and every later one is answered as a repeat, so
  this group holds the time of a repeat and never that of a stored result.
- **`oru-asked`:** each message has a number and an order of its own, so each
  result is stored. The patient index has another given name under the patient
  number, so the bridge asks the index about each message before it stores it.
- **`oru-confirmed`:** the same for a patient whom the index has as the message
  names them, so the index has just confirmed them for most messages.

The arrivals are
spread evenly over these seven groups, so each group answers 1011 requests in
each phase, and its p99 is set by its ten slowest answers. The gate judges a
p99, so the phase must give each group about 1000 answers: at 20 arrivals a
second for 60 seconds a group answered 240, its p99 was its third-slowest
answer, and a single delay of the runner made the `CapabilityStatement`'s
p99 of two code-identical arms differ by 62 % (#2717). The two phases
of a pair run at once, the arrivals of one arm half an interval after the
other's, so both arms meet the same runner at every moment. Each arm cycles
through the seven groups in the plan's order, and the arm that follows starts
its cycle four groups in, so each request of either arm lands half an
interval after the other arm's request of the group three places later. With
both arms starting at the same group, the leader's `metadata` landed while
the follower's ORU^R01, longer than half an interval, was still running,
and was 15 to 28 % slower at p50 than the follower's in every pair (#2721).
The plan keeps an odd count of requests and messages, since an even count
has no such start and the verdict warns about it. The first two
pairs take each arm's first instance and the next two its second, so each
instance meets both arms leading. The bridges run
with `[auth] enabled = false` on the runner, so the requests carry no token.

## Reading the report

The job's summary names each breach by its metric, such as
`idle.transactions_per_second` or `read.p95_ms`, with the base, the head,
their ratio, the tolerance, the noise floor and in how many pairs the head
breached. A load metric is judged on the median over the pairs of the head's
value over the base's in that pair, and its noise floor is the widest of the
two arms' spread and the spread of those pair ratios. Two instances of one
build on one runner can differ for a whole run. With two instances an arm,
that difference reaches only the pairs on one instance, so it widens the
floor and does not fail the head; a regression reaches both head instances,
so every pair. A metric fails when that median ratio is worse than the
larger of the tolerance and the noise floor, and the head breaches in most
of the pairs. A latency quantile breaches in a pair only when the head's
95 % interval lies wholly above the base's, scaled by that limit, so a pair
whose two intervals overlap shows no breach. The tolerances are the
tool's defaults: latency and CPU 25 %, throughput 20 %, memory 20 % and
transactions 10 %; a raise is a hand edit of `perf/plan.toml` in a pull
request that says why. The artifact `perf-report-attempt-<n>` holds the JSON
reports, every phase and each instance's plan values included, and the four
bridges' logs. Exit 1 is a breach. Exit 2 means the run cannot be judged: a generator
that lagged, a window that was not steady, a base that fell behind its
schedule, or a runner that stalled (every route's p99 over ten times its p50
at once).

Some runners stall every route for a whole job: on an AMD EPYC 9V74 the
tails reach 100 to 300 ms while the p50 holds
([FerroPIX #511](https://github.com/FerroHEALTH/FerroPIX/issues/511)). An
attempt that ends with exit 2 runs again on a fresh runner on any CPU model,
since a run that cannot be judged says nothing about the code. An attempt
that ends with exit 1 runs again only on a CPU model the perf workflow lists
in `STALL_PRONE`. An attempt whose job ends cancelled while the run goes on
lost its runner (a shutdown, or the job's time limit) and left no exit code,
so it runs again on a fresh runner too, on any CPU model. A run cancelled by
a newer push or by a person retries nothing, and an attempt job that failed
fails the gate. At most two retries run, and the gate passes when the last
attempt passed. A breach on any other model fails at once.

A stall-prone runner is almost never judgeable: its stalls strike the first
pair as often as the last, in either half of a window, and in both arms of a
pair at once, so the host stalls, and neither warm-up nor the order of the
pairs explains them. An attempt
that lands on a model `STALL_PRONE` lists therefore measures nothing and ends
with exit 2 at once, unless it is the last attempt, which measures wherever
it lands. The job summary
names each attempt's CPU model, its verdict and why a retry ran, and the
verdict's summary names each attempt, a cancelled one with why the next ran.

The build job builds two crates at a time (`CARGO_BUILD_JOBS=2`), and the
build step logs the runner's used memory, swap and free disk
each minute. The hosted runner has 16 GB. A release build of `fhir-types` with
every resource of all five FHIR releases peaks above it on its own, and the
runner shuts down. The bridge therefore compiles only the releases it
speaks, through the release features of `ferrobridge-term`, and only the
resources of each release it asks for, through the per-release resources
features of `fhir-types`. The bridge still links a second copy of
`fhir-types` through `ihe-atna` and `ihe-iti`, and four crates at a time
then peaked at 15 GB with swap in use and lost the runner, so the job builds
two at a time. Nothing is measured on the build runner: each attempt runs on a fresh
one and logs its memory before the gate measures anything.

## Latest numbers

These numbers come from the gate's run on the pull request that moved it to
`ferrohealth-perf` 0.29.0 (#2721, CI run 47917676522), with two instances
per arm and each group answering 1008 requests a phase in each arm. Its
first two attempts landed on a stall-prone AMD EPYC 9V74 and measured
nothing. The third ran on a 4-vCPU hosted runner, an Intel Xeon 6975P-C
with 15 GiB of memory, and judged its four pairs, two on each arm's first
instance and two on its second, each pair's follower starting three groups
into the cycle. Each figure is the head's median over the four pairs, with
the base beside it. Both builds are the same code, so the two columns show
how close two arms on one runner come. Latencies are in milliseconds and
include each instance's round trips to its CDR.

That plan had five groups. Its `oru` is the message `oru-repeated` sends now, so
its figures are those of a repeat, and the throughput, the CPU and the
transactions per request below hold no stored result.

| Group | p50 | p95 | p99 | Base p50 / p95 / p99 |
|---|---|---|---|---|
| `metadata` | 0.48 | 0.74 | 0.85 | 0.50 / 0.74 / 0.85 |
| `create` | 6.25 | 7.10 | 8.02 | 6.20 / 7.08 / 7.99 |
| `read` | 3.26 | 3.94 | 4.92 | 3.43 / 4.18 / 5.19 |
| `search` | 5.04 | 5.74 | 6.30 | 5.06 / 5.79 / 6.26 |
| `oru` (MLLP over TLS), a repeat | 11.95 | 13.44 | 15.07 | 11.74 / 13.09 / 15.15 |

| Metric | Head | Base |
|---|---|---|
| Throughput | 40.0 per second | 40.0 per second |
| CPU per request | 2.26 ms | 2.26 ms |
| CDR transactions per request | 6.18 | 6.18 |
| Peak memory | 109.6 MiB | 110.1 MiB |

Every metric's median ratio stayed between 0.95 and 1.02, and the head
breached in none of the four pairs. The widest noise floor was 1.22, on
`read` p99. The leader's `metadata` p50 over the follower's was 1.06, 0.94,
1.02 and 1.05 in the four pairs, where before 0.29.0 it was 1.15 to 1.28 in
every pair. At idle the head bridge used 0.08 % of one core against the 2 %
limit and held 94 MiB. Its CDR's database ran 4.6 transactions a second
against the limit of five. The arms sent FerroPIX 8 ITI-83 queries while
measured, under the ceiling of 100. With the self-test's poller planted
beside it, the database ran 20,378 transactions a second, and the gate
failed the idle phase as it should.

### What the question about a patient number costs

The bridge asks the patient index who has the number of a result. Run 52777918847 measured that
(commit `d85f565c4`, against v0.0.49, four pairs). Latencies are in milliseconds. The ratio is the
median of the four pairs, so it can differ from the quotient of the two columns.

| Group | v0.0.49 p50 / p95 / p99 | Head p50 / p95 / p99 | Ratio p50 / p95 / p99 |
|---|---|---|---|
| `oru-repeated` | 14.70 / 17.22 / 19.73 | 16.07 / 18.54 / 21.37 | 1.09 / 1.08 / 1.09 |
| `oru-asked` | 14.08 / 16.84 / 19.64 | 16.32 / 19.15 / 21.43 | 1.16 / 1.13 / 1.11 |
| `oru-confirmed` | 13.65 / 16.80 / 19.86 | 13.82 / 17.26 / 19.65 | 1.01 / 1.03 / 1.00 |

No pair passed the limit of 25 %. The bed keeps no audit records.

**With `[audit]` on the question costs more than that limit.** Run 52764144992 measured it once, on another
runner, with audit records in both arms, marks in the log and a stand-in for the Audit Record Repository
(the code of commit `b08f1fa30`):

| Group | v0.0.49 p50 / p95 | Head p50 / p95 | Ratio p50 / p95 |
|---|---|---|---|
| `oru-repeated` | 22.83 / 30.05 | 29.07 / 36.70 | 1.27 / 1.22 |
| `oru-asked` | 23.45 / 32.13 | 31.82 / 45.46 | 1.36 / 1.40 |
| `oru-confirmed` | 22.95 / 30.52 | 25.18 / 33.54 | 1.10 / 1.09 |

The gate does not measure this yet (#3841).

## Running it yourself

The gate reads the bridges' CPU and memory from `/proc`, so it judges them
on Linux. It needs Docker, `curl`, `git`, `jq` and `openssl`, or Podman with
`PERF_ENGINE=podman`:

```sh
cargo install ferrohealth-perf --version =0.29.0 --locked
bash scripts/perf/gate.sh build origin/main
bash scripts/perf/gate.sh run
```

On one machine `build` builds both arms in one tree under
`target/perf-build`: first the base, then the same tree brought to the
checkout by rewriting only the files the head changes, so cargo rebuilds for
the head only the crates the change reaches.

`bash scripts/perf/gate.sh --self-test` checks the pin reader, the plan's
placeholders, the seeded Condition, the base resolution, the three plans'
idle limits and the bridge's part of the idle transactions, with the
re-judgement's exit codes over a stub tool, on any machine.

## Per-request budgets

Beside the A/B gate, each hot path has fixed budgets that hold whatever the
runner. No specification governs them: they are FerroBRIDGE's own design.

- **Allocations and database statements.** The e2e lane runs the
  `facade::budget` case of the server's test binary
  (`app/ferrobridge-server/tests/it/facade/budget.rs`). It drives the
  facade's create, read and search of the synthetic Condition over a
  `wiremock` CDR, and the outbound lane's delivery of the changed
  composition, each over a real PostgreSQL state store. For each path it
  counts the allocations of the thread that polls the request, through
  `allocation-counter`, and the `sqlx::query` events the request sends.
  `BUDGETS` in that file holds each path's ceilings.
- **CPU instructions.** The `hot path instructions (callgrind)` job builds
  the binary `hot_path_instructions` from the crates of the head's release
  build and counts, with callgrind, the instructions of each path's in-process work: the facade's
  mapping of the Condition to its composition and back, and the HL7 v2
  face's parse and acknowledgment of an ORU^R01. `perf/instructions.ceilings`
  holds each path's ceiling.

A figure over its ceiling fails the job, which prints every path's figure
beside its ceiling. Lowering a ceiling is a normal change. Raising one needs
its cause stated in the pull request.

To run them yourself:

```sh
# The allocation and statement budgets (starts a PostgreSQL container).
FERROBRIDGE_E2E=1 cargo nextest run -p ferrobridge-server \
  -E 'test(/facade::budget::/)' --no-capture
# The instruction ceilings (Linux, with valgrind installed).
bash scripts/perf/instructions.sh
```

Instruction counts differ between platforms, so a ceiling is set from the
CI run's figures, never from a local one.
