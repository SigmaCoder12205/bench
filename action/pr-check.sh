#!/usr/bin/env bash
# Benchmarks a base commit and the current commit in the same checkout, then compares them.
# Used by action.yml; it can also run locally. Settings come from environment variables:
#   BENCH            bench binary (default: bench on PATH)
#   BENCH_ARGS       bench arguments for the target, with shell quoting (required)
#   BUILD            optional shell command that builds the target, run for both commits
#   BASE             base commit to compare against (required)
#   REGRESSION       METRIC=PERCENT hard gates, separated by spaces or newlines
#   WARN_REGRESSION  METRIC=PERCENT advisory thresholds
#   ALLOW_MISMATCH   "true" compares despite workload/host differences
#   OUT_DIR          where base.json, head.json and summary.md go (default: a temporary directory)
#   NAME             label for the summary and the pull-request comment marker (default: bench)
# Exit status: 0 no regression or no usable baseline, otherwise the `bench compare` exit code
# (1 failed measurement, 2 incompatible, 3 regression), or 1 for setup and build failures.
set -uo pipefail

die() {
    echo "::error::$*" >&2
    exit 1
}

bench=${BENCH:-bench}
name=${NAME:-bench}
[ -n "${BENCH_ARGS:-}" ] || die "the args input is required"
case ${BASE:-} in
    "" | *[!0]* ) ;;
    *) BASE= ;; # a push that created the branch has an all-zero "before" commit
esac
[ -n "${BASE:-}" ] || die "no base commit: set the base input, or run on pull_request or push events"
out=${OUT_DIR:-$(mktemp -d)}
mkdir -p "$out" || die "cannot create $out"
out=$(cd "$out" && pwd)
rm -f "$out/base.json" "$out/head.json" "$out/compare.md" "$out/summary.md"

git rev-parse --git-dir >/dev/null 2>&1 || die "$(pwd) is not a Git checkout"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    die "tracked files are modified; the check needs a clean checkout to switch commits"
fi
head=$(git rev-parse HEAD) || die "cannot resolve HEAD"
if ! git cat-file -e "$BASE^{commit}" 2>/dev/null; then
    git fetch --quiet --no-tags --depth=1 origin "$BASE" || die "cannot fetch base commit $BASE"
fi
base=$(git rev-parse "$BASE^{commit}") || die "cannot resolve base commit $BASE"

restore() {
    git checkout --quiet --force --detach "$head" || echo "::error::could not return to $head" >&2
}
trap restore EXIT

# Word lists are split on whitespace without glob expansion.
set -f
gates=()
for gate in ${REGRESSION:-}; do gates+=(--regression "$gate"); done
for gate in ${WARN_REGRESSION:-}; do gates+=(--warn-regression "$gate"); done
set +f
[ "${ALLOW_MISMATCH:-false}" = true ] && gates+=(--allow-mismatch)

# measure COMMIT REPORT: check out, build and benchmark one side; returns the first failing status.
measure() {
    local report=$2
    git checkout --quiet --force --detach "$1" || return 1
    if [ -n "${BUILD:-}" ]; then
        echo "::group::Build $1"
        bash -c "$BUILD"
        local status=$?
        echo "::endgroup::"
        [ "$status" -eq 0 ] || return "$status"
    fi
    echo "::group::Benchmark $1"
    # Our options go first so that a `--` in BENCH_ARGS cannot pass them to the target.
    eval "set -- $BENCH_ARGS" || return 2
    "$bench" --format json --output "$report" "$@"
    local status=$?
    echo "::endgroup::"
    return "$status"
}

summary="$out/summary.md"
context="Commit \`${head:0:12}\` against base \`${base:0:12}\`."
measure "$base" "$out/base.json"
base_status=$?
if [ "$base_status" -ne 0 ] || [ ! -s "$out/base.json" ]; then
    printf '### %s: no baseline\n\n%s The base commit could not be built or measured (exit %s), so there is nothing to compare.\n' \
        "$name" "$context" "$base_status" > "$summary"
    echo "::warning::$name: the base commit could not be built or measured (exit $base_status); skipping the comparison"
    status=no-baseline
    code=0
else
    measure "$head" "$out/head.json"
    head_status=$?
    if [ ! -s "$out/head.json" ]; then
        printf '### %s: measurement failed\n\n%s The current commit could not be built or measured (exit %s).\n' \
            "$name" "$context" "$head_status" > "$summary"
        status=failed
        code=1
    else
        "$bench" compare "$out/base.json" "$out/head.json" --format markdown "${gates[@]}" > "$out/compare.md"
        code=$?
        case $code in
            0) status=ok ;;
            1) status=failed ;;
            2) status=incompatible ;;
            3) status=regression ;;
            *) status=error ;;
        esac
        first=$(head -n 1 "$out/compare.md")
        {
            printf '### %s:%s\n\n%s\n\n' "$name" "${first#'### bench:'}" "$context"
            tail -n +3 "$out/compare.md"
        } > "$summary"
    fi
fi

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    cat "$summary" >> "$GITHUB_STEP_SUMMARY"
else
    cat "$summary"
fi
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    {
        echo "status=$status"
        echo "exit-code=$code"
        echo "summary=$summary"
        echo "baseline-report=$out/base.json"
        echo "current-report=$out/head.json"
    } >> "$GITHUB_OUTPUT"
fi
case $status in
    regression) echo "::error::$name: a gated metric worsened beyond its threshold" >&2 ;;
    incompatible) echo "::error::$name: the reports are not comparable or a gated metric is unavailable" >&2 ;;
    failed) echo "::error::$name: a measurement failed" >&2 ;;
esac
exit "$code"
