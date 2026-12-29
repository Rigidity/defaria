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

# Saving copies over the last save's files. -f replaces read-only ones.
copy() {
    cp ${clone_flag:+"$clone_flag"} -Rpf "$@"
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

def contains(root, path):
    # resolve() alone misses case aliases on macOS.
    return root == path or root in path.parents or (
        root.exists() and any(p.exists() and p.samefile(root) for p in (path, *path.parents))
    )

if contains(seed, target) or contains(target, seed):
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
linked_dylibs() {
    for profile in "$1"/*/; do
        [ -e "$profile.cargo-lock" ] || continue
        [ ! -L "${profile%/}" ] || continue
        for linked in "$profile"*.dylib; do
            [ -e "$linked" ] || continue
            find "$profile" -type d -name incremental -prune -o \
                -type f -name "$(basename "$linked")" -print || return 1
        done
    done
}

# The Apple tools can rewrite the whole library even when only its header
# and signature change. Run them on a scratch copy, then write just the
# differing blocks to a clone. Publish atomically even on a repair of an
# already seeded target, where a failed edit could leave an unsigned dylib.
relocate_dylib() {
    python3 - "$1" "$2" "$new" <<'PYTHON'
import os
from pathlib import Path
from subprocess import run
import sys
from tempfile import TemporaryDirectory

lib = Path(sys.argv[1])
original = lib.stat()
with TemporaryDirectory(dir=sys.argv[3]) as tmp:
    signed = Path(tmp) / lib.name
    patched = Path(tmp) / "patched"
    run(["cp", "-cp", lib, signed], check=True)
    run(["install_name_tool", "-id", sys.argv[2], signed], check=True)
    run(["codesign", "--force", "--sign", "-", signed], check=True)
    run(["cp", "-cp", lib, patched], check=True)
    with signed.open("rb") as src, patched.open("r+b") as dst:
        while block := src.read(65536):
            offset = dst.tell()
            if dst.read(len(block)) != block:
                dst.seek(offset)
                dst.write(block)
        dst.truncate()
    os.utime(patched, ns=(original.st_atime_ns, original.st_mtime_ns))
    current = lib.stat()
    if not os.path.samestat(original, current) or original.st_mtime_ns != current.st_mtime_ns:
        sys.exit(f"seed-worktree-target: {lib} changed during repair")
    os.replace(patched, lib)
PYTHON
}

own_dylibs() {
    [ "$(uname)" = Darwin ] || return 0
    libs=$(linked_dylibs "$1")
    # Keep scratch files out of existing profiles too, even after a kill.
    if [ "$1" = "$target" ] && [ -n "$libs" ]; then
        begin_stage
        mkdir "$new"
    fi
    while IFS= read -r lib; do
        [ -n "$lib" ] || continue
        dest=$target/${lib#"$1"/}
        names=$(otool -D "$lib")
        name=$(printf '%s\n' "$names" | sed -n 2p)
        case $name in
        '') echo "seed-worktree-target: missing install name in $lib" >&2; exit 1 ;;
        "$dest" | @*) continue ;;
        esac
        [ "${2-}" != --check ] || continue
        relocate_dylib "$lib" "$dest"
    done <<EOF
$libs
EOF
}

check_profile() {
    if [ ! -f "$1/.cargo-lock" ]; then
        echo "seed-worktree-target: invalid profile $1" >&2
        exit 1
    fi
    for dir in build deps incremental .fingerprint; do
        if [ -e "$1/$dir" ] && [ ! -d "$1/$dir" ]; then
            echo "seed-worktree-target: expected a directory at $1/$dir" >&2
            exit 1
        fi
    done
}

# Only Cargo profiles and the cache tag belong at the top level. Check the
# old seed before merging into it, and the result before publishing.
check_seed() {
    check_links "$new"
    for entry in "$new"/*; do
        [ -e "$entry" ] || continue
        if [ "$entry" = "$new/CACHEDIR.TAG" ] && [ -f "$entry" ]; then
            continue
        fi
        check_profile "$entry"
    done
}

# Both stages live on the destination filesystem. A stable name and the
# directory lock let the next invocation finish cleanup even after SIGKILL.
finish_stage() {
    # The old seed goes back only if the new one wasn't published. Later, it
    # may be half deleted, and a missing seed is one the user deleted.
    if [ "$stage" = "$saving" ] && [ -d "$stage/old" ] &&
        [ -d "$stage/new" ] && [ ! -e "$seed" ]; then
        mv "$stage/old" "$seed" || exit 1
    fi
    rm -rf "$stage/old" "$stage/new"
    rm -f "$stage/.in-progress"
    rmdir "$stage"
}

recover_stage() {
    stage=$1
    if [ ! -L "$stage" ] && [ -f "$stage/.in-progress" ]; then
        finish_stage
    fi
}

begin_stage() {
    # A kill just before creating or just after removing the marker leaves
    # an empty directory. Never take over a nonempty unmarked directory.
    if [ -d "$stage" ]; then
        rmdir "$stage"
    fi
    mkdir -m 700 "$stage"
    trap finish_stage EXIT
    touch "$stage/.in-progress"
    new=$stage/new
}

stage_copy() {
    begin_stage
    if [ -d "$seed" ]; then
        copy "$seed" "$new"
        check_seed
    else
        mkdir "$new"
    fi
}

save() {
    if [ ! -d "$target" ]; then
        echo "seed-worktree-target: $target doesn't exist; build first" >&2
        exit 1
    fi
    stage_copy
    [ -f "$target/CACHEDIR.TAG" ] && copy "$target/CACHEDIR.TAG" "$new/"
    # Only profile directories: screenshots and scenario output stay behind.
    for profile in "$target"/*/; do
        [ -e "$profile.cargo-lock" ] || continue
        [ ! -L "${profile%/}" ] || continue
        check_links "$profile"
        check_profile "$profile"
        name=$(basename "$profile")
        mkdir -p "$new/$name"
        for entry in "$profile".[!.]* "$profile"*; do
            [ -e "$entry" ] || continue
            base=$(basename "$entry")
            case $base in
            defaria* | libdefaria*) ;;
            build|deps|incremental|.fingerprint)
                # Avoid copying gigabytes of game outputs only to delete
                # them. Batch the remaining entries within ARG_MAX.
                mkdir -p "$new/$name/$base"
                find "$entry" -mindepth 1 -maxdepth 1 \
                    ! -name 'defaria*' ! -name 'libdefaria*' \
                    -exec sh -c 'dest=$1; shift; cp "$@" "$dest/"' sh \
                    "$new/$name/$base" ${clone_flag:+"$clone_flag"} -Rpf {} +
                ;;
            *) copy "$entry" "$new/$name/" ;;
            esac
        done
    done
    check_seed
    remove_game_artifacts "$new"
    own_dylibs "$new" --check
    if [ -d "$seed" ]; then
        mv "$seed" "$stage/old"
    fi
    mv "$new" "$seed"
    echo "seed-worktree-target: added $target to the seed ($seed)"
}

seed_here() {
    mkdir -p "$target"
    exec 8< "$target"
    python3 -c 'import fcntl; fcntl.flock(8, fcntl.LOCK_EX)'
    recover_stage "$target/.defaria-seed.restore"
    if [ -d "$target/debug" ]; then
        own_dylibs "$target"
        echo "seed-worktree-target: $target/debug already exists, skipping"
        exit 0
    fi
    stage_copy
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
# Readers can copy in parallel, but saves and recovery need exclusive access.
parent=$(dirname "$seed")
saving=$parent/.defaria-seed.${seed##*/}
if [ "${1-}" = --save ]; then
    mkdir -p "$parent"
fi
if [ -d "$parent" ]; then
    exec 9< "$parent"
    python3 -c 'import fcntl, os, sys
fcntl.flock(9, fcntl.LOCK_EX if sys.argv[1] else fcntl.LOCK_SH)
if not sys.argv[1] and os.path.exists(sys.argv[2]):
    fcntl.flock(9, fcntl.LOCK_EX)' "${1-}" "$saving"
    recover_stage "$saving"
fi

trap 'exit 1' HUP INT TERM
if [ "${1-}" = --save ]; then
    save
elif [ -d "$seed" ]; then
    seed_here
else
    echo "seed-worktree-target: no seed at $seed yet, skipping"
fi
