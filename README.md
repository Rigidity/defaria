<img src="assets/icon.svg" width="64" height="64" alt="">

# defaria

Created in [T3 Code](https://t3.codes).

## Development

Built with [Bevy](https://bevy.org) 0.20.1 on Rust 1.100.0, pinned in `rust-toolchain.toml`.
See [AGENTS.md](AGENTS.md) for the full workflow.

```sh
cargo run                    # dev build: dynamic linking, asset hot reload, BRP on :15702
cargo test                   # headless tests
cargo shot                   # render 60 frames, save target/screenshot.png, exit
cargo headless <script>      # no window: play a scripted scenario (see scenarios/)
cargo play                   # play the dev build (the same as cargo run)
cargo play-optimized         # optimized build without dev features, for judging performance
cargo dist                   # shipping build (fat LTO, stripped, panic=abort)
```

The `dev` feature is on by default so every cargo command shares one compiled
Bevy. Only `cargo play-optimized` and `cargo dist` turn it off. Never ship a
dev build.

### Build performance notes

- Dependencies build at `opt-level = 3` once; our crate builds at `opt-level = 1`,
  so debug builds run at near-release speed while edit-to-rebuild stays ~2s on an M3 Max.
- macOS's default linker (ld-prime) is already as fast as lld/sold, so no linker override.
- `tracing` max levels compile out `trace` logs in debug and everything below `warn` in release.
- To reuse Bevy in new worktrees on macOS or Linux, run
  `scripts/seed-worktree-target.sh --save` after `cargo quick-test` and
  `cargo clippy --all-targets`. Then run `scripts/seed-worktree-target.sh` in each
  fresh worktree before its first build. T3 Code does it for you, and so does Nimis
  on each computer where the project's setup script in Nimis is set to this (a
  failing one would stop the thread from starting, hence the fallback):

  ```sh
  sh -c '[ ! -f scripts/seed-worktree-target.sh ] || sh scripts/seed-worktree-target.sh || echo "Could not reuse the saved Bevy build. The first build here will compile it."'
  ```

  Each worktree gets a private `target/` with just the dependencies. APFS and Linux
  filesystems with reflinks can share disk blocks until a file changes.
  On macOS the script gives each Bevy dylib a local install name and signs it
  in a temporary copy, then writes only the changed blocks to a clone. Allow
  temporary space for two dylibs. Run repairs in an existing checkout only
  while its build is idle. On APFS, `du` counts shared blocks in every worktree.
  The seed script test checks private bytes on supported volumes.

  Without copy-on-write (including across volumes), budget a full copy per
  worktree and temporary space for another copy when updating the seed.
  Set `DEFARIA_TARGET_SEED` to move the cache
  from `~/.cache/cargo-targets/defaria-seed` to the worktrees' filesystem.
- Not enabled (nightly-only, optional): `-Zshare-generics=y`, `-Zthreads=0`, and the
  Cranelift backend (Bevy's docs warn it can crash Bevy apps on macOS).
