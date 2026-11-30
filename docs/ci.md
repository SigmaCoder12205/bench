# Pull-request regression checks

bench ships a GitHub Action (`action.yml` at the repository root). On a pull request, it benchmarks the base commit and the pull request's commit in the same job and checkout. It then compares the two reports with `bench compare`. The result goes to the job summary and to one pull-request comment that is updated on every push.

## Quick start

```yaml
name: performance
on: pull_request

permissions:
  contents: read
  pull-requests: write   # for the comment; without it the summary is still written

jobs:
  bench:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
      - uses: SigmaCoder12205/bench@bench-v0.16.0
        with:
          version: 0.16.0
          build: make -j"$(nproc)" app
          args: ./build/app --runs 20 --warmup 2 -- --size 100000
          regression: wall=10 rss=5
```

A failed hard gate fails the step. Use `warn-regression` for thresholds that are only shown in the summary.

## Inputs

| Input | Default | Meaning |
| --- | --- | --- |
| `args` | required | bench arguments for the target, with shell quoting. A suite works too: `--suite bench/suite.json`. Don't pass `--format`, `--output`, `--compare` or `--save-baseline`, because the action sets those itself. |
| `build` | empty | Shell command that builds the target. It runs once for the base commit, then once for the current commit. |
| `regression` | empty | Hard gates, `METRIC=PERCENT` separated by spaces or newlines. These take the same values as `--regression`, including `validator.NAME:higher=PCT`. |
| `warn-regression` | empty | Advisory thresholds in the same form. |
| `base` | PR base | The commit to compare against. Pull requests default to `github.event.pull_request.base.sha`, and pushes to `github.event.before`. |
| `allow-mismatch` | `false` | Compare even when the workload or host differs. The differences stay in the summary. |
| `working-directory` | `.` | Where the build and benchmark run. |
| `name` | `bench` | Heading and comment label. Give each check its own name when one workflow runs several checks. |
| `comment` | `true` | Post or update the pull-request comment. |
| `version` | empty | bench release to download, `0.16.0` or later (Linux x86_64). Leave it empty to build bench from the action's source with cargo, which takes a few minutes. |
| `github-token` | `github.token` | Token used for the comment. |

Outputs: `status` (`ok`, `regression`, `incompatible`, `failed` or `no-baseline`), `exit-code`, and the paths `summary`, `baseline-report` and `current-report`. Upload the reports with `actions/upload-artifact` to keep them, or pass them to `bench analyze`.

## How it works

1. The action installs bench into `$RUNNER_TEMP`. It copies its own script there first, because `uses: ./` would otherwise run from the checkout that the check switches between commits.
2. It refuses to start if tracked files are modified. If the base commit is missing from a shallow clone, it fetches it with `git fetch --depth=1`.
3. It checks out the base commit, runs `build`, and benchmarks it. Then it does the same for the current commit, and finally returns the checkout to the current commit. Untracked build outputs stay between the two builds, so `build` must rebuild incrementally. make, cargo and CMake do.
4. `bench compare base.json head.json --format markdown` writes the summary table, which includes the rank test for each metric. The step's exit code is the comparison's exit code: 1 for a failed measurement, 2 for an incompatible comparison, and 3 for an exceeded gate.

Both sides run in the same directory on the same host, so the `cwd` and host compatibility checks pass. Changes to the target's arguments, input file, environment, expected exit or validator command make the comparison incompatible. That is intentional: the numbers would describe different workloads. A pull request that changes the input file can use `allow-mismatch: true` once the change has been reviewed.

If the base commit cannot be built or measured (for example, the pull request adds the benchmark target), the status is `no-baseline`, a warning is shown, and the step passes. A current commit that cannot be built or measured fails the step.

## Noise on shared runners

GitHub-hosted runners share hardware, and the base is always measured before the current commit. Expect a few percent of noise in `wall` and `cpu`. In practice:

- Use enough `--runs` (15 to 30) and one or two `--warmup` runs. `--adaptive --precision 2` adds runs until the median is stable.
- Start with `warn-regression`. Promote a metric to a hard `regression` gate only after watching its noise for a while. `rss` and validator metrics are usually much steadier than time.
- Read the rank-test column. A large change with `p` above 0.05 is often noise.
- For hard timing gates, use a self-hosted runner with a fixed CPU frequency, and add `--cpu-affinity`.

## Running the check locally

The script also runs outside GitHub Actions, and prints the summary when `GITHUB_STEP_SUMMARY` is unset:

```bash
BASE=main BENCH_ARGS='./build/app --runs 10' BUILD='make app' REGRESSION='wall=10' \
  bash action/pr-check.sh
```

Commit or stash your changes first, because the script checks out the base commit.

## Comparing saved reports yourself

`bench compare` takes `--format markdown` anywhere you want the same table, for example in another CI system:

```bash
bench compare base.json head.json --format markdown --regression wall=10 >> "$GITHUB_STEP_SUMMARY"
```

This repository checks its own pull requests with `.github/workflows/bench-pr.yml`. It benchmarks a release build of bench measuring `/bin/true`, with warning-only thresholds.
