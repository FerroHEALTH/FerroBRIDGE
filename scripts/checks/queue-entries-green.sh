#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/checks/queue-entries-green.sh: a merge group passes only when every
# pull request in it has a green `conclusion` on its own head commit.
#
# WHY THIS EXISTS: the merge group runs the light set of lanes (the
# merge-queue-light ruling of 2026-11-25), and leans on the pull request's
# own run for the rest. A pull request can enter the queue before that run
# has finished (FerroHEALTH/FerroEHR#7938, #2918), so the queue would pass a
# tree whose e2e, conformance and full suites never ran. This check closes
# that gap: it finds each pull request of the group, reads the check runs of
# its head commit and fails unless the latest `conclusion` run of GitHub
# Actions on that exact commit completed with success. A run still in
# progress is waited for, up to a bound; a failed or missing one fails.
#
# The pull requests of a group are the one its head ref names
# (gh-readonly-queue/<branch>/pr-<n>-<sha>) and every one whose squash
# commit, subject ending in "(#<n>)", lies between the base branch and the
# group head.
#
# Official docs (durable references):
#   Merge queue ......... https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue
#   merge_group event ... https://docs.github.com/en/webhooks/webhook-events-and-payloads#merge_group
#   Check runs .......... https://docs.github.com/en/rest/checks/runs#list-check-runs-for-a-git-reference
#   Compare commits ..... https://docs.github.com/en/rest/commits/commits#compare-two-commits
#
# Policy: no specification governs it: our own design.
#
# Usage:
#   scripts/checks/queue-entries-green.sh --repo <owner/name> --base <branch>
#       --head-ref <ref> --head-sha <sha>
#       Checks the merge group whose head ref and head commit are given.
#       Exits 0 when every pull request of the group has a green
#       `conclusion`, 1 when one has a failed or missing one or is still
#       running after QUEUE_GREEN_WAIT_SECONDS (default 1800), polled every
#       QUEUE_GREEN_POLL_SECONDS (default 60).
#   scripts/checks/queue-entries-green.sh --self-test
#       Drives the check against a stub gh: a green group, a red entry, an
#       entry with no run, a run that turns green while waited for, one that
#       stays pending past the bound, and a group whose head ref names no
#       pull request.
#   Any other argument prints this usage and exits 2 before any gh call.

set -euo pipefail

usage() {
  sed -n '30,44p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

# The verdict of the latest `conclusion` run on one commit: success,
# pending, missing or the failed conclusion's own name. `conclusion` starts
# only when every job it needs has ended, so a commit with no such run yet
# but another Actions run still going is pending.
# shellcheck disable=SC2016 # $runs and $last are jq bindings
verdict() {
  local repo=$1 sha=$2
  gh api "repos/$repo/commits/$sha/check-runs?per_page=100" --jq '
    [.check_runs[] | select(.app.slug == "github-actions")] as $runs
    | ($runs | map(select(.name == "conclusion")) | sort_by(.started_at) | last) as $last
    | if $last != null then
        (if $last.status != "completed" then "pending" else $last.conclusion end)
      elif any($runs[]; .status != "completed") then "pending"
      else "missing" end'
}

check() {
  local repo="" base="" head_ref="" head_sha=""
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --repo) repo=${2:-}; shift 2 ;;
      --base) base=${2:-}; shift 2 ;;
      --head-ref) head_ref=${2:-}; shift 2 ;;
      --head-sha) head_sha=${2:-}; shift 2 ;;
      *) usage ;;
    esac
  done
  if [[ -z "$repo" || -z "$base" || -z "$head_ref" || -z "$head_sha" ]]; then
    usage
  fi
  local wait_seconds=${QUEUE_GREEN_WAIT_SECONDS:-1800}
  local poll_seconds=${QUEUE_GREEN_POLL_SECONDS:-60}

  local numbers own
  own="$(sed -n 's#^\(refs/heads/\)\{0,1\}gh-readonly-queue/.*/pr-\([0-9][0-9]*\)-[0-9a-f]*$#\2#p' <<<"$head_ref")"
  if [[ -z "$own" ]]; then
    echo "queue-entries-green: the head ref '$head_ref' names no pull request." >&2
    return 1
  fi
  numbers="$(
    {
      echo "$own"
      gh api "repos/$repo/compare/$base...$head_sha" --jq '.commits[].commit.message | split("\n")[0]' |
        sed -n 's/.*(#\([0-9][0-9]*\))$/\1/p'
    } | sort -un
  )"

  local status=0 number sha state waited
  for number in $numbers; do
    sha="$(gh api "repos/$repo/pulls/$number" --jq '.head.sha')"
    waited=0
    state="$(verdict "$repo" "$sha")"
    while [[ "$state" == pending && "$waited" -lt "$wait_seconds" ]]; do
      echo "queue-entries-green: #$number: conclusion still running on $sha, waiting."
      sleep "$poll_seconds"
      waited=$((waited + poll_seconds))
      if [[ "$poll_seconds" -eq 0 ]]; then waited=$((waited + 1)); fi
      state="$(verdict "$repo" "$sha")"
    done
    case "$state" in
      success) echo "queue-entries-green: #$number: conclusion passed on $sha." ;;
      pending)
        echo "queue-entries-green: #$number: conclusion still running on $sha after ${wait_seconds}s." >&2
        status=1
        ;;
      missing)
        echo "queue-entries-green: #$number: no conclusion run on its head $sha." >&2
        status=1
        ;;
      *)
        echo "queue-entries-green: #$number: conclusion is $state on its head $sha." >&2
        status=1
        ;;
    esac
  done
  return "$status"
}

self_test() {
  local work stub calls
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' RETURN
  stub="$work/bin"
  calls="$work/calls"
  mkdir -p "$stub"
  cat > "$stub/gh" <<'STUB'
#!/usr/bin/env bash
# The gh a self-test run of queue-entries-green.sh speaks to. It writes every
# call where the test reads it and answers from the environment: the group's
# commit subjects, and per head commit a list of states, one per read.
set -euo pipefail
printf '%s\n' "$*" >> "$GH_STUB_CALLS"
args="$*"
case "$args" in
  "api repos/Example-Org/Example/compare/main...feedface "*)
    printf '%s\n' "$GH_STUB_SUBJECTS"
    ;;
  "api repos/Example-Org/Example/pulls/"*)
    n="${args#api repos/Example-Org/Example/pulls/}"
    n="${n%% *}"
    echo "sha$n"
    ;;
  "api repos/Example-Org/Example/commits/"*)
    sha="${args#api repos/Example-Org/Example/commits/}"
    sha="${sha%%/*}"
    count_file="$GH_STUB_DIR/reads-$sha"
    reads=$(( $(cat "$count_file" 2>/dev/null || echo 0) + 1 ))
    echo "$reads" > "$count_file"
    var="GH_STUB_STATE_$sha"
    read -ra states <<<"${!var:-missing}"
    index=$(( reads <= ${#states[@]} ? reads - 1 : ${#states[@]} - 1 ))
    echo "${states[$index]}"
    ;;
  *)
    echo "stub: an unexpected call: $args" >&2
    exit 90
    ;;
esac
STUB
  chmod 0755 "$stub/gh"

  # run NAME CODE SUBJECTS HEAD_REF [VAR=VALUE…]: the check through the stub.
  run() {
    local name=$1 code=$2 subjects=$3 head_ref=$4 rc=0
    shift 4
    : > "$calls"
    rm -f "$work"/reads-*
    env PATH="$stub:$PATH" GH_STUB_CALLS="$calls" GH_STUB_DIR="$work" \
      GH_STUB_SUBJECTS="$subjects" QUEUE_GREEN_POLL_SECONDS=0 QUEUE_GREEN_WAIT_SECONDS=3 "$@" \
      bash "$0" --repo Example-Org/Example --base main --head-ref "$head_ref" --head-sha feedface \
      > "$work/out" 2> "$work/err" || rc=$?
    if [[ "$rc" -ne "$code" ]]; then
      echo "queue-entries-green: self-test failed: $name exited $rc, wanted $code." >&2
      cat "$work/out" "$work/err" "$calls" >&2
      exit 1
    fi
  }
  said() {
    local label=$1 file=$2 text=$3
    if ! grep -qF -- "$text" "$file"; then
      echo "queue-entries-green: self-test failed: $label did not say '$text'." >&2
      cat "$work/out" "$work/err" "$calls" >&2
      exit 1
    fi
  }

  local ref=refs/heads/gh-readonly-queue/main/pr-12-0123abcd
  local two=$'feat: the entry ahead (#11)\nfix: this entry (#12)'

  run "a green group" 0 "$two" "$ref" GH_STUB_STATE_sha11=success GH_STUB_STATE_sha12=success
  said "a green group" "$work/out" "#11: conclusion passed on sha11"
  said "a green group" "$work/out" "#12: conclusion passed on sha12"

  run "a red entry ahead" 1 "$two" "$ref" GH_STUB_STATE_sha11=failure GH_STUB_STATE_sha12=success
  said "a red entry ahead" "$work/err" "#11: conclusion is failure on its head sha11"

  run "an entry with no run" 1 "fix: this entry (#12)" "$ref"
  said "an entry with no run" "$work/err" "#12: no conclusion run on its head sha12"

  run "a run that turns green" 0 "fix: this entry (#12)" "$ref" "GH_STUB_STATE_sha12=pending pending success"
  said "a run that turns green" "$work/out" "#12: conclusion still running on sha12, waiting."
  said "a run that turns green" "$work/out" "#12: conclusion passed on sha12"

  run "a run past the bound" 1 "fix: this entry (#12)" "$ref" GH_STUB_STATE_sha12=pending
  said "a run past the bound" "$work/err" "#12: conclusion still running on sha12 after 3s"

  run "the head ref only" 0 "chore: a commit with no number" "$ref" GH_STUB_STATE_sha12=success
  said "the head ref only" "$work/out" "#12: conclusion passed on sha12"

  run "a head ref with no pull request" 1 "" refs/heads/main
  said "a head ref with no pull request" "$work/err" "names no pull request"

  local rc=0
  PATH="$stub:$PATH" GH_STUB_CALLS="$calls" bash "$0" --bogus > /dev/null 2>&1 || rc=$?
  if [[ "$rc" -ne 2 ]]; then
    echo "queue-entries-green: self-test failed: an unknown argument exited $rc, wanted 2." >&2
    exit 1
  fi

  echo "queue-entries-green: self-test OK."
}

case "${1:-}" in
  --self-test) self_test ;;
  --repo) check "$@" ;;
  *) usage ;;
esac
