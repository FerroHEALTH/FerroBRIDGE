#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The performance gate of the bridge (#1656): ferrohealth-perf
# (FerroHEALTH/FerroSYS#249) in its A/B mode, the head of a change judged
# against its base measured beside it on the same runner. Each arm is the
# release build of ferrobridge over its own FerroEHR CDR and its own CDR
# database, at the "FerroEHR CDR image" and "FerroEHR CDR database image"
# pins of docs/VERSIONS.md, with one RabbitMQ and one FerroTERM terminology
# server at their pins for both. Each arm whose tree names an identity
# source asks one FerroPIX, at its pin, for the ITI-83 pseudonym of every
# subject it resolves, its token signed by a stub OpenID Provider at its pin;
# a base from before the facade needed one asks nothing, so the head's
# latency then carries an ITI-83 round trip the base's does not. With no
# BASE, such a base gives way to the oldest later commit that asks one.
#
#   scripts/perf/gate.sh build [BASE]
#       Builds target/release/ferrobridge of the checkout, the head, and of
#       its base: the merge base of HEAD with BASE, a commit or ref, or with
#       no BASE the newest v* tag before HEAD that has a published GitHub
#       release, a tag that was never published skipped (the oldest commit after it
#       with the gate contract when the tag carries none, and then with an
#       identity source when HEAD names one and that commit does not), else
#       HEAD's first parent, and writes why into target/perf-base/why. Both
#       arms build in one tree, target/perf-build, with its own toolchain pin:
#       first the base from `git archive` of that commit, then the same tree
#       brought to the checkout by rewriting only the files that differ, so
#       cargo rebuilds for the head only the crates the change reaches.
#   scripts/perf/gate.sh build-base [BASE]
#       Builds the base alone, as `build` does, into target/perf-base.
#   scripts/perf/gate.sh build-head
#       Builds target/release/ferrobridge of the checkout alone, so the two
#       arms can build on two runners at once.
#   scripts/perf/gate.sh pack base|head FILE
#       Writes FILE, a tar of one built arm: the base's binary, commit and
#       reason with the ferrohealth-perf on PATH, or the head's binary, so a
#       later job on another runner measures the same binaries without
#       building them again.
#   scripts/perf/gate.sh unpack FILE...
#       Restores what `pack` wrote into the checkout, both arms between the
#       files, puts ferrohealth-perf under target/perf-tools, and extracts the
#       base's tree from its commit with `git archive`, which needs that
#       commit in the checkout's history.
#   scripts/perf/gate.sh run
#       Starts two instances of each arm (head and head-2, base and base-2),
#       each a CDR with its database and a state store of its own, with
#       RabbitMQ and FerroTERM over the v2-to-FHIR guide's table ConceptMaps
#       on loopback, loads the two synthetic templates into each CDR, starts
#       each instance's ferrobridge in its arm's tree under that tree's configuration contract (its
#       perf/ferrobridge.toml and perf/arm.env, or for a tree from before
#       that file the overrides its own gate set), over its tree's facade and
#       HL7 v2 mapping fixtures, seeds a Condition through each facade, and runs `ferrohealth-perf ab` over
#       perf/plan.toml with both instances of each arm and each instance's
#       values, which the pairs take in turn, so the spread between two
#       instances of one build reaches the noise floor
#       (FerroHEALTH/FerroSYS#489): the head's idle phase held to absolute
#       limits, then pairs of load phases, the facade's requests and an
#       ORU^R01 over MLLP with TLS. Then it plants a poller of the head's
#       CDR database that never waits and runs the idle phase of
#       perf/busy-loop.toml beside it, which must fail on idle transactions.
#       Exit 0 when both hold, 1 when the gate fails or the planted poller
#       passes, 2 when the run cannot be judged or set up.
#   scripts/perf/gate.sh --self-test
#       Proves the pin reader, the plan's placeholders, the seeded Condition,
#       the agreement of the two plans' idle limits, each arm's overrides
#       from perf/arm.env and from an older tree's gate, and the base
#       resolution offline.
#
# Needs Docker (or Podman through PERF_ENGINE=podman), curl, git, jq,
# openssl and ferrohealth-perf on PATH; the servers' CPU and memory are read
# from /proc, so the gate judges them on Linux alone. No specification
# governs this: our own design.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
readonly PLAN=perf/plan.toml
readonly BUSY_PLAN=perf/busy-loop.toml
readonly CONFIG=perf/ferrobridge.toml
readonly ARM_ENV=perf/arm.env
readonly GATE=scripts/perf/gate.sh
readonly WORK=target/perf-run
readonly BASE_TREE=target/perf-base
readonly BUILD_TREE=target/perf-build
readonly TOOLS=target/perf-tools
readonly NETWORK=ferrobridge-perf
readonly BROKER_NAME=ferrobridge-perf-broker
readonly TERMINOLOGY_NAME=ferrobridge-perf-terminology
readonly TERMINOLOGY=http://127.0.0.1:18100
# The head arm's identity source, its database and the issuer of its tokens,
# at the loopback addresses perf/ferrobridge.toml names.
readonly ISSUER_NAME=ferrobridge-perf-issuer
readonly ISSUER=http://127.0.0.1:18180/perf
readonly PIX_NAME=ferrobridge-perf-pix
readonly PIX_DB_NAME=ferrobridge-perf-pix-db
readonly PIX_DB_PORT=15452
readonly PIX=http://127.0.0.1:18110
# The client FerroPIX trusts as the Source of the subjects' domains, which
# seeds the plan's subjects over ITI-104.
readonly PIX_SOURCE=ferrobridge-perf-source
# The client FerroPIX sends the head arm's PMIR feed as, which the arm's
# [identity_source.cache] feed_clients admits.
readonly FEED_CLIENT=ferropix-perf
# The client the request set and the seeds call each facade as.
readonly LOAD_CLIENT=ferrobridge-perf-load
# The domain of the ORU^R01's PID-3, whose assigning authority is an ISO OID.
readonly V2_SUBJECTS=urn:oid:2.999.1.7
# The pseudonym domain the head arm's EHRs are keyed in.
readonly PSEUDONYMS=urn:oid:2.999.9
# The most ITI-83 queries the run may send FerroPIX while every cached arm's
# pseudonym cache serves: the plan names three subjects, each asked again
# after a feed message or the cache's max_age (#2425).
readonly ITI83_CEILING=100
# FerroPIX's configuration and its two throwaway secrets, outside $WORK so
# the server's non-root user reads them.
readonly PIX_FILES=target/perf-pix
# The database CA's certificate, the server certificates it signed and the
# pg_hba.conf every PostgreSQL of the run serves, under $WORK.
readonly DB_TLS=tls/db
readonly TEMPLATES=(tools/ferrobridge-testkit/fixtures/opt/diagnoses.opt tools/ferrobridge-testkit/fixtures/opt/diagnose.opt)
# The facade's mapping set and the HL7 v2 face's Observation context, under
# each arm's own tree.
readonly MAPPINGS=(app/ferrobridge-server/tests/it/repeated app/ferrobridge-server/tests/it/hl7v2_fixtures)
# The v2-to-FHIR guide and FerroBRIDGE's value package, whose table
# ConceptMaps the terminology server answers the HL7 v2 face from.
readonly GUIDE_MAPS=tools/fhir-codegen/vendor/hl7.fhir.uv.v2mappings/package
readonly VALUE_MAPS=terminology/hl7v2-values
# HL7 Terminology, which holds the value sets the guide's table maps name as
# their source.
readonly THO=tools/fhir-codegen/vendor/hl7.terminology/package
# Where a tree from before the maps were generated keeps the guide, which its
# binary still reads through [hl7v2] concept_maps.
readonly DIRECTORY_MAPS=crates/ferrobridge-hl7v2/vendor/hl7.fhir.uv.v2mappings/package
readonly CONDITION=tools/ferrobridge-testkit/fixtures/fhir/r4/condition.json
readonly PROFILE=http://example.org/fhir/StructureDefinition/ferrobridge-facade-diagnosis
readonly SUBJECTS=http://example.org/fhir/sid/ferrobridge-subject
readonly READER=ferrobridge-perf-events
# The subject named in the HL7 v2 face's sender list and the PERFLAB
# client certificate.
readonly SENDER_SUBJECT=perflab.example.org
# A poll of a table of the CDR's database with no wait between two reads.
readonly POLL='SELECT count(*) FROM public.perf_busy_loop;'
# The instances of the two arms, each with its own CDR, CDR database, state
# store and bridge: the pairs take head and base, then head-2 and base-2.
readonly INSTANCES=(head base head-2 base-2)
engine="${PERF_ENGINE:-docker}"

die() {
  echo "perf-gate: $*" >&2
  exit 2
}

# The loopback ports of each instance: the facade, the MLLP listener, the
# CDR, its database and the bridge's state store.
port() {
  local arm="$1" service="$2"
  case "$arm:$service" in
    head:facade) echo 18080 ;;
    base:facade) echo 18081 ;;
    head-2:facade) echo 18082 ;;
    base-2:facade) echo 18083 ;;
    head:mllp) echo 12575 ;;
    base:mllp) echo 12576 ;;
    head-2:mllp) echo 12577 ;;
    base-2:mllp) echo 12578 ;;
    head:cdr) echo 18090 ;;
    base:cdr) echo 18091 ;;
    head-2:cdr) echo 18092 ;;
    base-2:cdr) echo 18093 ;;
    head:db) echo 15432 ;;
    base:db) echo 15433 ;;
    head-2:db) echo 15434 ;;
    base-2:db) echo 15435 ;;
    head:state) echo 15442 ;;
    base:state) echo 15443 ;;
    head-2:state) echo 15444 ;;
    base-2:state) echo 15445 ;;
    *) die "no port $service for $arm" ;;
  esac
}

facade() { echo "http://127.0.0.1:$(port "$1" facade)"; }
cdr_origin() { echo "http://127.0.0.1:$(port "$1" cdr)"; }
# The state store's URL: TLS with the server verified against the run's
# database CA (PostgreSQL 19 documentation, section 32.19).
state_url() {
  local arm="$1"
  echo "postgresql://postgres:${pg_password}@127.0.0.1:$(port "$arm" state)/postgres?sslmode=verify-full&sslrootcert=$root/$WORK/$DB_TLS/ca.pem"
}
# The CDR database's URL for ferrohealth-perf's instruments, over the Unix
# socket the container shares, since the tool's database client speaks no TLS.
admin_url() {
  local arm="$1"
  echo "postgresql:///ferroehr?user=postgres&host=/${root#/}/$WORK/$arm/db-socket"
}

# pin ITEM [MATRIX]: the pin of the docs/VERSIONS.md row whose first cell is
# ITEM, backticks off.
pin() {
  local item="$1" matrix="${2:-$root/docs/VERSIONS.md}"
  awk -F'|' -v item="$item" '{ gsub(/^[[:space:]]+|[[:space:]]+$/, "", $2) }
    $2 == item { v = $3; gsub(/[[:space:]`]/, "", v); print v; exit }' "$matrix"
}

# placeholders PLAN: the names of PLAN's placeholders, sorted, one per line.
placeholders() {
  local plan="$1"
  grep -oE '@[A-Z][A-Z0-9_]*@' "$plan" | tr -d '@' | sort -u
}

# idle_table PLAN: the [idle] table of PLAN, blank lines off.
idle_table() {
  local plan="$1"
  awk '/^\[/ { inside = ($0 == "[idle]"); next }
       inside && !/^[[:space:]]*$/ { print }' "$plan"
}

# condition SUBJECT: the synthetic Condition of the testkit, claiming the
# facade fixtures' profile, for the subject named by identifier SUBJECT.
condition() {
  local subject="$1"
  jq --compact-output --arg profile "$PROFILE" --arg system "$SUBJECTS" --arg value "$subject" \
    'del(.id) | .meta = {profile: [$profile]}
     | .subject = {identifier: {system: $system, value: $value}}' "$root/$CONDITION"
}

wait_for() {
  local what="$1" tries="$2"
  shift 2
  for _ in $(seq 1 "$tries"); do
    "$@" > /dev/null 2>&1 && return 0
    sleep 1
  done
  die "$what did not come up"
}

# broker_up: RabbitMQ has logged that it accepts connections.
broker_up() {
  "$engine" logs "$BROKER_NAME" 2>&1 | grep -qF "Server startup complete"
}

# base_rev [BASE] [AT]: the commit the base is built from, as `build` names
# it, resolved from AT (HEAD by default), with the reason on stderr. A
# previous release that carries no gate contract (neither perf/arm.env nor
# scripts/perf/gate.sh) gives way to the oldest commit after it that does,
# the nearest point both arms can be booted and measured from. Then, when AT
# asks an identity source and that base does not, the base gives way to the
# oldest commit after it that does (like_for_like). An explicit BASE is
# measured as given.
base_rev() {
  local base="${1:-}" at="${2:-HEAD}" tag tagged rev found=""
  # The commit before the push that created a branch is all zeros.
  [[ "$base" =~ ^0+$ ]] && base=""
  local status=0 released=""
  if [[ -z "$base" ]]; then
    released="$(previous_release "$at")" || status=$?
    # NOTE: no specification governs this: our own design; only "no published tag" (1) falls
    # back to the first parent, so an unreachable API ends the run.
    [[ "$status" -le 1 ]] || exit "$status"
  fi
  if [[ -n "$base" ]]; then
    git -C "$root" merge-base "$at" "$base"
    echo "the merge base of $at with $base" >&2
  elif [[ -n "$released" ]]; then
    local release skipped=""
    tag="${released%%$'\n'*}"
    [[ "$released" != *$'\n'* ]] || skipped="${released#*$'\n'}"
    release="the previous release $tag"
    if [[ -n "$skipped" ]]; then
      release="the previous published release $tag, since $skipped never published a GitHub release"
    fi
    tagged="$(git -C "$root" rev-parse "$tag^{commit}")"
    if has_contract "$tagged"; then
      like_for_like "$tagged" "$at" "$release"
      return 0
    fi
    while IFS= read -r rev; do
      if has_contract "$rev"; then
        found="$rev"
        break
      fi
    done < <(git -C "$root" rev-list --reverse --first-parent --ancestry-path "$tagged..$at")
    if [[ -z "$found" ]]; then
      echo "no commit after $tag up to $at carries the gate contract" >&2
      return 1
    fi
    like_for_like "$found" "$at" \
      "the oldest commit after $tag that carries the gate contract, since $tag carries neither $ARM_ENV nor a $GATE whose serve() sets the arm's overrides${skipped:+ ($tag is the previous published release, since $skipped never published a GitHub release)}"
  else
    git -C "$root" rev-parse "$at^1"
    echo "the first parent of $at" >&2
  fi
}

# previous_release AT: the newest v* tag before AT that has a published
# GitHub release, on its first line, and on its second the tags before it
# that were tagged and never published, which it skipped, comma-separated.
# Fails when no tag before AT is published.
previous_release() {
  local at="$1" tag excluded=() skipped=""
  while tag="$(git -C "$root" describe --tags --abbrev=0 --match 'v*' "${excluded[@]}" "$at^" 2> /dev/null)"; do
    if published "$tag"; then
      printf '%s\n%s\n' "$tag" "$skipped"
      return 0
    fi
    skipped="${skipped:+$skipped, }$tag"
    excluded+=(--exclude "$tag")
  done
  return 1
}

# published TAG: whether TAG has a GitHub release that is no draft. The
# newline-separated tags in PERF_PUBLISHED answer when it is set (the
# self-test); otherwise the GitHub API is asked, a 404 answering no and any
# other failure ending the run, so an unreachable API never passes as an
# unpublished tag.
published() {
  local tag="$1" repo answer
  if [[ -n "${PERF_PUBLISHED+set}" ]]; then
    grep -qxF "$tag" <<< "$PERF_PUBLISHED"
    return
  fi
  repo="${GITHUB_REPOSITORY:-FerroHEALTH/FerroBRIDGE}"
  if answer="$(gh api "repos/$repo/releases/tags/$tag" --jq '.draft' 2>&1)"; then
    [[ "$answer" = "false" ]]
    return
  fi
  grep -qF 'HTTP 404' <<< "$answer" && return 1
  die "cannot tell whether $tag has a published GitHub release: $answer"
}

# like_for_like REV AT WHY: prints the base for a head at AT, REV chosen for
# WHY, with the reason on stderr. A head whose perf/ferrobridge.toml names an
# identity source pays an ITI-83 round trip on every subject it resolves, so
# a base that names none gives way to the oldest commit after it, up to and
# not including AT, that names one and carries the gate contract: both arms
# then pay it, and the reason says which commits the measurement leaves out.
# With no such commit the base stays REV and the reason says the head's
# figures carry the round trip, which the gate judges in full.
like_for_like() {
  local rev="$1" at="$2" why="$3" head next
  if ! identity_at "$at" || identity_at "$rev"; then
    echo "$rev"
    echo "$why" >&2
    return 0
  fi
  head="$(git -C "$root" rev-parse "$at^{commit}")"
  while IFS= read -r next; do
    [[ "$next" != "$head" ]] || break
    if identity_at "$next" && has_contract "$next"; then
      echo "$next"
      echo "the oldest commit after $rev whose $CONFIG names [identity_source], since $why asks no identity source and the head asks one over ITI-83 for every subject it resolves; both arms now make that round trip, and the commits from $rev up to this one are left out of the measurement" >&2
      return 0
    fi
  done < <(git -C "$root" rev-list --reverse --first-parent --ancestry-path "$rev..$at")
  echo "$rev"
  echo "$why, which asks no identity source while the head asks one over ITI-83 for every subject it resolves, so the head's facade figures carry that round trip and the gate judges them with it" >&2
}

# identity_at REV: whether REV's perf/ferrobridge.toml names an identity
# source, as pseudonymous reads a tree.
identity_at() {
  local rev="$1"
  git -C "$root" show "$rev:$CONFIG" 2> /dev/null | grep -q '^\[identity_source\]'
}

# has_contract REV: REV carries the gate contract, a perf/arm.env or a gate
# whose serve() sets the FERROBRIDGE__ overrides an arm's are derived from.
has_contract() {
  local rev="$1"
  git -C "$root" cat-file -e "$rev:$ARM_ENV" 2> /dev/null && return 0
  git -C "$root" show "$rev:$GATE" 2> /dev/null | serve_block | grep -qE '^[[:space:]]*FERROBRIDGE__[A-Z0-9_]+='
}

# serve_block: the serve() function of the gate on stdin.
serve_block() {
  awk '/^serve\(\) \{/ { on = 1 } on { print } on && /^\}/ { exit }'
}

# to_checkout REV TREE: brings TREE, an extract of REV, to the checkout's
# files: each file the checkout changes against REV (committed or not) or
# adds untracked is copied, and each it lacks is removed. A file left alone
# keeps its modification time, which is what tells cargo it is unchanged.
to_checkout() {
  local rev="$1" tree="$2" path
  while IFS= read -r -d '' path; do
    if [[ -e "$root/$path" || -L "$root/$path" ]]; then
      mkdir -p "$tree/$(dirname "$path")"
      rm -f "$tree/$path"
      cp -P "$root/$path" "$tree/$path"
    else
      rm -f "$tree/$path"
    fi
  done < <(git -C "$root" diff --name-only --no-renames -z "$rev" -- && git -C "$root" ls-files --others --exclude-standard -z)
}

# build_base [BASE]: the base's release binary into
# target/perf-base/ferrobridge, built in target/perf-build from its commit
# with that tree's own toolchain pin.
build_base() {
  local base="${1:-}" rev why
  cd "$root"
  why="$(mktemp)"
  rev="$(base_rev "$base" 2> "$why")" || die "the base of ${base:-the previous release} cannot be resolved: $(< "$why")"
  echo "perf-gate: the base is $rev, $(< "$why")"
  rm -rf "$BASE_TREE" "$BUILD_TREE"
  mkdir -p "$BUILD_TREE"
  base_source "$rev"
  mv "$why" "$BASE_TREE/why"
  git archive "$rev" | tar -x -C "$BUILD_TREE"
  (cd "$BUILD_TREE" && cargo build --release --locked -p ferrobridge-server --bin ferrobridge --target-dir "$root/target")
  cp target/release/ferrobridge "$BASE_TREE/ferrobridge"
}

# build_head: the checkout's release binary into target/release/ferrobridge.
build_head() {
  cd "$root"
  cargo build --release --locked -p ferrobridge-server --bin ferrobridge
}

# build [BASE]: the base, then the head in the same tree and target
# directory, so a local run rebuilds for the head only what the change
# reaches.
build() {
  build_base "$@"
  to_checkout "$(< "$BASE_TREE/rev")" "$BUILD_TREE"
  (cd "$BUILD_TREE" && cargo build --release --locked -p ferrobridge-server --bin ferrobridge --target-dir "$root/target")
}

# base_source REV: the base's tree of REV under target/perf-base/src, and
# REV in target/perf-base/rev.
base_source() {
  local rev="$1"
  rm -rf "$BASE_TREE/src"
  mkdir -p "$BASE_TREE/src"
  git -C "$root" archive "$rev" | tar -x -C "$root/$BASE_TREE/src"
  printf '%s\n' "$rev" > "$root/$BASE_TREE/rev"
}

# pack ARM FILE: one built arm in a tar that keeps its modes: the base's
# binary, commit and reason with ferrohealth-perf, or the head's binary.
pack() {
  [[ $# -eq 2 ]] || die "usage: gate.sh pack base|head FILE"
  local arm="$1" file="$2" tool
  cd "$root"
  case "$arm" in
    base)
      [[ -x "$BASE_TREE/ferrobridge" && -s "$BASE_TREE/rev" && -s "$BASE_TREE/why" ]] ||
        die "the base is not built: run gate.sh build-base first"
      tool="$(command -v ferrohealth-perf)" || die "ferrohealth-perf is not on PATH"
      mkdir -p "$TOOLS"
      [[ "$tool" -ef "$TOOLS/ferrohealth-perf" ]] || cp "$tool" "$TOOLS/ferrohealth-perf"
      tar -cf "$file" "$BASE_TREE/ferrobridge" "$BASE_TREE/rev" "$BASE_TREE/why" "$TOOLS/ferrohealth-perf"
      ;;
    head)
      [[ -x target/release/ferrobridge ]] || die "the head is not built: run gate.sh build-head first"
      tar -cf "$file" target/release/ferrobridge
      ;;
    *) die "usage: gate.sh pack base|head FILE" ;;
  esac
}

# unpack FILE...: what pack wrote, back in the checkout, which must then hold
# both arms, and the base's tree extracted again from its commit.
unpack() {
  [[ $# -ge 1 ]] || die "usage: gate.sh unpack FILE..."
  local file rev
  for file in "$@"; do
    file="$(cd "$(dirname "$file")" && pwd)/$(basename "$file")"
    (cd "$root" && tar -xf "$file")
  done
  cd "$root"
  [[ -x target/release/ferrobridge ]] || die "no packed head among $*"
  [[ -x "$BASE_TREE/ferrobridge" && -s "$BASE_TREE/rev" && -x "$TOOLS/ferrohealth-perf" ]] || die "no packed base among $*"
  rev="$(< "$BASE_TREE/rev")"
  git cat-file -e "$rev^{commit}" 2> /dev/null || die "the base $rev is not in this checkout's history"
  base_source "$rev"
}

# The run's PostgreSQL passwords: the superuser of every database the gate
# starts, and the role the CDR database image creates for the CDR.
pg_password=""
cdr_db_password=""
head_pid=""
base_pid=""
head_pid_2=""
base_pid_2=""
poller_pid=""
cleanup() {
  [[ -n "$poller_pid" ]] && kill "$poller_pid" 2> /dev/null || true
  local pid arm
  for pid in "$head_pid" "$base_pid" "$head_pid_2" "$base_pid_2"; do
    [[ -n "$pid" ]] && kill "$pid" 2> /dev/null || true
    [[ -n "$pid" ]] && wait "$pid" 2> /dev/null || true
  done
  for arm in "${INSTANCES[@]}"; do
    # The database's socket and lock, owned by its postgres user in a sticky
    # directory, would otherwise keep the next run from removing $WORK.
    "$engine" exec "ferrobridge-perf-$arm-db" sh -c 'rm -f /var/run/postgresql/.s.PGSQL.*' \
      > /dev/null 2>&1 || true
    "$engine" rm --force "ferrobridge-perf-$arm-cdr" "ferrobridge-perf-$arm-db" \
      "ferrobridge-perf-$arm-state" > /dev/null 2>&1 || true
  done
  "$engine" rm --force "$BROKER_NAME" "$TERMINOLOGY_NAME" "$PIX_NAME" "$PIX_DB_NAME" \
    "$ISSUER_NAME" > /dev/null 2>&1 || true
  "$engine" network rm "$NETWORK" > /dev/null 2>&1 || true
}

# tls: a CA, the MLLP listeners' certificate for 127.0.0.1, and the PERFLAB
# sender's client identity (its certificate and key in one file), under
# $WORK/tls.
tls() {
  local dir="$WORK/tls"
  mkdir -p "$dir"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=ferrobridge perf CA" \
    -keyout "$dir/ca.key" -out "$dir/ca.pem" 2> /dev/null
  openssl req -newkey rsa:2048 -nodes -subj "/CN=127.0.0.1" \
    -keyout "$dir/mllp-key.pem" -out "$dir/mllp.csr" 2> /dev/null
  printf 'subjectAltName = IP:127.0.0.1, DNS:localhost\n' > "$dir/server.cnf"
  openssl x509 -req -in "$dir/mllp.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca.key" \
    -CAcreateserial -days 1 -extfile "$dir/server.cnf" -out "$dir/mllp-chain.pem" 2> /dev/null
  openssl req -newkey rsa:2048 -nodes -subj "/CN=$SENDER_SUBJECT" \
    -keyout "$dir/perflab-key.pem" -out "$dir/perflab.csr" 2> /dev/null
  printf 'subjectAltName = DNS:%s\nextendedKeyUsage = clientAuth\n' "$SENDER_SUBJECT" > "$dir/client.cnf"
  openssl x509 -req -in "$dir/perflab.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca.key" \
    -CAcreateserial -days 1 -extfile "$dir/client.cnf" -out "$dir/perflab-cert.pem" 2> /dev/null
  cat "$dir/perflab-cert.pem" "$dir/perflab-key.pem" > "$dir/perflab.pem"
}

# database_tls NAME...: the run's database CA, a development CA for nothing
# else, and with it a server certificate for each database container NAME,
# valid for its name and for 127.0.0.1, as $WORK/$DB_TLS/NAME.pem and
# NAME-key.pem, beside a pg_hba.conf that admits TCP over TLS alone. The CA's
# key is deleted once the certificates are signed.
database_tls() {
  local dir="$WORK/$DB_TLS" name
  mkdir -p "$dir"
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 \
    -subj "/CN=ferrobridge perf database CA" -addext 'basicConstraints = critical, CA:TRUE' \
    -addext 'keyUsage = critical, keyCertSign, cRLSign' \
    -keyout "$dir/ca-key.pem" -out "$dir/ca.pem" 2> /dev/null
  for name in "$@"; do
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj "/CN=$name" \
      -keyout "$dir/$name-key.pem" -out "$dir/$name.csr" 2> /dev/null
    printf '%s\n' "subjectAltName = DNS:$name, DNS:localhost, IP:127.0.0.1" \
      'basicConstraints = critical, CA:FALSE' 'keyUsage = critical, digitalSignature' \
      'extendedKeyUsage = serverAuth' > "$dir/$name.ext"
    openssl x509 -req -in "$dir/$name.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca-key.pem" \
      -CAcreateserial -days 1 -extfile "$dir/$name.ext" -out "$dir/$name.pem" 2> /dev/null
    rm -f "$dir/$name.csr" "$dir/$name.ext"
  done
  rm -f "$dir/ca-key.pem" "$dir/ca.srl"
  printf '%s\n' 'local all all trust' 'hostnossl all all all reject' \
    'hostssl all all all scram-sha-256' > "$dir/pg_hba.conf"
}

# A database's start: its key handed to the postgres user at 0600, as
# PostgreSQL asks (<https://www.postgresql.org/docs/current/ssl-tcp.html>),
# then the image's entrypoint with TLS 1.3 on and the pg_hba.conf that
# refuses TCP without TLS.
# shellcheck disable=SC2016 # expanded by the container's shell
readonly DATABASE_TLS_START='install -d -o postgres -g postgres -m 700 /run/perf-tls &&
  install -o postgres -g postgres -m 600 "/tls/$NAME-key.pem" /run/perf-tls/server.key &&
  install -o postgres -g postgres -m 644 "/tls/$NAME.pem" /run/perf-tls/server.crt &&
  install -o postgres -g postgres -m 644 /tls/pg_hba.conf /run/perf-tls/pg_hba.conf &&
  exec docker-entrypoint.sh postgres -c ssl=on -c ssl_min_protocol_version=TLSv1.3 \
    -c ssl_cert_file=/run/perf-tls/server.crt -c ssl_key_file=/run/perf-tls/server.key \
    -c hba_file=/run/perf-tls/pg_hba.conf'

# cdr ARM: starts ARM's CDR database and CDR on the gate's network. The CDR
# reaches its database over TLS with sslmode=verify-full against the run's
# database CA (PostgreSQL 19 documentation, section 32.19); the database's
# Unix socket directory is ARM's db-socket, which admin_url names.
cdr() {
  local arm="$1" db_image="$2" cdr_image="$3" db="ferrobridge-perf-$1-db"
  mkdir -p "$WORK/$arm/db-socket"
  "$engine" run --quiet --detach --name "$db" --network "$NETWORK" \
    --publish "127.0.0.1:$(port "$arm" db):5432" --env "POSTGRES_PASSWORD=$pg_password" \
    --env "PG_INIT_PASSWORD=$cdr_db_password" \
    --volume "$root/$WORK/$DB_TLS:/tls:ro" --env "NAME=$db" \
    --volume "$root/$WORK/$arm/db-socket:/var/run/postgresql" \
    --entrypoint /bin/sh "$db_image" -c "$DATABASE_TLS_START" > /dev/null
  wait_for "the $arm CDR's PostgreSQL" 120 "$engine" exec "$db" \
    pg_isready --host 127.0.0.1 --username ferroehr --dbname ferroehr
  "$engine" run --quiet --detach --name "ferrobridge-perf-$arm-cdr" --network "$NETWORK" \
    --publish "127.0.0.1:$(port "$arm" cdr):8080" \
    --volume "$root/$WORK/$DB_TLS/ca.pem:/etc/ferroehr/database-ca.pem:ro" \
    --env "FERROEHR__DATABASE__URL=postgres://ferroehr:${cdr_db_password}@${db}:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr/database-ca.pem" \
    --env FERROEHR__AUTH__ENABLED=false --env FERROEHR__RECORD__SUBJECT_INDEX=local \
    --env FERROEHR__USAGE_REPORT__ENABLED=false --env FERROEHR__AUTHZ__GRANTS__ALLOWED=commit_composition,read_change_feed \
    "$cdr_image" > /dev/null
}

# reader ARM: grants READER the change feed of ARM's CDR on the operator's
# authority (`ferroehr party-binding grant`) and reads the feed until the CDR
# serves it, so every commit writes its outbox row for the bridge.
reader() {
  local arm="$1"
  "$engine" exec "ferrobridge-perf-$arm-cdr" /usr/local/bin/ferroehr party-binding grant \
    --issuer urn:ferrobridge:perf --client-id "$READER" --operation read_change_feed \
    --element "reader=$READER" > /dev/null
  wait_for "the $arm CDR's change feed" 60 curl --fail --silent \
    "$(cdr_origin "$arm")/ferroehr/rest/extensions/v1/admin/outbox/$READER?limit=1&domain=clinical"
}

# state ARM IMAGE: starts ARM's state store, a PostgreSQL of IMAGE serving
# TLS alone, as state_url reaches it.
state() {
  local arm="$1" image="$2" name="ferrobridge-perf-$1-state"
  "$engine" run --quiet --detach --name "$name" \
    --publish "127.0.0.1:$(port "$arm" state):5432" --env "POSTGRES_PASSWORD=$pg_password" \
    --volume "$root/$WORK/$DB_TLS:/tls:ro" --env "NAME=$name" \
    --entrypoint /bin/sh "$image" -c "$DATABASE_TLS_START" > /dev/null
  wait_for "the $arm state store" 120 "$engine" exec "$name" \
    pg_isready --host 127.0.0.1 --username postgres --dbname postgres
}

# templates ARM TREE: loads TREE's synthetic templates into ARM's CDR.
templates() {
  local arm="$1" tree="$2" template status
  for template in "${TEMPLATES[@]}"; do
    status="$(curl --silent --output "$WORK/$arm/template.json" --write-out '%{http_code}' \
      --header 'content-type: application/xml' --data-binary "@$tree/$template" \
      "$(cdr_origin "$arm")/ferroehr/rest/openehr/v1/definition/template/adl1.4")"
    [[ "$status" = 201 ]] ||
      die "the $arm CDR answered $status to $template: $(head -c 400 "$WORK/$arm/template.json")"
  done
}

# arm_env ARM TREE: the FERROBRIDGE__ overrides of ARM's bridge in TREE, one
# NAME=VALUE per line, as TREE defines them: its perf/arm.env filled for ARM,
# or, in a tree from before that file, what its own gate's serve() set. Exit
# 2 when TREE defines neither or holds a line the gate cannot read.
arm_env() {
  local arm="$1" tree="$2"
  if [[ -f "$tree/$ARM_ENV" ]]; then
    fill "$arm" "$tree/$ARM_ENV"
  elif [[ -f "$tree/$GATE" ]]; then
    derive "$arm" "$tree/$GATE"
  else
    die "$tree holds neither $ARM_ENV nor $GATE, so it defines no overrides"
  fi
}

# fill ARM FILE: FILE's assignments with ARM's values in its placeholders.
fill() {
  local arm="$1" file="$2" line name value
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ "$line" =~ ^[[:space:]]*(#|$) ]] && continue
    [[ "$line" =~ ^(FERROBRIDGE__[A-Z0-9_]+)=(.*)$ ]] || die "$file: not a FERROBRIDGE__ assignment: $line"
    name="${BASH_REMATCH[1]}"
    value="${BASH_REMATCH[2]}"
    value="${value//@ARM@/"$arm"}"
    value="${value//@FACADE_PORT@/"$(port "$arm" facade)"}"
    value="${value//@MLLP_PORT@/"$(port "$arm" mllp)"}"
    value="${value//@CDR@/"$(cdr_origin "$arm")"}"
    value="${value//@FACADE@/"$(facade "$arm")"}"
    value="${value//@DIR@/"$root/$WORK/$arm"}"
    value="${value//@TLS@/"$root/$WORK/tls"}"
    value="${value//@TERMINOLOGY@/"$TERMINOLOGY"}"
    value="${value//@STATE@/"$(state_url "$arm")"}"
    if [[ "$value" =~ @[A-Z][A-Z0-9_]*@ ]]; then
      die "$file: $name names the unknown placeholder ${BASH_REMATCH[0]}"
    fi
    printf '%s=%s\n' "$name" "$value"
  done < "$file"
}

# derive ARM GATE: the variables the serve() of GATE, a tree's own copy of
# this script from before perf/arm.env, set on its bridge, evaluated for ARM
# with the names that function read: arm, dir, tree, root, the port helpers,
# and GATE's own scalar constants this script does not define.
derive() {
  local arm="$1" gate="$2" line name value found=0
  # shellcheck disable=SC2034 # read by the evaluated values
  local dir="$root/$WORK/$arm"
  while IFS= read -r line; do
    [[ "$line" =~ ^readonly[[:space:]]+([A-Z_][A-Z0-9_]*)=([^\(].*)$ ]] || continue
    name="${BASH_REMATCH[1]}"
    [[ -z "${!name+set}" ]] || continue
    eval "local $name=${BASH_REMATCH[2]}" || die "$gate: its constant $name cannot be evaluated"
  done < "$gate"
  while IFS= read -r line; do
    [[ "$line" =~ ^[[:space:]]*(FERROBRIDGE__[A-Z0-9_]+)=(.*)$ ]] || continue
    name="${BASH_REMATCH[1]}"
    value="${BASH_REMATCH[2]}"
    value="${value%\\}"
    value="${value%"${value##*[![:space:]]}"}"
    eval "value=$value" || die "$gate: the value of $name cannot be evaluated"
    printf '%s=%s\n' "$name" "$value"
    found=$((found + 1))
  done < <(serve_block < "$gate")
  [[ "$found" -gt 0 ]] || die "$gate: its serve() sets no FERROBRIDGE__ variable"
}

# serve ARM BINARY TREE: starts ARM's bridge in TREE with TREE's
# perf/ferrobridge.toml and the overrides TREE defines (arm_env), over TREE's
# mapping fixtures, and prints its process id. Each arm boots under its own
# tree's configuration contract, so a pull request that renames a key reaches
# only the head; a base that still cannot start ends the run with exit 2,
# quoting its log.
serve() {
  local arm="$1" binary="$2" tree="$3" dir="$root/$WORK/$1" config="$3/$CONFIG" overrides line fixtures
  local -a vars=()
  [[ -f "$config" ]] || die "$tree holds no $CONFIG"
  overrides="$(arm_env "$arm" "$tree")" || exit 2
  while IFS= read -r line; do
    vars+=("$line")
  done <<< "$overrides"
  mkdir -p "$dir/mappings"
  for fixtures in "${MAPPINGS[@]}"; do
    cp "$tree/$fixtures"/*.yml "$dir/mappings/"
  done
  (
    cd "$tree"
    if [[ -d "$tree/$DIRECTORY_MAPS" ]]; then
      export FERROBRIDGE__HL7V2__CONCEPT_MAPS="$tree/$DIRECTORY_MAPS"
    fi
    exec env FERROBRIDGE__USAGE_REPORT__ENABLED=false "${vars[@]}" \
      "$binary" --config "$config" serve > "$dir/server.log" 2>&1
  ) &
  echo "$!"
}

# terminology IMAGE: starts FerroTERM over HL7 Terminology, the guide and the
# value package, packed and unpacked as an operator loads it, whose table
# ConceptMaps the HL7 v2 face translates every table value through.
terminology() {
  local image="$1"
  local packed="$root/$WORK/hl7v2-values" tarball
  rm -rf "$packed"
  mkdir -p "$packed/unpacked"
  tarball="$(bash "$root/scripts/terminology/pack-values.sh" hl7v2-values "$packed/packed")"
  tar -xzf "$tarball" -C "$packed/unpacked"
  "$engine" run --quiet --detach --name "$TERMINOLOGY_NAME" --publish 127.0.0.1:18100:8080 \
    --volume "$root/$THO:/data/hl7.terminology:ro" \
    --volume "$root/$GUIDE_MAPS:/data/hl7.fhir.uv.v2mappings:ro" \
    --volume "$packed/unpacked/package:/data/hl7v2-values:ro" \
    --env 'FERROTERM__TERMINOLOGY__CODE_SYSTEMS=["/data/hl7.terminology","/data/hl7.fhir.uv.v2mappings","/data/hl7v2-values"]' \
    --env FERROTERM__USAGE_REPORT__ENABLED=false "$image" > /dev/null
}

# token CLIENT SCOPE: an access token of the stub issuer for CLIENT with
# SCOPE, by the client credentials grant (RFC 6749 §4.4).
token() {
  local client="$1" scope="$2"
  curl --fail --silent --data grant_type=client_credentials --data "client_id=$client" \
    --data client_secret=perf --data-urlencode "scope=$scope" "$ISSUER/token" | jq --exit-status --raw-output '.access_token'
}

# identity ISSUER_IMAGE PIX_IMAGE STATE_IMAGE: starts the stub issuer, the
# head arm's FerroPIX over its own PostgreSQL, and seeds the subjects the
# plan names through their Source over ITI-104 (PIXm 3.1.0 §2:3.104.4.1).
# FerroPIX joins the host network, since it reads a plain http issuer on
# loopback alone (RFC 8414 §2).
identity() {
  local issuer_image="$1" pix_image="$2" state_image="$3" files="$root/$PIX_FILES" subject bearer status
  local pix_db_password
  pix_db_password="$(openssl rand -hex 16)"
  # shellcheck disable=SC2016 # ${clientId} and ${scope} are the issuer's own template
  "$engine" run --quiet --detach --name "$ISSUER_NAME" --publish 127.0.0.1:18180:8080 \
    --env SERVER_PORT=8080 \
    --env 'JSON_CONFIG={"tokenCallbacks":[{"issuerId":"perf","requestMappings":[{"requestParam":"grant_type","match":"client_credentials","typeHeader":"at+jwt","claims":{"sub":"${clientId}","client_id":"${clientId}","aud":["'"$PIX"'/fhir","'"$(facade head)"'/fhir","'"$(facade base)"'/fhir","'"$(facade head-2)"'/fhir","'"$(facade base-2)"'/fhir"],"scope":"${scope}"}}]}]}' \
    "$issuer_image" > /dev/null
  "$engine" run --quiet --detach --name "$PIX_DB_NAME" --publish "127.0.0.1:$PIX_DB_PORT:5432" \
    --env "POSTGRES_PASSWORD=$pg_password" --volume "$root/$WORK/$DB_TLS:/tls:ro" --env "NAME=$PIX_DB_NAME" \
    --entrypoint /bin/sh "$state_image" -c "$DATABASE_TLS_START" > /dev/null
  wait_for "the identity source's PostgreSQL" 120 "$engine" exec "$PIX_DB_NAME" \
    pg_isready --host 127.0.0.1 --username postgres --dbname postgres
  # FerroPIX refuses a superuser, so it connects as a role that owns its
  # database alone.
  "$engine" exec "$PIX_DB_NAME" psql --quiet --username postgres --set ON_ERROR_STOP=1 \
    --command "CREATE ROLE ferropix LOGIN PASSWORD '$pix_db_password'" \
    --command "CREATE DATABASE ferropix OWNER ferropix" > /dev/null
  wait_for "the stub issuer" 120 curl --fail --silent "$ISSUER/.well-known/openid-configuration"
  rm -rf "$files"
  mkdir -p "$files"
  cp "$WORK/$DB_TLS/ca.pem" "$files/database-ca.pem"
  printf 'postgresql://ferropix:%s@127.0.0.1:%s/ferropix?sslmode=verify-full&sslrootcert=/run/ferropix/database-ca.pem' \
    "$pix_db_password" "$PIX_DB_PORT" > "$files/db-url"
  openssl rand -base64 32 | tr -d '\n' > "$files/data-key"
  printf perf > "$files/feed-secret"
  # The development profile admits the plain http loopback channel of the
  # head arm's PMIR feed receiver.
  cat > "$files/ferropix.toml" <<TOML
profile = "development"
public_base_url = "$PIX"

[dev]

[pmir]
enabled = true

[[pmir.feed.consumers]]
url = "$(facade head)/pmir/feed"

[pmir.feed.consumers.credentials.oauth]
issuer = "$ISSUER"
client_id = "$FEED_CLIENT"
client_secret_file = "/run/ferropix/feed-secret"
scope = "system/Patient.rs"

[[pmir.feed.consumers]]
url = "$(facade head-2)/pmir/feed"

[pmir.feed.consumers.credentials.oauth]
issuer = "$ISSUER"
client_id = "$FEED_CLIENT"
client_secret_file = "/run/ferropix/feed-secret"
scope = "system/Patient.rs"

[db]
url_file = "/run/ferropix/db-url"
data_key_file = "/run/ferropix/data-key"

[auth.issuer.perf]
issuer = "$ISSUER"

[[trust.issuer]]
issuer = "perf"
clients = ["$PIX_SOURCE"]

[[domain]]
system = "$SUBJECTS"
name = "Perf subjects"
kind = "local"
identifier_type = "PI"
source_client_id = "$PIX_SOURCE"
sensitive = false

[[domain]]
system = "$V2_SUBJECTS"
name = "Perf laboratory subjects"
kind = "local"
identifier_type = "MR"
source_client_id = "$PIX_SOURCE"
sensitive = false

[[pseudonym_domain]]
namespace = "$PSEUDONYMS"
name = "Perf pseudonyms"
consumer_client_id = "ferrobridge-perf"

[usage_report]
enabled = false
TOML
  chmod 0755 "$files"
  chmod 0644 "$files"/*
  "$engine" run --quiet --detach --name "$PIX_NAME" --network host \
    --volume "$files:/run/ferropix:ro" --env FERROPIX_CONFIG=/run/ferropix/ferropix.toml \
    --env FERROPIX__SERVER__LISTEN=127.0.0.1:18110 "$pix_image" > /dev/null
  local tries=0
  until curl --fail --silent "$PIX/health/readiness" > /dev/null 2>&1; do
    tries=$((tries + 1))
    [[ "$tries" -lt 180 ]] ||
      die "the identity source did not come up: $("$engine" logs --tail 20 "$PIX_NAME" 2>&1)"
    sleep 1
  done
  bearer="$(token "$PIX_SOURCE" system/Patient.cud)" || die "the stub issuer signed no Source token"
  for subject in "$SUBJECTS|synthetic-subject-perf-read" "$SUBJECTS|synthetic-subject-perf-write" \
    "$V2_SUBJECTS|synthetic-subject-perf-v2"; do
    status="$(jq --null-input --compact-output --arg system "${subject%|*}" --arg value "${subject##*|}" \
      '{resourceType: "Patient", identifier: [{system: $system, value: $value}],
        name: [{family: "Perf", given: [$value]}], birthDate: "1980-01-01", gender: "unknown"}' |
      curl --silent --output "$WORK/head/pix-feed.json" --write-out '%{http_code}' \
        --request PUT --header "authorization: Bearer $bearer" \
        --header 'content-type: application/fhir+json' --data-binary @- \
        "$PIX/fhir/Patient?identifier=$(jq --raw-input --raw-output '@uri' <<< "$subject")")"
    [[ "$status" = 200 || "$status" = 201 ]] ||
      die "the identity source answered $status to the feed of ${subject##*|}: $(head -c 400 "$WORK/head/pix-feed.json")"
  done
}

# pseudonymous TREE: whether TREE's bridge asks an identity source, its
# perf/ferrobridge.toml naming [identity_source].
pseudonymous() {
  local tree="$1"
  grep -q '^\[identity_source\]' "$tree/$CONFIG"
}

# cached TREE: whether TREE's bridge caches its identity source's answers,
# its perf/ferrobridge.toml naming [identity_source.cache].
cached() {
  local tree="$1"
  grep -q '^\[identity_source\.cache\]' "$tree/$CONFIG"
}

# iti83_asked: how many ITI-83 queries the arms' client sent, read from
# FerroPIX's request log on stdin.
iti83_asked() {
  # shellcheck disable=SC2016 # $ihe-pix is the route's own text
  { grep -F '"route":"/fhir/Patient/$ihe-pix"' || true; } | { grep -c -F '"caller":"ferrobridge-perf"' || true; }
}

# pseudonym VALUE: the head arm's pseudonym of the subject VALUE of the
# subjects' domain, asked over ITI-83 as the head's facade asks it (PIXm
# 3.1.0 §2:3.83.4.1.2), which the head's search names its subject by.
pseudonym() {
  local subject="$1"
  local bearer
  bearer="$(token ferrobridge-perf system/Patient.rs)" || die "the stub issuer signed no Consumer token"
  jq --null-input --compact-output --arg source "$SUBJECTS|$subject" --arg target "$PSEUDONYMS" \
    '{resourceType: "Parameters", parameter: [{name: "sourceIdentifier", valueString: $source},
      {name: "targetSystem", valueString: $target}]}' |
    curl --fail --silent --header "authorization: Bearer $bearer" \
      --header 'content-type: application/fhir+json' --data-binary @- "$PIX/fhir/Patient/\$ihe-pix" |
    jq --exit-status --raw-output --arg target "$PSEUDONYMS" \
      '.parameter[] | select(.name == "targetIdentifier") | .valueIdentifier | select(.system == $target) | .value'
}

start() {
  local cdr_image db_image broker_image terminology_image state_image issuer_image pix_image arm
  cdr_image="$(pin "FerroEHR CDR image")"
  state_image="$(pin "PostgreSQL image")"
  db_image="$(pin "FerroEHR CDR database image")"
  broker_image="$(pin "RabbitMQ image")"
  terminology_image="$(pin "FerroTERM terminology server image")"
  issuer_image="$(pin "Stub OpenID Provider image")"
  pix_image="$(pin "FerroPIX identity source image")"
  [[ -n "$cdr_image" && -n "$db_image" && -n "$broker_image" && -n "$terminology_image" && -n "$state_image" ]] ||
    die "docs/VERSIONS.md pins no FerroEHR CDR, CDR database, RabbitMQ, FerroTERM or PostgreSQL image"
  [[ -n "$issuer_image" && -n "$pix_image" ]] ||
    die "docs/VERSIONS.md pins no stub OpenID Provider or FerroPIX image"
  [[ -x target/release/ferrobridge ]] || die "target/release/ferrobridge is not built"
  [[ -x "$BASE_TREE/ferrobridge" ]] || die "$BASE_TREE/ferrobridge is not built: run gate.sh build first"
  rm -rf "$WORK"
  for arm in "${INSTANCES[@]}"; do
    mkdir -p "$WORK/$arm"
  done
  chmod 0700 "$WORK"
  tls
  pg_password="$(openssl rand -hex 16)"
  cdr_db_password="$(openssl rand -hex 16)"
  local databases=("$PIX_DB_NAME")
  for arm in "${INSTANCES[@]}"; do
    databases+=("ferrobridge-perf-$arm-db" "ferrobridge-perf-$arm-state")
  done
  database_tls "${databases[@]}"

  "$engine" network create "$NETWORK" > /dev/null
  "$engine" run --quiet --detach --name "$BROKER_NAME" --publish 127.0.0.1:15672:5672 \
    "$broker_image" > /dev/null
  terminology "$terminology_image"
  for arm in "${INSTANCES[@]}"; do
    cdr "$arm" "$db_image" "$cdr_image"
    state "$arm" "$state_image"
  done
  for arm in "${INSTANCES[@]}"; do
    wait_for "the $arm CDR" 120 curl --fail --silent "$(cdr_origin "$arm")/health/readiness"
    reader "$arm"
  done
  wait_for "RabbitMQ" 120 broker_up
  wait_for "FerroTERM" 300 curl --fail --silent "$TERMINOLOGY/health"
  templates head "$root"
  templates base "$root/$BASE_TREE/src"
  templates head-2 "$root"
  templates base-2 "$root/$BASE_TREE/src"
  identity "$issuer_image" "$pix_image" "$state_image"

  head_pid="$(serve head "$root/target/release/ferrobridge" "$root")"
  base_pid="$(serve base "$root/$BASE_TREE/ferrobridge" "$root/$BASE_TREE/src")"
  head_pid_2="$(serve head-2 "$root/target/release/ferrobridge" "$root")"
  base_pid_2="$(serve base-2 "$root/$BASE_TREE/ferrobridge" "$root/$BASE_TREE/src")"
  for arm in "${INSTANCES[@]}"; do
    wait_for "the $arm bridge" 120 curl --fail --silent "$(facade "$arm")/health/readiness" ||
      die "the $arm bridge did not come up: $(tail -n 20 "$WORK/$arm/server.log")"
    route "$arm"
  done
}

# route ARM: routes the PERFLAB laboratory system to an MLLP source in ARM's
# state store, as one operator write would, when ARM's bridge keeps its
# senders there; a tree that reads them from its file has no such table.
route() {
  local arm="$1" db="ferrobridge-perf-$1-state" document
  document='{"routes": [{"sending_application": "LAB", "sending_facility": "PERFLAB", "certificate_subject": "'"$SENDER_SUBJECT"'"}], "profiles": {"Observation": "http://example.org/fhir/StructureDefinition/ferrobridge-hl7v2-observation"}}'
  if [[ "$("$engine" exec "$db" psql --quiet --tuples-only --no-align --username postgres --dbname postgres \
    --command "SELECT to_regclass('inbound_source') IS NOT NULL")" != t ]]; then
    return 0
  fi
  "$engine" exec --interactive "$db" psql --quiet --username postgres --dbname postgres --set ON_ERROR_STOP=1 \
    --set document="$document" > /dev/null <<'SQL'
WITH source AS (
  INSERT INTO inbound_source (name, kind, enabled, version, document, updated_by)
  VALUES ('perflab', 'mllp', true, 1, :'document'::jsonb, 'perf-gate') RETURNING id
), version AS (
  INSERT INTO inbound_source_version (source_id, version, name, kind, enabled, document, committer)
  SELECT id, 1, 'perflab', 'mllp', true, :'document'::jsonb, 'perf-gate' FROM source
)
INSERT INTO inbound_route_mllp (sending_application, sending_facility, source_id, certificate_subject)
SELECT 'LAB', 'PERFLAB', id, :'document'::jsonb #>> '{routes,0,certificate_subject}' FROM source;
SELECT pg_notify('ferrobridge_sources', 'perf-gate');
SQL
  [[ "$("$engine" exec "$db" psql --quiet --tuples-only --no-align --username postgres --dbname postgres \
    --command "SELECT count(*) FROM inbound_route_mllp WHERE sending_application = 'LAB' AND sending_facility = 'PERFLAB'")" = 1 ]] ||
    die "the $arm state store holds no route of the PERFLAB sender"
}

# seed ARM: creates the Condition of the subject the read and the search
# keep to through ARM's facade, and prints its logical id.
seed() {
  local arm="$1" status
  status="$(condition synthetic-subject-perf-read | curl --silent --output "$WORK/$arm/seed.json" \
    --write-out '%{http_code}' --header 'content-type: application/fhir+json' \
    --header "authorization: Bearer $load_token" \
    --data-binary @- "$(facade "$arm")/fhir/Condition")"
  [[ "$status" = 201 ]] ||
    die "the $arm facade answered $status to the seed: $(head -c 400 "$WORK/$arm/seed.json")"
  jq --exit-status --raw-output '.id' "$WORK/$arm/seed.json"
}

# busy_loop: the planted poller must fail the head's idle phase on its
# transactions.
busy_loop() {
  local code=0 summary="$WORK/busy-loop.md" db=ferrobridge-perf-head-db
  "$engine" exec "$db" psql --quiet --username postgres --dbname ferroehr \
    --command 'CREATE TABLE IF NOT EXISTS public.perf_busy_loop (id integer)' > /dev/null
  yes "$POLL" | "$engine" exec --interactive --env PGAPPNAME=perf-busy-loop "$db" \
    psql --quiet --no-psqlrc --username postgres --dbname ferroehr > /dev/null 2>&1 &
  poller_pid=$!
  GITHUB_STEP_SUMMARY='' ferrohealth-perf run --plan "$BUSY_PLAN" --pid "$head_pid" \
    --base-url "$(facade head)" --database-url "$(admin_url head)" \
    --baseline "$WORK/no-baseline.toml" \
    --out-dir target/perf/busy-loop --summary "$summary" > /dev/null || code=$?
  kill "$poller_pid" 2> /dev/null || true
  poller_pid=""
  "$engine" exec "$db" psql --quiet --username postgres --dbname ferroehr --command \
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = 'perf-busy-loop'" > /dev/null
  local breaches
  breaches="$(awk '/^### Breaches/ { on = 1; next } /^### / { on = 0 } on' "$summary")"
  if [[ "$code" -eq 1 ]] && grep -qF 'idle.transactions_per_second' <<< "$breaches"; then
    echo "perf-gate: the planted poller fails the idle phase on its transactions"
    report_busy_loop "failed the gate, as it must" "$summary"
    return 0
  fi
  echo "perf-gate: the planted poller was not failed on idle transactions (exit $code)" >&2
  cat "$summary" >&2
  report_busy_loop "was NOT failed on idle transactions (exit $code)" "$summary"
  return 1
}

report_busy_loop() {
  local outcome="$1" summary="$2"
  [[ -n "${GITHUB_STEP_SUMMARY:-}" ]] || return 0
  {
    printf '## The planted idle busy-loop\n\nA poller of the head CDR database that never waits %s.\n\n' "$outcome"
    awk '/^### Breaches/ { on = 1 } /^### Checks/ { on = 0 } on' "$summary"
  } >> "$GITHUB_STEP_SUMMARY"
}

run() {
  [[ $# -eq 0 ]] || die "usage: gate.sh run"
  cd "$root"
  command -v ferrohealth-perf > /dev/null || die "ferrohealth-perf is not on PATH"
  trap cleanup EXIT
  start
  local head_id base_id head_id_2 base_id_2 body search head_search base_search code=0 arm load_token
  # An arm without [auth] ignores the token.
  load_token="$(token "$LOAD_CLIENT" "system/Condition.cruds system/Observation.cruds")" ||
    die "the stub issuer signed no load token"
  head_id="$(seed head)" || exit 2
  base_id="$(seed base)" || exit 2
  head_id_2="$(seed head-2)" || exit 2
  base_id_2="$(seed base-2)" || exit 2
  body="$(condition synthetic-subject-perf-write)"
  search="subject:identifier=$(jq --raw-input --raw-output '@uri' <<< "$SUBJECTS|synthetic-subject-perf-read")"
  # NOTE: R4 search.html §3.1.1.4.12; the head renders its subject as a pseudonym reference with no identifier, so its search names that reference.
  head_search="subject=Patient/$(pseudonym synthetic-subject-perf-read)" || exit 2
  base_search="$search"
  if pseudonymous "$root/$BASE_TREE/src"; then
    base_search="$head_search"
  fi
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    printf "The base is \`%s\`.\n\n" "$(< "$BASE_TREE/rev")" >> "$GITHUB_STEP_SUMMARY"
  fi
  if ! pseudonymous "$root/$BASE_TREE/src"; then
    [[ -z "${GITHUB_STEP_SUMMARY:-}" ]] ||
      printf 'The head arm asks a FerroPIX identity source over ITI-83 for every subject it resolves; this base, from before the facade needed one, does not, so a head-over-base rise in the facade groups includes that round trip.\n\n' >> "$GITHUB_STEP_SUMMARY"
    echo "perf-gate: the head arm asks FerroPIX over ITI-83 for every subject it resolves; a rise over this base, which has no identity source, includes that round trip"
  fi
  local asked
  asked="$("$engine" logs "$PIX_NAME" 2>&1 | iti83_asked)"
  ferrohealth-perf ab --plan "$PLAN" \
    --base-url "$(facade base)" --base-pid "$base_pid" \
    --base-mllp-address "127.0.0.1:$(port base mllp)" --base-database-url "$(admin_url base)" \
    --base-url "$(facade base-2)" --base-pid "$base_pid_2" \
    --base-mllp-address "127.0.0.1:$(port base-2 mllp)" --base-database-url "$(admin_url base-2)" \
    --base-var "1:READ_ID=$base_id" --base-var "2:READ_ID=$base_id_2" \
    --base-var "CREATE_BODY=$body" --base-var "SEARCH=$base_search" --base-var "TOKEN=$load_token" \
    --head-url "$(facade head)" --head-pid "$head_pid" \
    --head-mllp-address "127.0.0.1:$(port head mllp)" --head-database-url "$(admin_url head)" \
    --head-url "$(facade head-2)" --head-pid "$head_pid_2" \
    --head-mllp-address "127.0.0.1:$(port head-2 mllp)" --head-database-url "$(admin_url head-2)" \
    --head-var "1:READ_ID=$head_id" --head-var "2:READ_ID=$head_id_2" \
    --head-var "CREATE_BODY=$body" --head-var "SEARCH=$head_search" --head-var "TOKEN=$load_token" \
    --out-dir target/perf || code=$?
  asked=$(($("$engine" logs "$PIX_NAME" 2>&1 | iti83_asked) - asked))
  echo "perf-gate: the arms sent FerroPIX $asked ITI-83 queries while measured"
  [[ -z "${GITHUB_STEP_SUMMARY:-}" ]] ||
    printf 'The arms sent FerroPIX %s ITI-83 queries while measured.\n\n' "$asked" >> "$GITHUB_STEP_SUMMARY"
  if { ! pseudonymous "$root/$BASE_TREE/src" || cached "$root/$BASE_TREE/src"; } && [[ "$asked" -gt "$ITI83_CEILING" ]]; then
    echo "perf-gate: more than $ITI83_CEILING ITI-83 queries: the head arm's pseudonym cache did not serve" >&2
    [[ "$code" -ne 0 ]] || code=1
  fi
  busy_loop || { [[ "$code" -ne 0 ]] || code=1; }
  if [[ "$code" -ne 0 ]]; then
    for arm in "${INSTANCES[@]}"; do
      echo "perf-gate: the $arm bridge's log follows" >&2
      tail -n 50 "$WORK/$arm/server.log" >&2
    done
  fi
  exit "$code"
}

self_test() {
  local work n=0 failed=0
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand $work now
  trap "rm -r -- '$work'" EXIT
  check() {
    local label="$1" want="$2" got="$3"
    n=$((n + 1))
    if [[ "$want" != "$got" ]]; then
      echo "  FAIL: $label: expected [$want], got [$got]" >&2
      failed=1
    fi
  }
  # shellcheck disable=SC2016 # the backticks are the row's, never expanded
  printf '| Item | Pin | Repeated in |\n|---|---|---|\n| RabbitMQ image | `rabbitmq:1@sha256:00` | x |\n' > "$work/matrix.md"
  check "a pin is read without its backticks" "rabbitmq:1@sha256:00" "$(pin "RabbitMQ image" "$work/matrix.md")"
  check "a missing row reads empty" "" "$(pin "Nothing" "$work/matrix.md")"
  local item
  for item in "FerroEHR CDR image" "FerroEHR CDR database image" "RabbitMQ image" "FerroTERM terminology server image" "PostgreSQL image" "Stub OpenID Provider image" "FerroPIX identity source image"; do
    check "the $item is pinned by digest" 1 "$([[ "$(pin "$item")" == *@sha256:* ]] && echo 1 || echo 0)"
  done
  printf "path = \"/x/@READ_ID@/@A_1@\"\nbody = 'a@b.org @lower@ @READ_ID@'\n" > "$work/plan.toml"
  check "the placeholders are read once each" "$(printf 'A_1\nREAD_ID')" "$(placeholders "$work/plan.toml")"
  check "the committed plan holds the four placeholders the gate gives each arm" \
    "$(printf 'CREATE_BODY\nREAD_ID\nSEARCH\nTOKEN')" "$(placeholders "$root/$PLAN")"
  check "the seeded Condition names its subject and the profile" \
    "$PROFILE s-1" "$(condition s-1 | jq --raw-output '"\(.meta.profile[0]) \(.subject.identifier.value)"')"
  check "the seeded Condition carries no id" null "$(condition s-1 | jq --raw-output '.id')"
  mkdir -p "$work/pseudonymous/perf" "$work/plain/perf"
  printf '[identity_source]\npseudonym_domain = "urn:oid:2.999.9"\n' > "$work/pseudonymous/$CONFIG"
  printf '[facade]\nenabled = true\n' > "$work/plain/$CONFIG"
  check "a tree naming an identity source is pseudonymous" 1 "$(pseudonymous "$work/pseudonymous" && echo 1 || echo 0)"
  check "a tree naming none is not" 0 "$(pseudonymous "$work/plain" && echo 1 || echo 0)"
  check "this tree names one" 1 "$(pseudonymous "$root" && echo 1 || echo 0)"
  printf '[identity_source.cache]\nfeed_url = "x"\n' >> "$work/pseudonymous/$CONFIG"
  check "a tree naming a cache caches" 1 "$(cached "$work/pseudonymous" && echo 1 || echo 0)"
  check "a tree naming none does not" 0 "$(cached "$work/plain" && echo 1 || echo 0)"
  check "this tree caches" 1 "$(cached "$root" && echo 1 || echo 0)"
  # shellcheck disable=SC2016 # $ihe-pix is the route's own text
  check "only the arms' ITI-83 queries are counted" 2 "$(printf '%s\n' \
    '{"route":"/fhir/Patient/$ihe-pix","caller":"ferrobridge-perf"}' \
    '{"route":"/fhir/Patient/$ihe-pix","caller":"ferrobridge-perf-source"}' \
    '{"route":"/fhir/Patient","caller":"ferrobridge-perf"}' \
    '{"route":"/fhir/Patient/$ihe-pix","status":200,"caller":"ferrobridge-perf"}' | iti83_asked)"
  check "an empty log counts none" 0 "$(iti83_asked < /dev/null)"
  check "the arms listen apart" "18080 18081 12575 12576" \
    "$(port head facade) $(port base facade) $(port head mllp) $(port base mllp)"
  local kind ports=()
  for arm in "${INSTANCES[@]}"; do
    for kind in facade mllp cdr db state; do
      ports+=("$(port "$arm" "$kind")")
    done
  done
  check "each arm runs two instances" "head base head-2 base-2" "${INSTANCES[*]}"
  check "no two listeners of the instances share a port" 20 \
    "$(printf '%s\n' "${ports[@]}" 15452 15672 18100 18110 18180 | sort -u | grep -c -v -x -E '15452|15672|18100|18110|18180')"
  local file
  for file in "${TEMPLATES[@]}" "$CONDITION" perf/messages/oru-r01.hl7; do
    check "$file exists" 1 "$([[ -f "$root/$file" ]] && echo 1 || echo 0)"
  done
  check "the guide's table ConceptMaps are vendored" 1 \
    "$(compgen -G "$root/$GUIDE_MAPS/ConceptMap-table-*.json" > /dev/null && echo 1 || echo 0)"
  check "the value package holds table ConceptMaps" 1 \
    "$(compgen -G "$root/$VALUE_MAPS/ConceptMap-table-*.json" > /dev/null && echo 1 || echo 0)"
  for file in "${MAPPINGS[@]}"; do
    check "$file holds mapping files" 1 "$(compgen -G "$root/$file/*.yml" > /dev/null && echo 1 || echo 0)"
  done
  printf '[idle]\n# a note\nmax = 1.0\n\n[load]\nrate = 2.0\n' > "$work/plan.toml"
  check "the idle table is read alone" "$(printf '# a note\nmax = 1.0')" "$(idle_table "$work/plan.toml")"
  check "the gate and the busy-loop plan hold the same idle limits" \
    "$(idle_table "$root/$PLAN")" "$(idle_table "$root/$BUSY_PLAN")"
  [[ -n "$(idle_table "$root/$PLAN")" ]] || {
    echo "  FAIL: $PLAN holds no [idle] table" >&2
    failed=1
  }
  local old="$work/old" layout="$work/layout"
  mkdir -p "$old/scripts/perf" "$layout/perf" "$layout/scripts/perf"
  # A tree from before perf/arm.env, its gate naming the CDR on the old key.
  cat > "$old/$GATE" <<'GATE'
readonly WORK=elsewhere
readonly OLD_ONLY=fixtures/old
readonly OLD_LIST=(a b)
serve() {
  local arm="$1" binary="$2" tree="$3" dir="$root/$WORK/$1" config="$root/$CONFIG" fixtures
  (
    if [[ -d "$tree/$DIRECTORY_MAPS" ]]; then
      export FERROBRIDGE__HL7V2__CONCEPT_MAPS="$tree/$DIRECTORY_MAPS"
    fi
    FERROBRIDGE__USAGE_REPORT__ENABLED=false \
      FERROBRIDGE__SERVER__LISTEN="127.0.0.1:$(port "$arm" facade)" \
      FERROBRIDGE__CDR__BASE_URL="$(cdr_origin "$arm")/ferroehr/rest/openehr/v1" \
      FERROBRIDGE__FACADE__IDENTITY_STORE="$dir/identity.redb" \
      FERROBRIDGE__EVENTS__EXCHANGE="ferrobridge.perf.$arm" \
      FERROBRIDGE__HL7V2__CONCEPT_MAPS="$tree/$OLD_ONLY" \
      FERROBRIDGE__TERMINOLOGY__BASE_URL="$TERMINOLOGY/r4" \
      exec "$binary" --config "$config" serve > "$dir/server.log" 2>&1
  ) &
}
other() {
  FERROBRIDGE__NOT__SERVE=1
}
GATE
  check "an older tree's overrides are derived from its own gate, on its own keys" \
    "$(printf '%s\n' FERROBRIDGE__USAGE_REPORT__ENABLED=false FERROBRIDGE__SERVER__LISTEN=127.0.0.1:18081 \
      FERROBRIDGE__CDR__BASE_URL=http://127.0.0.1:18091/ferroehr/rest/openehr/v1 \
      "FERROBRIDGE__FACADE__IDENTITY_STORE=$root/$WORK/base/identity.redb" \
      FERROBRIDGE__EVENTS__EXCHANGE=ferrobridge.perf.base "FERROBRIDGE__HL7V2__CONCEPT_MAPS=$old/fixtures/old" \
      "FERROBRIDGE__TERMINOLOGY__BASE_URL=$TERMINOLOGY/r4")" \
    "$(arm_env base "$old")"
  printf '# a note\n\nFERROBRIDGE__CDR__ENDPOINT__URL=@CDR@/v1\nFERROBRIDGE__X__LISTEN=127.0.0.1:@MLLP_PORT@\nFERROBRIDGE__Y__DIR=@DIR@/a @TLS@ @FACADE@ @FACADE_PORT@ @ARM@ @TERMINOLOGY@\nFERROBRIDGE__STATE__URL=@STATE@\n' \
    > "$layout/$ARM_ENV"
  printf 'FERROBRIDGE__NOT__USED=1\n' > "$layout/$GATE"
  check "a tree's perf/arm.env is filled for the arm, before its gate" \
    "$(printf '%s\n' FERROBRIDGE__CDR__ENDPOINT__URL=http://127.0.0.1:18090/v1 FERROBRIDGE__X__LISTEN=127.0.0.1:12575 \
      "FERROBRIDGE__Y__DIR=$root/$WORK/head/a $root/$WORK/tls http://127.0.0.1:18080 18080 head $TERMINOLOGY" \
      "FERROBRIDGE__STATE__URL=postgresql://postgres:self-test@127.0.0.1:15442/postgres?sslmode=verify-full&sslrootcert=$root/$WORK/$DB_TLS/ca.pem")" \
    "$(pg_password=self-test arm_env head "$layout")"
  printf 'FERROBRIDGE__CDR__URL=@NOPE@\n' > "$layout/$ARM_ENV"
  check "an unknown placeholder is refused" 2 "$( (arm_env head "$layout") > /dev/null 2>&1; echo $?)"
  printf 'cdr.url=x\n' > "$layout/$ARM_ENV"
  check "a line that sets no FERROBRIDGE__ variable is refused" 2 "$( (arm_env head "$layout") > /dev/null 2>&1; echo $?)"
  check "a tree with neither file is refused" 2 "$( (arm_env head "$work/matrix.md.d") > /dev/null 2>&1; echo $?)"
  printf 'serve() {\n  true\n}\n' > "$old/$GATE"
  check "an older gate whose serve() sets nothing is refused" 2 "$( (arm_env head "$old") > /dev/null 2>&1; echo $?)"
  local committed
  committed="$(arm_env head "$root")"
  check "the committed perf/arm.env fills every placeholder" 0 "$(grep -cE '@[A-Z][A-Z0-9_]*@' <<< "$committed" || true)"
  check "the committed perf/arm.env switches the usage report off" 1 \
    "$(grep -cx 'FERROBRIDGE__USAGE_REPORT__ENABLED=false' <<< "$committed" || true)"
  local repo="$work/repo" saved_root="$root"
  # Every tag of the cases below is published unless a case says otherwise.
  local PERF_PUBLISHED=$'v0.0.1\nv0.1.0\nv0.2.0\nv0.3.0'
  git init --quiet "$repo"
  commit() {
    local message="$1"
    git -C "$repo" -c user.name=t -c user.email=t@t -c commit.gpgsign=false -c tag.gpgsign=false commit --quiet --allow-empty -m "$message"
  }
  mkdir -p "$repo/perf"
  printf 'FERROBRIDGE__A=1\n' > "$repo/$ARM_ENV"
  git -C "$repo" add "$ARM_ENV"
  commit one
  commit two
  git -C "$repo" -c tag.gpgsign=false tag v0.0.1
  commit three
  git -C "$repo" branch side
  commit four
  git -C "$repo" checkout --quiet side
  commit side-only
  git -C "$repo" checkout --quiet -
  root="$repo"
  check "with no BASE the base is the newest tag before HEAD" \
    "$(git -C "$repo" rev-parse v0.0.1)" "$(base_rev "" 2> /dev/null)"
  check "a BASE names its merge base with HEAD" \
    "$(git -C "$repo" rev-parse HEAD~1)" "$(base_rev side 2> /dev/null)"
  check "an all-zero BASE takes the previous release" \
    "$(git -C "$repo" rev-parse v0.0.1)" "$(base_rev 0000000000000000000000000000000000000000 2> /dev/null)"
  check "with no tag before it the base is the first parent" \
    "$(git -C "$repo" rev-parse v0.0.1~1)" "$(base_rev "" v0.0.1 2> /dev/null)"
  git -C "$repo" -c tag.gpgsign=false tag v0.0.2 HEAD~1
  check "a tag with no published release gives way to the previous published one (#2346)" \
    "$(git -C "$repo" rev-parse v0.0.1)" "$(base_rev "" 2> /dev/null)"
  check "and the reason names the tag it skipped" \
    "the previous published release v0.0.1, since v0.0.2 never published a GitHub release" \
    "$(base_rev "" 2>&1 > /dev/null)"
  check "with no published tag before it the base is the first parent" \
    "$(git -C "$repo" rev-parse HEAD~1)" "$(PERF_PUBLISHED="" base_rev "" 2> /dev/null)"
  git -C "$repo" tag -d v0.0.2 > /dev/null
  local release="$work/release"
  git init --quiet "$release"
  rcommit() {
    local message="$1"
    git -C "$release" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit --quiet --allow-empty -m "$message"
  }
  rcommit before-gate
  git -C "$release" -c tag.gpgsign=false tag v0.1.0
  rcommit still-before
  root="$release"
  check "a release with no contract after it either leaves no base" 1 "$( (base_rev "") > /dev/null 2>&1; echo $?)"
  mkdir -p "$release/scripts/perf"
  printf 'start() {\n  FERROBRIDGE__A=1 bridge\n}\n' > "$release/$GATE"
  git -C "$release" add "$GATE"
  rcommit one-arm-gate
  printf 'serve() {\n  FERROBRIDGE__A=1 \\\n    exec bridge\n}\n' > "$release/$GATE"
  git -C "$release" add "$GATE"
  rcommit gate
  rcommit after-gate
  rcommit release-commit
  check "a previous release without the gate contract gives way to the oldest commit after it with one" \
    "$(git -C "$release" rev-parse HEAD~2)" "$(base_rev "" 2> /dev/null)"
  check "the base says why it is not the previous release" \
    "the oldest commit after v0.1.0 that carries the gate contract, since v0.1.0 carries neither $ARM_ENV nor a $GATE whose serve() sets the arm's overrides" \
    "$(base_rev "" 2>&1 > /dev/null)"
  check "a previous release with the contract is the base, and says so" "the previous release v0.0.1" \
    "$(root="$repo" base_rev "" 2>&1 > /dev/null)"
  # A head that asks an identity source, over a previous release that asks
  # none (#2312).
  local ids="$work/identity"
  git init --quiet "$ids"
  icommit() { git -C "$ids" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit --quiet --allow-empty -m "$1"; }
  mkdir -p "$ids/perf"
  printf 'FERROBRIDGE__A=1\n' > "$ids/$ARM_ENV"
  printf '[facade]\nenabled = true\n' > "$ids/$CONFIG"
  git -C "$ids" add perf
  icommit plain-release
  git -C "$ids" -c tag.gpgsign=false tag v0.2.0
  icommit plain-after
  root="$ids"
  icommit head-introduces
  printf '[facade]\nenabled = true\n\n[identity_source]\npseudonym_domain = "urn:oid:2.999.9"\n' > "$ids/$CONFIG"
  git -C "$ids" add perf
  icommit head-introduces-identity
  check "a head that introduces the identity source keeps the previous release as its base" \
    "$(git -C "$ids" rev-parse v0.2.0)" "$(base_rev "" 2> /dev/null)"
  check "and says its figures carry the round trip, judged in full" \
    "the previous release v0.2.0, which asks no identity source while the head asks one over ITI-83 for every subject it resolves, so the head's facade figures carry that round trip and the gate judges them with it" \
    "$(base_rev "" 2>&1 > /dev/null)"
  icommit after-identity
  icommit release-commit
  check "a previous release with no identity source gives way to the oldest commit after it with one" \
    "$(git -C "$ids" rev-parse HEAD~2)" "$(base_rev "" 2> /dev/null)"
  check "and the reason names what the measurement leaves out" \
    "the oldest commit after $(git -C "$ids" rev-parse v0.2.0) whose $CONFIG names [identity_source], since the previous release v0.2.0 asks no identity source and the head asks one over ITI-83 for every subject it resolves; both arms now make that round trip, and the commits from $(git -C "$ids" rev-parse v0.2.0) up to this one are left out of the measurement" \
    "$(base_rev "" 2>&1 > /dev/null)"
  check "an explicit BASE is measured as given" \
    "$(git -C "$ids" rev-parse v0.2.0)" "$(base_rev v0.2.0 2> /dev/null)"
  git -C "$ids" -c tag.gpgsign=false tag v0.3.0 HEAD~1
  check "a previous release that asks one is the base" \
    "$(git -C "$ids" rev-parse v0.3.0)" "$(base_rev "" 2> /dev/null)"
  root="$repo"
  printf 'a\n' > "$repo/kept"
  printf 'b\n' > "$repo/changed"
  printf 'c\n' > "$repo/gone"
  git -C "$repo" add kept changed gone
  commit files
  local from tree="$work/tree"
  from="$(git -C "$repo" rev-parse HEAD)"
  mkdir -p "$tree"
  git -C "$repo" archive "$from" | tar -x -C "$tree"
  touch -t 200001010000 "$tree/kept" "$tree/changed"
  printf 'B\n' > "$repo/changed"
  git -C "$repo" rm --quiet gone
  commit edit
  mkdir -p "$repo/new"
  printf 'n\n' > "$repo/new/file"
  printf 'u\n' > "$repo/kept"
  git -C "$repo" checkout --quiet -- kept
  to_checkout "$from" "$tree"
  check "a changed file takes the checkout's content" B "$(cat "$tree/changed")"
  check "a changed file is newer than the extract" 1 "$([[ "$tree/changed" -nt "$tree/kept" ]] && echo 1 || echo 0)"
  check "an unchanged file keeps its time" 200001010000 "$(date -r "$tree/kept" +%Y%m%d%H%M 2> /dev/null || stat -c %y "$tree/kept")"
  check "a file the checkout removed is removed" 0 "$([[ -e "$tree/gone" ]] && echo 1 || echo 0)"
  check "an untracked file is copied" n "$(cat "$tree/new/file")"
  mkdir -p "$repo/target/release" "$repo/$BASE_TREE" "$work/bin"
  printf '#!/bin/sh\necho head\n' > "$repo/target/release/ferrobridge"
  printf '#!/bin/sh\necho base\n' > "$repo/$BASE_TREE/ferrobridge"
  printf '#!/bin/sh\necho perf\n' > "$work/bin/ferrohealth-perf"
  chmod 0755 "$repo/target/release/ferrobridge" "$repo/$BASE_TREE/ferrobridge" "$work/bin/ferrohealth-perf"
  printf '%s\n' "$from" > "$repo/$BASE_TREE/rev"
  printf 'the test base\n' > "$repo/$BASE_TREE/why"
  check "the base is packed" 0 "$( (PATH="$work/bin:$PATH" pack base "$work/base.tar") > /dev/null 2>&1; echo $?)"
  check "the head is packed" 0 "$( (pack head "$work/head.tar") > /dev/null 2>&1; echo $?)"
  rm -rf "$repo/target"
  check "the head alone does not unpack" 2 "$( (unpack "$work/head.tar") > /dev/null 2>&1; echo $?)"
  rm -rf "$repo/target"
  check "the base alone does not unpack" 2 "$( (unpack "$work/base.tar") > /dev/null 2>&1; echo $?)"
  rm -rf "$repo/target"
  check "the packed arms unpack" 0 "$( (unpack "$work/base.tar" "$work/head.tar") > /dev/null 2>&1; echo $?)"
  check "the head unpacks runnable" head "$("$repo/target/release/ferrobridge")"
  check "the base unpacks runnable" base "$("$repo/$BASE_TREE/ferrobridge")"
  check "ferrohealth-perf unpacks runnable" perf "$("$repo/$TOOLS/ferrohealth-perf")"
  check "the base's tree is extracted from its commit" b "$(cat "$repo/$BASE_TREE/src/changed" 2> /dev/null)"
  check "the base's tree holds what its commit removed later" c "$(cat "$repo/$BASE_TREE/src/gone" 2> /dev/null)"
  printf '%s\n' 0123456789012345678901234567890123456789 > "$repo/$BASE_TREE/rev"
  (cd "$repo" && tar -cf "$work/stranger.tar" "$BASE_TREE/ferrobridge" "$BASE_TREE/rev" "$TOOLS/ferrohealth-perf")
  check "a base outside the history is refused" 2 "$( (unpack "$work/stranger.tar" "$work/head.tar") > /dev/null 2>&1; echo $?)"
  root="$saved_root"
  [[ "$failed" -eq 0 ]] || exit 1
  echo "perf-gate: self-test OK ($n checks)."
}

case "${1:-}" in
  build)
    shift
    build "$@"
    ;;
  build-base)
    shift
    build_base "$@"
    ;;
  build-head)
    shift
    [[ $# -eq 0 ]] || die "usage: gate.sh build-head"
    build_head
    ;;
  run)
    shift
    run "$@"
    ;;
  pack)
    shift
    pack "$@"
    ;;
  unpack)
    shift
    unpack "$@"
    ;;
  --self-test) self_test ;;
  *) die "usage: gate.sh build [BASE] | build-base [BASE] | build-head | pack base|head FILE | unpack FILE... | run | --self-test" ;;
esac
