#!/bin/sh
# Give a worktree its own target/ with Bevy already compiled.
#
#   scripts/seed-worktree-target.sh          seed this worktree's target/
#   scripts/seed-worktree-target.sh --save   make this worktree's target/ the seed
#
# The seed is a target directory holding only the dependencies (Bevy and
# the rest), with none of the game crates' artifacts. Copies use copy-on-write
# where available. Otherwise allow disk space for a full copy per worktree
# and another temporary copy when updating the seed.
#
# Each worktree needs its own target/. Cargo names the game's artifacts with
# a hash that doesn't include the checkout's path, and decides they are fresh
# by comparing mtimes alone, so worktrees sharing a target directory run each
# other's builds of the game. For the same reason, seeding deletes any game
# artifacts it finds: a cloned build of other sources must never look fresh.
#
# After a Bevy or dependency change, build in a worktree that has it
# (`cargo test --no-run` and `cargo clippy --all-targets`) and run `--save`
# there, or every new worktree compiles the new dependencies itself. Saving
# adds to the seed rather than replacing it, so a branch's new dependencies
# join the ones main still uses (cargo keeps each version under its own
# hash). To start the seed over, delete it and save.
#
# On macOS a dylib is named by the path it was built at, and binaries linked
# against it load it from there, so a cloned Bevy dylib still names the
# checkout it was first built in. Seeding renames each to where it now is;
# running this again in a seeded worktree does just that, for one seeded
# before it did.
#
# DEFARIA_TARGET_SEED overrides where the seed lives.
set -eu

seed=${DEFARIA_TARGET_SEED:-$HOME/.cache/cargo-targets/defaria-seed}
seed=${seed%/}
here=$(git rev-parse --show-toplevel)
target=$here/target

# Both macOS cp -c and GNU cp --reflink=auto fall back to independent
# copies. Keep Cargo's mtimes and modes even on that path. Never use links.
clone_flag=
case $(uname) in
Darwin) clone_flag=-c ;;
Linux)
    if cp --reflink=auto --version >/dev/null 2>&1; then
        clone_flag=--reflink=auto
    fi
    ;;
esac

copy() {
    cp ${clone_flag:+"$clone_flag"} -Rp "$@"
}

# Don't follow a link into another checkout when updating or pruning a
# copy. Check the staged tree before using it as a destination, too.
check_links() {
    link=$(find "$1" -type l -print -quit)
    if [ -n "$link" ]; then
        echo "seed-worktree-target: refusing symbolic link $link" >&2
        exit 1
    fi
}

# Every unit of the game crate (lib, bin, tests, build outputs) is named
# `defaria…` or `libdefaria…` in a profile directory and its subdirectories.
remove_game_artifacts() {
    for profile in "$1"/*/; do
        [ -d "$profile" ] || continue
        for dir in "$profile" "$profile"build/ "$profile"deps/ \
            "$profile"incremental/ "$profile".fingerprint/; do
            [ -d "$dir" ] || continue
            find "$dir" -maxdepth 1 -mindepth 1 \
                \( -name 'defaria*' -o -name 'libdefaria*' \) -exec rm -rf {} +
        done
    done
}

# The target directory cargo uses here must be target/, not one shared with
# other checkouts through a parent .cargo/config.toml or CARGO_TARGET_DIR.
check_target_dir() {
    cargo metadata --format-version 1 --no-deps | python3 -c '
import json
from pathlib import Path
import sys

metadata = json.load(sys.stdin)
seed, target = map(Path, sys.argv[1:])
for key in ("target_directory", "build_directory"):
    actual = Path(metadata.get(key, target))
    if actual != target:
        sys.exit(f"seed-worktree-target: cargo {key} is {actual}, expected {target}. "
                 "Remove the override that shares it.")
if seed.is_symlink() or target.is_symlink():
    sys.exit("seed-worktree-target: seed and target must not be symbolic links")
seed, target = seed.resolve(), target.resolve()
if seed == target or seed in target.parents or target in seed.parents:
    sys.exit("seed-worktree-target: seed and target must be separate directories")
' "$seed" "$target"
}

# Names each dylib binaries link against (those cargo puts at the top of a
# profile directory, such as libbevy_dylib.dylib, and their copies under
# build/) by its own path rather than the one it was built at: its install
# name, which binaries linked against it record and load it from. Otherwise
# the game here loads another checkout's Bevy while that one exists, and
# finds this one only through the fallback path cargo sets once it's gone.
# Renaming breaks a dylib's ad-hoc signature, so it's signed again, and it
# keeps its mtime, so cargo doesn't think it changed. Proc macros are left
# alone: rustc opens them by path.
own_dylibs() {
    [ "$(uname)" = Darwin ] || return 0
    for profile in "$1"/*/; do
        [ -e "$profile.cargo-lock" ] || continue
        [ ! -L "${profile%/}" ] || continue
        for linked in "$profile"*.dylib; do
            [ -e "$linked" ] || continue
            find "$profile" -type f -name "$(basename "$linked")" \
                -not -path '*/incremental/*'
        done
    done | while IFS= read -r lib; do
        dest=$target/${lib#"$1"/}
        names=$(otool -D "$lib")
        name=$(printf '%s\n' "$names" | sed -n 2p)
        case $name in
        "$dest" | '' | @*) continue ;;
        esac
        stamp=$(mktemp)
        touch -r "$lib" "$stamp"
        if ! install_name_tool -id "$dest" "$lib" ||
            ! codesign --force --sign - "$lib"; then
            rm -f "$stamp"
            exit 1
        fi
        touch -r "$stamp" "$lib"
        rm -f "$stamp"
    done
}

# Stage the copy on the destination filesystem. A failed copy (for example
# when the disk fills up) must not leave a partial debug/ or replace a seed.
stage_copy() {
    mkdir -p "$1"
    stage=$(mktemp -d "$1/.defaria-seed.XXXXXXXX")
    new=$stage/new
    trap 'exit 1' HUP INT TERM
    trap 'if [ -d "$stage/old" ] && [ ! -e "$seed" ]; then
        mv "$stage/old" "$seed" || exit 1
    fi
    rm -rf "$stage"' EXIT
    if [ -d "$seed" ]; then
        copy "$seed" "$new"
        check_links "$new"
        for profile in "$new"/*/; do
            [ -d "$profile" ] || continue
            if [ ! -f "$profile.cargo-lock" ]; then
                echo "seed-worktree-target: incomplete profile $profile" >&2
                exit 1
            fi
        done
    else
        mkdir "$new"
    fi
}

save() {
    if [ ! -d "$target" ]; then
        echo "seed-worktree-target: $target doesn't exist; build first" >&2
        exit 1
    fi
    stage_copy "$parent"
    [ -f "$target/CACHEDIR.TAG" ] && copy "$target/CACHEDIR.TAG" "$new/"
    # Only profile directories: screenshots and scenario output stay behind.
    for profile in "$target"/*/; do
        [ -e "$profile.cargo-lock" ] || continue
        [ ! -L "${profile%/}" ] || continue
        check_links "$profile"
        name=$(basename "$profile")
        mkdir -p "$new/$name"
        # Clone build/ one package at a time, so a large build/defaria is
        # never cloned only to be deleted.
        for entry in "$profile".[!.]* "$profile"*; do
            [ -e "$entry" ] || continue
            base=$(basename "$entry")
            case $base in
            defaria* | libdefaria*) ;;
            build)
                mkdir -p "$new/$name/build"
                for package in "$entry"/*; do
                    [ -e "$package" ] || continue
                    case ${package##*/} in
                    defaria*) ;;
                    *) copy "$package" "$new/$name/build/" ;;
                    esac
                done
                ;;
            *) copy "$entry" "$new/$name/" ;;
            esac
        done
    done
    check_links "$new"
    remove_game_artifacts "$new"
    if [ -d "$seed" ]; then
        mv "$seed" "$stage/old"
    fi
    mv "$new" "$seed"
    echo "seed-worktree-target: added $target to the seed ($seed)"
}

seed_here() {
    if [ -d "$target/debug" ]; then
        own_dylibs "$target"
        echo "seed-worktree-target: $target/debug already exists, skipping"
        exit 0
    fi
    stage_copy "$target"
    remove_game_artifacts "$new"
    own_dylibs "$new"
    # Cargo metadata or an earlier build may have created target/ already.
    # Publish whole profiles only, leaving existing outputs untouched.
    for entry in "$new"/*; do
        [ -e "$entry" ] || continue
        dest=$target/${entry##*/}
        [ ! -e "$dest" ] && [ ! -L "$dest" ] || continue
        mv "$entry" "$target/"
    done
    echo "seed-worktree-target: seeded $target from $seed"
}

case ${1-} in
--save|"") ;;
*)
    echo "usage: $0 [--save]" >&2
    exit 2
    ;;
esac

check_target_dir
# Hold the lock on the parent, since --save replaces the seed directory.
# Readers can copy in parallel, but saves must not overlap reads or saves.
parent=$(dirname "$seed")
if [ "${1-}" = --save ]; then
    mkdir -p "$parent"
elif [ ! -d "$parent" ]; then
    echo "seed-worktree-target: no seed at $seed yet, skipping"
    exit 0
fi
exec 9< "$parent"
python3 -c 'import fcntl, sys
fcntl.flock(9, fcntl.LOCK_EX if sys.argv[1] else fcntl.LOCK_SH)' "${1-}"
if [ "${1-}" = --save ]; then
    save
elif [ -d "$seed" ]; then
    seed_here
else
    echo "seed-worktree-target: no seed at $seed yet, skipping"
fi
