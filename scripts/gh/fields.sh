#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/gh/fields.sh: the issue type, the Priority and the Effort field, by
# issue number.
#
# WHY THIS EXISTS: since 2026-10-08 the type of an issue (Bug, Feature, Task)
# is GitHub's native issue type, its priority (Urgent, High, Medium, Low) is
# the organisation's Priority issue field and its effort (High, Medium, Low)
# the organisation's Effort issue field. None of the three has a `gh issue`
# subcommand: all are set through GraphQL mutations that take node ids for
# the issue, the type, the field and the option. This wrapper resolves every
# id from a name, so a call reads as the intent and fails loud on a typo.
#
# Official docs (durable references):
#   Issue types ......... https://docs.github.com/en/issues/tracking-your-work-with-issues/configuring-issues/managing-issue-types-in-an-organization
#   Issue fields ........ https://docs.github.com/en/issues/tracking-your-work-with-issues/configuring-issues/managing-issue-fields-in-an-organization
#   GraphQL mutations ... https://docs.github.com/en/graphql/reference/mutations
#                         (updateIssueIssueType, setIssueFieldValue)
#
# Policy: no specification governs it: our own design.
#
# Usage:
#   scripts/gh/fields.sh type     <n> <bug|feature|task>
#   scripts/gh/fields.sh priority <n> <urgent|high|medium|low>
#   scripts/gh/fields.sh effort   <n> <high|medium|low>
#   scripts/gh/fields.sh show     <n>
#   scripts/gh/fields.sh new <bug|feature|task> <urgent|high|medium|low> <high|medium|low> <gh issue create args...>
#       Creates the issue with `gh issue create` (pass --title, --body,
#       --milestone, --label as usual) and sets type, priority and effort on
#       it; prints the URL. A token that may not read the organisation's
#       issue types files the issue with its labels alone and says so on
#       stderr, so a scheduled lane reports its finding either way. A step
#       that fails after the issue is filed names the issue and the
#       commands that finish it.
#   Every gh call is asked again while it fails or answers no JSON, up to
#   FIELDS_ATTEMPTS times (default 4), the wait doubling from
#   FIELDS_BACKOFF seconds (default 1). `gh issue create` is asked once.
#   scripts/gh/fields.sh --self-test
#       Drives `new` against a stub gh, with the organisation answering,
#       with the empty answer a workflow token gets, with a failure that
#       recovers and with ones that do not, and proves that every usage
#       error touches nothing.
#   No argument, an unknown command or a wrong operand count, --help
#   included, prints this usage and exits 2 before any gh call.

# shellcheck disable=SC2016 # every $o/$n/$i/$t/$f in a query is a GraphQL variable, and $w/$f/$fl in a jq filter is a jq binding
set -euo pipefail

die() {
  echo "gh-fields: $*" >&2
  exit 1
}

usage() {
  sed -n '/^# Usage:/,/^$/p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

# The self-test stands before the preflight below, because it answers every
# gh call from a stub on PATH and the real `gh repo view` refuses a runner
# that holds no token for this repository.
self_test() {
  command -v jq >/dev/null 2>&1 || die "jq is not installed"
  local work stub created calls flaky types fields create failures mutation
  work="$(mktemp -d)"
  stub="$work/bin"
  created="$work/created"
  calls="$work/calls"
  flaky="$work/flaky"
  mkdir -p "$stub"
  cat > "$stub/gh" <<'STUB'
#!/usr/bin/env bash
# The gh a self-test run of scripts/gh/fields.sh speaks to. It writes every
# call where the test reads it, reads the answer to give from the environment,
# applies a --jq filter when one is passed, and writes what `issue create`
# received where the test reads it.
set -euo pipefail
printf '%s\n' "$*" >> "$GH_STUB_CALLS"
# The first GH_STUB_FLAKY_LEFT GraphQL calls fail as GitHub does under load,
# by turns a 502 and an HTML page in place of JSON.
if [[ "${1:-} ${2:-}" = "api graphql" ]]; then
  left="$(cat "$GH_STUB_FLAKY_LEFT")"
  if (( left > 0 )); then
    printf '%s\n' "$((left - 1))" > "$GH_STUB_FLAKY_LEFT"
    if (( left % 2 )); then
      echo "HTTP 502: Bad Gateway" >&2
      exit 1
    fi
    printf '%s\n' '<html>Bad Gateway</html>'
    exit 0
  fi
fi
filter=""
previous=""
for argument in "$@"; do
  if [[ "$previous" = "--jq" ]]; then
    filter="$argument"
  fi
  previous="$argument"
done
emit() {
  if [[ -n "$filter" ]]; then
    printf '%s' "$1" | jq -r "$filter"
  else
    printf '%s\n' "$1"
  fi
  # gh prints an answer that carries errors, says them on stderr and exits 1.
  if printf '%s' "$1" | jq -e 'has("errors")' >/dev/null; then
    echo "gh: $(printf '%s' "$1" | jq -r '.errors[0].message')" >&2
    exit 1
  fi
}
case "${1:-} ${2:-}" in
  "repo view")
    emit '{"nameWithOwner":"Example-Org/Example"}'
    ;;
  "api graphql")
    case "$*" in
      *updateIssueIssueType*)
        if [[ "${GH_STUB_MUTATION:-ok}" != "ok" ]]; then
          printf '%s\n' '<html>Bad Gateway</html>'
          exit 0
        fi
        emit '{"data":{"updateIssueIssueType":{"issue":{"issueType":{"name":"Bug"}}}}}'
        ;;
      *setIssueFieldValue*)
        emit '{"data":{"setIssueFieldValue":{"issue":{"issueFieldValues":{"nodes":[{"field":{"name":"Priority"},"value":"High"},{"field":{"name":"Effort"},"value":"Low"}]}}}}}'
        ;;
      *issueFields*)
        emit "$GH_STUB_FIELDS"
        ;;
      *issueTypes*)
        emit "$GH_STUB_TYPES"
        ;;
      *"issue(number"*)
        emit '{"data":{"repository":{"issue":{"id":"I_stub"}}}}'
        ;;
      *)
        echo "stub: an unexpected query: $*" >&2
        exit 90
        ;;
    esac
    ;;
  "issue create")
    printf '%s\n' "$*" > "$GH_STUB_CREATED"
    if [[ "${GH_STUB_CREATE:-ok}" != "ok" ]]; then
      echo "stub: gh issue create refused" >&2
      exit 1
    fi
    printf '%s\n' "https://github.com/Example-Org/Example/issues/4242"
    ;;
  *)
    echo "stub: an unexpected call: $*" >&2
    exit 90
    ;;
esac
STUB
  chmod 0755 "$stub/gh"

  # run NAME CODE ARGS…: this program through the stub, landing on CODE.
  run() {
    local name=$1 code=$2 rc=0
    shift 2
    : > "$calls"
    : > "$created"
    printf '%s\n' "$failures" > "$flaky"
    PATH="$stub:$PATH" GH_STUB_CREATED="$created" GH_STUB_CALLS="$calls" \
      GH_STUB_TYPES="$types" GH_STUB_FIELDS="$fields" GH_STUB_CREATE="$create" \
      GH_STUB_FLAKY_LEFT="$flaky" GH_STUB_MUTATION="$mutation" FIELDS_BACKOFF=0 \
      bash "$0" "$@" > "$work/out" 2> "$work/err" || rc=$?
    if [[ "$rc" -ne "$code" ]]; then
      echo "gh-fields: self-test failed: $name exited $rc, wanted $code." >&2
      cat "$work/out" "$work/err" "$calls" >&2
      exit 1
    fi
  }
  # untouched NAME: the case made no gh call at all.
  untouched() {
    if [[ -s "$calls" ]]; then
      echo "gh-fields: self-test failed: $1 called gh." >&2
      cat "$work/out" "$work/err" "$calls" >&2
      exit 1
    fi
  }
  # said NAME FILE NEEDLE: the case left that sentence where it belongs.
  said() {
    local name=$1 file=$2 needle=$3
    if ! grep -qF -- "$needle" "$file"; then
      echo "gh-fields: self-test failed: $name did not say '$needle'." >&2
      cat "$work/out" "$work/err" >&2
      exit 1
    fi
  }

  types='{"data":{"organization":{"issueTypes":{"nodes":[{"id":"IT_bug","name":"Bug","isEnabled":true}]}}}}'
  fields='{"data":{"organization":{"issueFields":{"nodes":[{"id":"IF_priority","name":"Priority","options":[{"id":"OPT_high","name":"High"}]},{"id":"IF_effort","name":"Effort","options":[{"id":"OPT_low","name":"Low"}]}]}}}}'
  create=ok
  failures=0
  mutation=ok

  local answering_case="an organisation that answers"
  run "$answering_case" 0 new bug high low --title t --body b
  said "$answering_case" "$work/out" "#4242 is a Bug"
  said "$answering_case" "$work/out" "#4242 has priority High"
  said "$answering_case" "$work/out" "#4242 has effort Low"
  said "$answering_case" "$work/out" "https://github.com/Example-Org/Example/issues/4242"

  run "a type the organisation does not carry" 1 new dragon high low --title t --body b
  said "a type the organisation does not carry" "$work/err" "no enabled issue type named 'Dragon'"

  # Three failed answers in a row are asked again within the four attempts.
  failures=3
  run "a failure that recovers" 0 new bug high low --title t --body b
  said "a failure that recovers" "$work/out" "#4242 has effort Low"

  # A GitHub that never answers stops the run before anything is filed.
  failures=99
  run "a failure that does not recover" 1 new bug high low --title t --body b
  said "a failure that does not recover" "$work/err" "failed 4 times"
  said "a failure that does not recover" "$work/err" "HTTP 502: Bad Gateway"
  if [[ -s "$created" ]]; then
    echo "gh-fields: self-test failed: a failure that does not recover filed an issue." >&2
    exit 1
  fi
  failures=0

  # A failure after the create names the issue and the steps that finish it.
  mutation=fail
  local after_create="a failure after the create"
  run "$after_create" 1 new bug high low --title t --body b
  said "$after_create" "$work/err" "#4242 is filed"
  said "$after_create" "$work/err" "scripts/gh/fields.sh type 4242 bug"
  said "$after_create" "$work/err" "scripts/gh/fields.sh priority 4242 high"
  said "$after_create" "$work/err" "scripts/gh/fields.sh effort 4242 low"
  mutation=ok

  # The answers the default GITHUB_TOKEN of a workflow gets: `organization` is
  # null, with the refusal beside it, on which gh exits 1, or without a word. A
  # lane that stopped there would never reach `gh issue create` and lose its
  # finding (#3312).
  local unread refusal='{"message":"Resource not accessible by integration","type":"FORBIDDEN"}'
  for unread in '{"data":{"organization":null}}' \
    "{\"data\":{\"organization\":null},\"errors\":[$refusal]}"; do
    types="$unread"
    fields="$unread"
    run "a token that may not read the types" 0 new task medium low --title t --body b --label ci
    said "a token that may not read the types" "$work/err" "type, priority and effort"
    said "a token that may not read the types" "$work/out" "https://github.com/Example-Org/Example/issues/4242"
    said "the labels it was given" "$created" "--label ci"
  done
  said "a refusal" "$work/err" "Resource not accessible by integration"
  if [[ "$(grep -c issueTypes "$calls")" -ne 1 ]]; then
    echo "gh-fields: self-test failed: a refusal was asked again." >&2
    exit 1
  fi

  create=fail
  run "a refused gh issue create" 1 new bug high low --title t --body b
  said "a refused gh issue create" "$work/err" "gh issue create failed"

  # A usage error prints the usage and exits 2 before a single gh call.
  local argument
  for argument in --help -h help --bogus bogus; do
    run "the argument $argument" 2 "$argument"
    said "the argument $argument" "$work/err" "Usage:"
    untouched "the argument $argument"
  done
  run "no argument" 2
  said "no argument" "$work/err" "Usage:"
  untouched "no argument"
  run "type with one operand" 2 type 3
  untouched "type with one operand"
  run "priority with three operands" 2 priority 3 high low
  untouched "priority with three operands"
  run "effort with no operand" 2 effort
  untouched "effort with no operand"
  run "show with two operands" 2 show 3 4
  untouched "show with two operands"
  run "new with no gh issue create arguments" 2 new bug high low
  untouched "new with no gh issue create arguments"
  run "a second argument after --self-test" 2 --self-test --bogus
  untouched "a second argument after --self-test"

  rm -r "$work"
  echo "gh-fields: self-test OK."
}

case "$#:${1:-}" in
  1:--self-test)
    self_test
    exit 0
    ;;
  *) ;;
esac

# Every usage error is answered here, before the preflight below makes its
# first gh call.
case "${1:-}" in
  type | priority | effort) [[ $# -eq 3 ]] || usage ;;
  show) [[ $# -eq 2 ]] || usage ;;
  new) [[ $# -ge 5 ]] || usage ;;
  *) usage ;;
esac

command -v gh >/dev/null 2>&1 || die "the GitHub CLI (gh) is not installed"
command -v jq >/dev/null 2>&1 || die "jq is not installed"

# What gh_json returns when GitHub answered with a refusal.
readonly REFUSED=3
ATTEMPTS="${FIELDS_ATTEMPTS:-4}"
BACKOFF="${FIELDS_BACKOFF:-1}"
[[ "$ATTEMPTS" =~ ^[1-9][0-9]*$ ]] || die "FIELDS_ATTEMPTS must be a positive integer, not '$ATTEMPTS'"
[[ "$BACKOFF" =~ ^[0-9]+$ ]] || die "FIELDS_BACKOFF must be a whole number of seconds, not '$BACKOFF'"

# gh_json ARGS…: the JSON answer of `gh ARGS…`, asked again while the call
# fails or answers something that is no JSON, as GitHub does on a 502. An
# answer that carries a refusal beside its data is final: gh_json returns
# REFUSED and says it on stderr. What gh said last is in every failure.
gh_json() {
  local attempt=1 wait="$BACKOFF" out rc said
  said="$(mktemp)"
  while :; do
    rc=0
    out="$(gh "$@" 2>> "$said")" || rc=$?
    if [[ "$rc" -eq 0 ]] && printf '%s' "$out" | jq -e . >/dev/null 2>&1; then
      rm -f "$said"
      printf '%s\n' "$out"
      return 0
    fi
    # GitHub read the query and refused a part of it, so asking again brings
    # the same answer.
    if printf '%s' "$out" | jq -e '(.errors | type) == "array" and (.data | type) == "object"' >/dev/null 2>&1; then
      echo "gh-fields: gh $1 $2 was refused: $(tail -n 1 "$said")" >&2
      rm -f "$said"
      return "$REFUSED"
    fi
    if ((attempt >= ATTEMPTS)); then
      echo "gh-fields: gh $1 $2 failed $attempt times: $(tail -n 1 "$said")" >&2
      rm -f "$said"
      return 1
    fi
    sleep "$wait"
    attempt=$((attempt + 1))
    wait=$((wait * 2))
  done
}

REPO="$(gh_json repo view --json nameWithOwner | jq -r .nameWithOwner)" ||
  die "could not resolve the current repository (run inside a gh-authenticated clone)"
OWNER="${REPO%%/*}"
NAME="${REPO##*/}"

# Title-case the lower-case word the command line takes: bug -> Bug.
titled() {
  local word="$1"
  printf '%s%s' "$(printf '%s' "${word:0:1}" | tr '[:lower:]' '[:upper:]')" "${word:1}"
}

issue_id() {
  local number="$1" id
  id="$(gh_json api graphql -f query='query($o:String!,$n:String!,$i:Int!){ repository(owner:$o,name:$n){ issue(number:$i){ id } } }' \
    -f o="$OWNER" -f n="$NAME" -F i="$number" | jq -r '.data.repository.issue.id')" ||
    die "could not resolve issue #$number"
  [[ -n "$id" && "$id" != "null" ]] || die "no issue #$number in $REPO"
  printf '%s' "$id"
}

type_id() {
  local kind="$1" want id
  want="$(titled "$kind")"
  id="$(gh_json api graphql -f query='query($o:String!){ organization(login:$o){ issueTypes(first:20){ nodes{ id name isEnabled } } } }' \
    -f o="$OWNER" | jq -r --arg w "$want" '.data.organization.issueTypes.nodes[] | select(.name==$w and .isEnabled) | .id')" ||
    die "could not read the issue types of $OWNER"
  [[ -n "$id" ]] || die "$OWNER has no enabled issue type named '$want' (the set is Bug, Feature, Task)"
  printf '%s' "$id"
}

# Prints "<field id> <option id>" for the option named on the single-select
# field named: field_option Priority high -> "IFSS_... IFSSO_...".
field_option() {
  local field="$1" level="$2" want out
  want="$(titled "$level")"
  out="$(gh_json api graphql -f query='query($o:String!){ organization(login:$o){ issueFields(first:20){ nodes{ ... on IssueFieldSingleSelect{ id name options{ id name } } } } } }' \
    -f o="$OWNER" | jq -r --arg fl "$field" --arg w "$want" '.data.organization.issueFields.nodes[] | select(.name==$fl) | .id as $f | .options[] | select(.name==$w) | "\($f) \(.id)"')" ||
    die "could not read the issue fields of $OWNER"
  [[ -n "$out" ]] || die "$OWNER has no $field option named '$want' (Priority: Urgent, High, Medium, Low; Effort: High, Medium, Low)"
  printf '%s' "$out"
}

set_type() {
  local n="$1" kind="$2" iid tid got
  iid="$(issue_id "$n")"
  tid="$(type_id "$kind")"
  got="$(gh_json api graphql -f query='mutation($i:ID!,$t:ID!){ updateIssueIssueType(input:{issueId:$i,issueTypeId:$t}){ issue{ issueType{ name } } } }' \
    -f i="$iid" -f t="$tid" | jq -r '.data.updateIssueIssueType.issue.issueType.name')" ||
    die "setting the type of #$n failed"
  [[ -n "$got" && "$got" != "null" ]] || die "setting the type of #$n failed"
  echo "ok: #$n is a $got"
}

# set_field <n> <Priority|Effort> <option word>
set_field() {
  local n="$1" field="$2" level="$3" iid fid oid got
  iid="$(issue_id "$n")"
  read -r fid oid <<<"$(field_option "$field" "$level")"
  got="$(gh_json api graphql -f query='mutation($i:ID!,$f:ID!,$o:ID!){ setIssueFieldValue(input:{issueId:$i,issueFields:[{fieldId:$f,singleSelectOptionId:$o}]}){ issue{ issueFieldValues(first:10){ nodes{ ... on IssueFieldSingleSelectValue{ field{ ... on IssueFieldSingleSelect{ name } } value } } } } } }' \
    -f i="$iid" -f f="$fid" -f o="$oid" | jq -r --arg fl "$field" '[.data.setIssueFieldValue.issue.issueFieldValues.nodes[] | select(.field.name==$fl) | .value] | first')" ||
    die "setting the $field of #$n failed"
  [[ -n "$got" && "$got" != "null" ]] || die "setting the $field of #$n failed"
  echo "ok: #$n has $(printf '%s' "$field" | tr '[:upper:]' '[:lower:]') $got"
}

show() {
  local n="$1"
  gh_json api graphql -f query='query($o:String!,$n:String!,$i:Int!){ repository(owner:$o,name:$n){ issue(number:$i){ number title issueType{ name } issueFieldValues(first:10){ nodes{ ... on IssueFieldSingleSelectValue{ field{ ... on IssueFieldSingleSelect{ name } } value } } } labels(first:20){ nodes{ name } } milestone{ title } } } }' \
    -f o="$OWNER" -f n="$NAME" -F i="$n" |
    jq -r '.data.repository.issue | "#\(.number)  \(.title)\n  type:      \(.issueType.name // "none")\n  priority:  \([.issueFieldValues.nodes[] | select(.field.name=="Priority") | .value] | first // "none")\n  effort:    \([.issueFieldValues.nodes[] | select(.field.name=="Effort") | .value] | first // "none")\n  labels:    \([.labels.nodes[].name] | join(", "))\n  milestone: \(.milestone.title // "none")"' ||
    die "could not read #$n"
}

# Whether this token may read the organisation's issue types at all. The
# default GITHUB_TOKEN of a workflow may not: GraphQL answers
# `organization: null`, with the refusal in `errors`, and gh then prints that
# answer and exits 1. So the read is a probe, and a refusal is its answer. A
# probe GitHub never answers stops the run, so a lost answer never files
# the issue without its fields.
fields_readable() {
  local answer rc=0
  answer="$(gh_json api graphql -f query='query($o:String!){ organization(login:$o){ issueTypes(first:20){ nodes{ id } } } }' \
    -f o="$OWNER")" || rc=$?
  case "$rc" in
    0) ;;
    "$REFUSED") return 1 ;;
    *) die "could not read the issue types of $OWNER" ;;
  esac
  printf '%s' "$answer" | jq -e '(.data.organization.issueTypes.nodes | type) == "array"' >/dev/null
}

# The issue `new` filed and the steps still owed to it, which the exit trap
# names when a step fails.
FILED=""
FINISH=()

finish_note() {
  local rc=$? step
  if [[ "$rc" -ne 0 && -n "$FILED" && "${#FINISH[@]}" -gt 0 ]]; then
    echo "gh-fields: #$FILED is filed but not finished; finish it with:" >&2
    for step in "${FINISH[@]}"; do
      echo "  scripts/gh/fields.sh $step" >&2
    done
  fi
  return 0
}

new() {
  local kind="$1" level="$2" effort="$3" url n
  shift 3
  if ! fields_readable; then
    # A lane that cannot set the three still has to file its finding, so the
    # issue lands with the labels it was given and the orchestrator sets type,
    # priority and effort at pickup.
    echo "gh-fields: this token cannot read the issue types of $OWNER, so the issue is filed without type, priority and effort; set them at pickup" >&2
    url="$(gh issue create "$@")" || die "gh issue create failed"
    echo "$url"
    return 0
  fi
  type_id "$kind" >/dev/null
  field_option Priority "$level" >/dev/null
  field_option Effort "$effort" >/dev/null
  # The create is asked once: a create that answered with no URL may still
  # have filed the issue, and asking again would file a second.
  url="$(gh issue create "$@")" || die "gh issue create failed; check whether the issue was filed before you run this again"
  n="${url##*/}"
  [[ "$n" =~ ^[0-9]+$ ]] || die "gh issue create answered '$url', which names no issue"
  FILED="$n"
  FINISH=("type $n $kind" "priority $n $level" "effort $n $effort")
  trap finish_note EXIT
  set_type "$n" "$kind"
  FINISH=("${FINISH[@]:1}")
  set_field "$n" Priority "$level"
  FINISH=("${FINISH[@]:1}")
  set_field "$n" Effort "$effort"
  FINISH=()
  echo "$url"
}

case "$1" in
  type)     set_type "$2" "$3" ;;
  priority) set_field "$2" Priority "$3" ;;
  effort)   set_field "$2" Effort "$3" ;;
  show)     show "$2" ;;
  new)      shift; new "$@" ;;
  *)        usage ;;
esac
