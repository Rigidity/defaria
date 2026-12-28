#!/usr/bin/env bash
# Run this CI shard's scenarios (`test` in .github/workflows/ci.yml), without
# rendering, on the game that the job has built (`target/ci/defaria`).
#
# ALL=true runs every scenario, as `main` does. Otherwise, for a pull request,
# it runs the content editor's, which are quick, and the ones the pull request
# changes; or every one if it changes what runs them.
#
# SHARD and SHARDS (1 of 1 by default) split them. LIST=true prints them
# instead of running them.
set -euo pipefail
cd "$(dirname "$0")/.."

all=${ALL:-false}
if [ "$all" != true ]; then
    # A pull request's checkout is a merge commit; its first parent is the base.
    changed=$(git diff --name-only --diff-filter=d HEAD^1 HEAD)
    if grep -qE '^(src/headless(\.rs$|/runner|/script)|src/main\.rs$|scripts/ci-scenarios\.sh$|\.github/)' <<<"$changed"; then
        all=true
    fi
fi
if [ "$all" = true ]; then
    scenarios=$(ls scenarios/*.txt scenarios/editor/*.txt)
else
    scenarios=$(ls scenarios/editor/*.txt; grep -E '^scenarios/[^/]+\.txt$' <<<"$changed" || true)
fi
scenarios=$(awk -v shard="${SHARD:-1}" -v shards="${SHARDS:-1}" 'NR % shards == shard % shards' <<<"$scenarios")
if [ "${LIST:-false}" = true ]; then
    echo "$scenarios"
    exit
fi

# What `cargo run` would set: where `assets/` is, and where to find Bevy (a
# dynamic library, the one this build of the game names) and Rust's own.
bevy=$(readelf -d target/ci/defaria | sed -n 's/.*NEEDED.*\[\(libbevy_dylib.*\)\]/\1/p')
bevy=$(find target/ci -name "$bevy" -print -quit)
export BEVY_ASSET_ROOT=$PWD
export LD_LIBRARY_PATH="$(dirname "$bevy"):$(rustc --print target-libdir)"
logs=$(mktemp -d)
export logs

run() {
    local log="$logs/${1//\//-}" start=$SECONDS args=(--headless "$1" --no-render) status=0
    case $1 in
        scenarios/editor/*) args=(editor "${args[@]}") ;;
        *) args+=(--radius 4) ;;
    esac
    # The runner fails a scenario that can't go on; the limit is for one that hangs.
    timeout 300 target/ci/defaria "${args[@]}" >"$log" 2>&1 || status=$?
    # One write, so scenarios running at once don't mix their output.
    if [ $status -eq 0 ]; then
        printf '::group::%s (%ss)\n%s\n::endgroup::\n' "$1" $((SECONDS - start)) "$(cat "$log")" >"$log.out"
    else
        printf '%s\n::error::%s failed (exit %s)\n' "$(cat "$log")" "$1" $status >"$log.out"
        touch "$logs/failed"
    fi
    flock "$logs" cat "$log.out"
}
export -f run

xargs -P "$(nproc)" -I{} bash -c 'run {}' <<<"$scenarios"
echo "Ran $(wc -l <<<"$scenarios") scenarios"
[ ! -e "$logs/failed" ]
