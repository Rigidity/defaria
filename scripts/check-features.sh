#!/usr/bin/env bash
# Check that each crate's tests, built on their own, build Bevy and the other
# dependencies with the same features as the whole workspace's do, so they
# all share one compiled copy (see `jsonschema` and `rand` in Cargo.toml).
# It's for CI's test jobs, so it checks Linux's dependencies, wherever it runs.
set -euo pipefail
cd "$(dirname "$0")/.."

# Every dependency that `cargo test` with these arguments builds, with its features.
features() {
    cargo tree --locked --target x86_64-unknown-linux-gnu -e normal,build,dev --prefix none -f '{p} [{f}]' "$@" |
        sed 's/ (\*)$//' | grep -v '^defaria' | sort -u
}

shared=$(features --workspace)
status=0
for crate in $(cargo tree --locked --workspace --depth 0 --prefix none -f '{p}' | awk 'NF { print $1 }'); do
    own=$(features -p "$crate")
    different=$(comm -13 <(echo "$shared") <(echo "$own"))
    if [ -n "$different" ]; then
        echo "$crate's tests on their own build these with other features than the workspace's do:"
        echo "$different"
        status=1
    fi
done
exit $status
