# Agent guide

A Bevy 0.20 game, developed mostly by agents. Rust is pinned in
`rust-toolchain.toml`.

Codex reads only the first 32 KiB of this file, so "Code layout", which is
long and for looking things up, stays last. Put rules above it.

## Schema, then script, then engine

Defaria is an engine that plays mods, and the base game is one of them. Put
each new thing in the first of these that can hold it:

1. **Schema:** a field, or a kind of file, in a mod. Numbers, names, words,
   colours, sounds and which things a rule applies to are always data.
2. **Script:** behaviour particular to some content, run when something
   happens.
3. **Engine (Rust):** what runs every tick across many things, drawing,
   networking, storage, and the hooks that schemas and scripts use. It's
   configured by data and never knows which content it's running.

Before writing Rust for a feature, and when reviewing it, check:

- Could another mod make a second one of these, different in every way a
  player notices, without changing Rust? If not, what's fixed belongs in
  data.
- Does Rust name a block, item, tag, tool kind or stat that a mod defines?
  A default counts: leave the feature off unless the data asks for it.
  `src/engine_names.rs` tests for ids, and for bare tags, tool kinds and
  stats, and lists the engine's own words.
- Is a gameplay number, or any text or look a player sees, a constant? Put
  it in the definition it belongs to.
- Does the engine react to something scripts can't see, or do something they
  can't ask for? Add the hook or the call with the feature.
- Is a new format more general than two real cases need? Make it smaller.
- Does the content editor handle the change? A change to a mod format or the
  script API isn't done until it does:
  - Its forms, file list and buttons to add a file come from core's
    `content/schema.rs` and `content/kind.rs` (`DefKind::ALL`), so new
    fields and kinds show up by themselves, with a field's doc comment as
    its help. A type read in several forms doesn't: list its forms and
    their help in `schema_forms!`. Check that a new field can be added,
    set, removed and saved, above all in a shape the forms haven't met.
  - Mark a field that names other files `x-ref` (a map whose keys do,
    `x-ref-keys`), or the editor can't offer, open or rename what it names.
  - List a new hook of blocks or items in new scripts' template
    (`script_template` in `crates/defaria_editor/src/editor.rs`).
  - Its previews use the client's own `block_texture`, `MeshingPlugin` and
    voxel material: after changing those, look at one
    (`scenarios/editor/preview.txt`).
  - Its tests open, write and check every file of both mods folders, so give
    a new field or kind a use in the test mods.

If something must stay in Rust for now, say so in `docs/decisions.md`, with
what should replace it.

## Commands

| Task | Command |
|---|---|
| Build | `cargo build` |
| Tests, but the end-to-end ones | `cargo quick-test` |
| Every test | `cargo nextest run --workspace` |
| Lint (must be clean) | `cargo clippy --all-targets -- -D warnings` |
| Format | `cargo fmt` |
| Play a scripted scenario, no window | `cargo headless <script> [--mods FOLDER]` |
| Run a dedicated server, no window | `cargo server [--port N] [--world DIR] [--radius N] [--simulation N] [--data DIR] [--mods FOLDER]` |
| Check a mods folder, no window | `cargo content-check [--mods FOLDER]` |
| JSON Schema of the mod formats | `cargo content-schema [FOLDER]` |
| Content editor, headless (a copy of the mods) | `cargo editor --headless <script> [--mods FOLDER]` |
| Shipping build | `cargo dist` |

`cargo run`, `cargo play`, `cargo play-optimized` and `cargo shot` open the
game window, and `cargo editor` without `--headless` the content editor's.
They're for the user; see "Don't open the game window" below.

Before you finish, run `cargo fmt`, `cargo clippy --all-targets -- -D warnings`
and `cargo quick-test`, this one before pushing to `main` too. CI runs the
same checks, every test included, plus clippy with `--no-default-features`
and scenarios.

`cargo quick-test` (an alias in `.cargo/config.toml`, run by
`cargo-nextest`) runs every test but the end-to-end ones that play the
whole game: those in `src/headless/tests/` and the headless commands' own
(`headless::world_commands::tests`). They take most of a full run, and
rarely fail, so CI catches what slips by. It keeps the check that every
scenario parses. When a change touches what an end-to-end test covers,
run those too, by name: `cargo nextest run -p defaria headless::tests::light`.
Run them all with `cargo nextest run --workspace`, which is quicker than
`cargo test` (each test is its own process, so the cores stay busy).

## Build rules (these keep rebuilds at ~2s instead of ~10 min)

- Don't run `cargo clean` and don't delete `target/`.
- Don't change `rust-toolchain.toml`, the Bevy version, Bevy features or the
  `[profile.*]` sections unless the task is specifically about that. Each of
  these forces a full Bevy rebuild.
- Use the plain commands above. The `dev` feature (dynamic linking, hot
  reload, BRP) is on by default so every command shares one compiled Bevy.
  Don't add `--release` or `--no-default-features` while iterating; that builds
  a second copy of Bevy.
- A build you prepare for the user to playtest is a dev build (`cargo build`,
  which `cargo play` then runs), unless they're judging performance or
  smoothness. Only then is it the optimized one that `cargo play-optimized`
  runs (`cargo build --release --no-default-features`).
- `[profile.ci]` (Bevy at opt-level 1, no debug info) is for CI only. Don't
  use `--profile ci` locally; it builds another copy of Bevy.
- If cargo prints `Blocking waiting for file lock`, another build is using this
  checkout. Wait for it; don't kill it.
- Every checkout builds into its own `target/`. Never share one between
  worktrees (`CARGO_TARGET_DIR`, or `target-dir` in a `.cargo/config.toml`):
  cargo names the game's artifacts the same in every checkout and decides
  they're fresh by mtimes alone, so tests and headless runs in one worktree
  would run another worktree's code. Before the first build in a new
  worktree, run `scripts/seed-worktree-target.sh` to reuse compiled
  dependencies, on macOS or Linux. T3 Code runs it when it creates a
  worktree, and so does Nimis on a computer where the project's setup script
  is set (the README has the command). If there's no `target/debug`, neither
  did, so run it yourself. After changing the script, run
  `scripts/test_seed_worktree_target.py`, which CI doesn't.
- After adding, removing or updating a dependency (anything that changes
  `Cargo.lock`, or Bevy's features), run
  `scripts/seed-worktree-target.sh --save` yourself once `cargo quick-test` and
  `cargo clippy --all-targets -- -D warnings` have built it, without being
  asked. That adds the new dependencies to the seed, so other worktrees
  don't each compile them (about 10 minutes for a new Bevy). Saving only
  adds, so it's safe on a branch that hasn't merged yet.

## Don't open the game window

Don't launch the game window yourself: no `cargo run`, `cargo play`,
`cargo play-optimized`, `cargo shot` or `--screenshot` runs. The user plays
the game and judges how it feels. Only open the window when the user
explicitly asks. Use headless mode (below) to see the game instead.

Likewise, leave the user's saved worlds alone: don't read, write or delete
anything in `~/Library/Application Support/Defaria` (see
`docs/world-format.md`), which also holds the install's key
(`identity.pem`) and saved servers (`servers.json5`). Headless runs and tests keep their
worlds in memory or in folders they're given, and their identity in a
temporary data folder (`--data` gives another) or in memory.

## Verifying changes

Every change gets both kinds of check:

- **Tests** for everything that can be checked in code and gives the same
  answer every run: game logic, math, parsing, state changes, input handling.
  If a behaviour can be asserted, assert it in a test rather than eyeballing it.
- **The headless runner** for everything you have to see or measure: how the
  game looks, UI layout, whether a feature feels right in motion, and
  performance. Run it after any visible change and look at the screenshots
  before you finish.

The headless runner is part of the codebase, not a fixed tool. When a check
needs something it can't do yet (benchmarking frame times, UI interaction, new
input types, new kinds of output), extend the runner in `src/headless/`,
document the new command at the top of `src/headless.rs`, and add a test for
it. Keep `scenarios/` working when the game
changes.

1. **Logic:** write headless tests. Build an `App` with `MinimalPlugins`, add
   only the systems under test, step time with
   `TimeUpdateStrategy::ManualDuration`, and call `app.update()`. See the tests
   in `crates/defaria_client/src/fly_camera.rs`, and in `crates/defaria_core/src/player.rs` for systems in
   `FixedUpdate`. `Time<Virtual>` clamps each step to 250ms, so keep manual
   steps below that. Build the usual setups from `crates/defaria_core/src/testing.rs`
   and `crates/defaria_server/src/testing.rs` rather
   than copying them: `world_app` (the server's: the world streaming around a loader,
   with the feature's plugins added, then `build()`, which waits for it to
   `settle`), `patch_app` (the server's: the fixed test patch of terrain), `chunk_app`
   or `ChunkMapPlugin` with `insert_chunk` (chunks spawned by hand), and
   `test_content`/`test_mods` (the test mods plus a `test` mod). When a
   plugin these add starts needing something, add it there once.
   Tests play the test mods (`assets/test-mods/`: the `fixture` mod, a
   frozen copy of the old base game), never the base game, so curating
   the game's content never breaks them; see "Tests and the test mods" in
   `docs/modding.md`. Test apps load them on their own (`ModsFolder`).
2. **Gameplay and visuals:** write a scenario script and run
   `cargo headless <script>`. It runs the whole game with no window, rendering
   offscreen, feeds it the script's input at a fixed 60 fps, and exits when the
   script ends. `screenshot` saves PNGs you can open; `inspect` prints
   components to stdout. Example (`scenarios/fly-around.txt`):
   ```text
   wait 5
   camera 64 56 92 0 -37.9  # the player's eyes here, flying
   hold MouseLeft 1      # lock the cursor
   hold KeyW 60          # fly forward for one second
   mouse 150 0           # turn right
   wait 1
   screenshot target/scenarios/fly-around/after.png
   inspect FlyCamera     # a component or resource, short or full name
   ```
   A scenario that checks an engine feature starts with `mods test-mods`,
   so it plays the test mods (`fixture:` blocks and items), not the base
   game, whose content changes; one that looks at the base game itself
   (its terrain, menus, art) leaves the line out. `--mods <folder>` does
   the same for any run. A `planet <id>` line after it plays another of
   the mods' planets (`planet fixture:masses`).
   Commands: `wait`, `press`, `release`, `hold`, `mouse`, `screenshot`,
   `grain` (a texture-noise number for the frame; lower is smoother, and only
   comparable between runs with the same view and art), `inspect`, `fill`
   (set a box of voxels to a block, to build a test scene), `cursor` and
   `scroll` (point at and wheel over UI, such as the inventory; they drive
   Bevy's picking as a real mouse does), `point` and `click` (the same, on
   whatever says some words on screen, such as a button or an item's slot:
   use these rather than `cursor`, whose pixels go stale), `type` (type text into whatever
   has the keyboard, such as a text field), `pour` (put an amount of a
   fluid in a voxel) and `fluids` (each fluid's total in a fixed box, or
   the chunks the camera's position loads, and in pipes and tanks, so two
   counts compare; how much of it is active; what the sea gave, took
   in and holds; and what was lost to blocks placed into it, to
   reactions and to evaporation), `network`
   (the network the conduit at a voxel is part of: kind, size, frozen or
   running, its ports and their roles, on an energy network what it
   stored, produced and consumed, and what a fluid network holds),
   `put` (put items in a machine's slot group or fluid in its tank, as a
   tube or pipe would), `hotbar` (put an item, such as `wrench`, or `none`, in a
   hotbar slot and in hand), `give` (put items in the player's
   inventory, a fluid container filled if a fluid is named), `drop` (put items in the
   world as a dropped item), `camera` (put the
   camera, the player's eyes, at a position and angle; the player stops
   there, flying), `timing` (mean, 95th percentile and worst wall-clock
   frame time since the last `timing`, for performance comparisons, and
   how many voxels the `fill`s since then changed and how long they took),
   `systems` (the busiest frame since the last `systems`, broken down by
   the CPU time of each system in it, distant land generation and meshing
   tasks on their workers, the render world's and the integrated
   server's too, then the slowest frame by wall-clock time, broken down
   by each system's wall-clock time) and
   `profile` (the spread of the frame times and the server's tick times,
   and where the slowest few went, by area and system, as the game's own
   profiler has them, in a run with `--server-thread` too; `profile save
   <path>` writes its recording) and
   `settle` (wait for the world around the camera to load and clear of fog,
   after a `camera` jump somewhere new, and print how many frames and
   seconds that took) and `reload-mods` (load the mods folder again and
   restart the world with it, as editing a mod does in the windowed
   game; needs `--world`) and `memory` (what the loaded chunks hold: how many,
   how many are one block or light throughout, the bytes of their blocks,
   light, fluid and meshes, what the meshes sent the GPU (bytes a face
   and a chunk), how many chunks of one value are still kept
   dense, how many are drawn or hidden behind terrain, and the
   distant land's tiles, meshes and vertices) and `sounds`
   (the sounds that would have played since the last `sounds`: headless
   runs play none) and `gallery` (open the widget gallery) and `lookups` (time reading every voxel in a box of at
   most 256³ by world position, through a `ChunkReader` and a chunk at a time) and `random-ticks` (pick more
   voxels a chunk for random ticks, so scripted blocks grow or spread
   quickly enough to watch) and `joined` (wait until joining a server is
   done, and print how it went) and `connect-timeout` (how long a server
   being joined has to answer) and `loader` (keep a patch of chunks loaded and running, undrawn,
   as a chunk loader does) and `player-light` (a light in the
   player's hand, apart from the item it holds, whose light
   (its own, or its block's) the hand gives off too) and `light` (a dynamic light anywhere, to
   see its shadows from elsewhere) and `command <line>` (any server
   command, a mod's own too). `fill`, `pour`, `put`, `hotbar`, `give`, `drop`,
   `random-ticks`, `evaporation`, `fluids`, `network`, `time`, `weather`, `planet`, `health`, `stat`, `quests`, `quest`, `clues` and `clue` (and `tp`,
   `save`, `list`, ...) are server commands
   (`defaria_server::command`): the runner sends each to the server as
   a player typing `/fill ...` would, a failure fails the run, and a
   report prints when its answer arrives, the next frame. The full
   format is documented at the top of `src/headless.rs`. The world loads around the camera in the background;
   the script starts once the first view has loaded. Headless runs play a
   world kept in memory, so every run starts the same; add `--world <folder>`
   to play and save one on disk (put it in your scratch directory). Commands between two
   `wait`s run on the same frame, so put a `wait 1` after a `screenshot`
   before input meant to come after it. A rendered run fails if a shader
   fails to compile.
   Keys are `KeyCode` names; mouse buttons are `MouseLeft`/`MouseRight`/
   `MouseMiddle`. Add `--no-render` to run without a GPU (`screenshot` and
   `grain` are skipped), `--simulation <chunks>` to run the world only
   that far around the player, and `--radius <chunks>` to load a smaller world
   (the default is 16); CI runs the scenarios in `scenarios/` that way,
   with `--radius 4`, so they must keep working with a small world.
   `--far <levels>` draws that many levels of distant land (none by
   default, as the player's settings have it), for screenshots and
   measuring what it costs; a scenario's `distant-land <levels>` does
   the same from that line on.
   `--size <width>x<height>` renders frames bigger than 1280×720. Write screenshots under `target/`. Keep reusable scenarios in
   `scenarios/`; put one-off ones in your scratch directory.

   **Don't run every scenario locally to check they pass.** CI runs them
   all, unrendered, on every push to `main`; rendering all of them
   locally takes 15 minutes or more. On a pull request it runs only those
   the pull request adds or changes and the content editor's, or all of them
   if it changes the headless runner or CI (`scripts/ci-scenarios.sh`). So
   when a change could break other scenarios (a command, a menu, a block
   they build with), run those yourself with `--no-render --radius 4`, and
   if `main`'s run fails after a merge, fix it. `cargo quick-test` also parses every scenario and checks the blocks
   its `fill`s name, which catches the usual breakage (a renamed block).
   Locally, render only the scenarios whose output your change affects,
   to look at their screenshots or put them in a PR.
3. **End-to-end tests:** the same scripts run inside the tests with no GPU
   (screenshots are skipped there). `cargo quick-test` leaves these out;
   run the ones for what you changed by name, and leave the rest to CI. Build the app with
   `headless::default_plugins(false)`, `GamePlugin` and `HeadlessPlugin`, step it
   until it exits, then assert on the world. See
   `script_drives_the_fly_camera` in `src/headless/tests.rs` (a feature's
   tests through the whole game go in `src/headless/tests/`, the only
   crate with `GamePlugin`); `headless::test_game`
   builds that app (loading a smaller world) and `headless::settle` steps it
   until the world has loaded. Once a test calls `settle` or `run_more`,
   a script ending no longer exits the game (which would stop its server
   and leave the world); a test that waits for the exit doesn't call them. The app is the client;
   `headless::server(&mut app)` and `server_world(&app)` are the server's
   world, which is where to read (or change) block entities, networks,
   fluid flow, scripts and the player's inventory (the client's copy of
   the inventory is replaced by the server's). CI has no GPU, so tests must use
   `rendering: false`.
4. **Live state:** if the user has the game running and asks you to inspect
   it, the Bevy Remote Protocol listens on `127.0.0.1:15702` (or `BRP_PORT`).
   Example:
   ```sh
   curl -s localhost:15702 -d '{"jsonrpc":"2.0","id":1,"method":"world.query","params":{"data":{"components":["defaria_client::fly_camera::FlyCamera"]}}}'
   ```
   Components only show up in BRP and `inspect` if they derive `Reflect` with
   `#[reflect(Component)]`.

## Screenshots in pull requests

When a PR changes anything you can see, its description shows it:

1. Pick the one to four screenshots that best show the change, from the
   scenarios you ran. When the change is an improvement, include a before and
   after pair of the same view: run the scenario on the base branch in a
   scratch worktree that shares the target directory (see
   `.claude/skills/review-loop/references/reviewer-brief.md` for the
   commands).
2. Copy them somewhere temporary, with names that say what they show
   (`close-up.png`, `far-view-before.png`). The name becomes the alt text.
3. Upload them, which prints Markdown image links:
   ```sh
   scripts/pr-screenshots.sh <pr-number> <image.png>...
   ```
   The script commits the images to the `rigidity/pr-screenshots` branch and
   links them by commit. It doesn't touch your working tree or your branch.
4. Add a `## Screenshots` section to the PR description, with a line for each
   image saying what it shows and which scenario made it.

When a later push changes what's visible, upload new screenshots and update
the section.

## Issues and the roadmap

Planned work is tracked in issues, grouped under epics (an issue labelled
`epic`, with the work as its sub-issues), and ordered in the roadmap
project: https://github.com/users/Rigidity/projects/3. Keep the project in
step with the work, using `scripts/roadmap.sh` (needs the `project` scope:
`gh auth refresh -h github.com -s project`):

- **Every open issue is in the project, in priority order,** except epics,
  which stay out (each item's Parent issue shows its epic). The Order field
  is the priority: work goes in increasing order, so an issue goes after the
  work it needs and before the work that builds on it, and work in progress
  sits with the rest of its epic.
- **Filing an issue:** add it to the project where it belongs in the order,
  with `scripts/roadmap.sh add <issue> <order>` (`list` shows the order;
  `7.5` goes between 7 and 8). Put it under its epic if it has one, or
  start an epic when it begins a new group of work. In Claude Code, a hook
  (`.claude/hooks/roadmap-reminder.sh`) reminds you after `gh issue create`.
  The project's own auto-add workflow can add sub-issues without an Order;
  give them one.
- **Labels:** give every issue the labels that fit it from `gh label list`:
  the areas it touches (`rendering`, `ui`, `world` and so on), `enhancement`
  or `refactor`, and the flags (`mod-format`, `save-format`, `art`,
  `needs-decision`). If an issue needs a label that doesn't exist yet,
  because it starts a new area or needs a new flag, create it with
  `gh label create <name> --color <hex> --description <what it's for>`
  rather than leaving the issue without one.
- **Checking:** `scripts/roadmap.sh check` lists open issues missing from
  the project, items with no Order, epics in the project, Orders that two
  items share and open epics with every sub-issue closed, and fails if
  there are any. Run it after filing, closing
  or reordering issues, and fix what it reports.
- **Starting work on an issue:** `scripts/roadmap.sh status <issue> doing`.
- **Finishing:** say `Closes #<issue>` in the PR description, so merging
  closes the issue, and the project marks it Done on its own. Work that
  ends without a merged PR: close the issue, or set it back with
  `status <issue> todo` if it's left unfinished.
- **Epics close on their own:** when an issue closes and every sub-issue of
  its epic is closed, `.github/workflows/close-finished-epics.yml` closes
  the epic (`scripts/close-finished-epics.sh`). Adding work to a closed
  epic: reopen it with `gh issue reopen <epic>`.
- **Changing the plan:** when priorities change, or an issue turns out to
  depend on another, move it with `scripts/roadmap.sh order <issue> <order>`.

## Reviewed PRs

When asked to take work through review ("with reviews", "drive this to
completion", "review until clean"), follow `.claude/skills/review-loop/`. It
runs rounds of code review and headless playtesting, fixes what they find, and
ends in a PR. Agents other than Claude Code can read `SKILL.md` there and
follow it directly.

## Music

Before making or replacing a track, read [Making music for Defaria](docs/music.md).
It covers the approved sound, an example Sound request, mixing, private
masters and in-game checks. Choose a musical character for each planet.

## Art

Start by looking at the closest examples in the game. What should a
player recognize at a glance? Keep the shape or pattern that communicates
that identity. Change the details that communicate the difference. Apply
this to all game and editor visuals, including prototypes and playtests.

- **Same object, different material or color.** Follow the family's
  existing design and use its palette or material slots. Osmar chunks,
  ingots, dust and tools should look like their counterparts in other
  metals. A new material alone doesn't call for an image override.
- **Different things players need to tell apart.** Give them distinct
  silhouettes, patterns or motion that survive a change of lighting.
  Osmar needs its own ore pattern in rock. Soot Cap and Bittercap need
  different growth shapes. Acid needs its own surface and animation.
  Recoloring or retiming another subject's art isn't enough.
- **Shared parts.** Reuse an identical casing, control or other component.
  Give different machines recognizable working parts. A block can use
  its own art for its inventory icon.

Check each use separately. A shared category alone doesn't justify
reuse, and a different name alone doesn't justify new art. Compare
related visuals side by side in context before handing off.

When new art is needed, choose unused art from the Defaria art repo or
generate it with Retro Diffusion. Check the source against `scripts/layers/`,
`assets/mods/defaria/images/SOURCES.md` and the actual texture and UI
references. Check every layer and frame, including indirect references.
If neither source is available, report the gap instead of substituting
unrelated art.

Match the game's art style. Before generating art, compare similar sprites
at native resolution and in play. Match their scale, detail and contrast.
Design plants and fungi for their world model from the first draft. When
selecting or prompting for art, ask for a natural upright side view, fine
tapering stems, varied heights, irregular contours and clear gaps between
leaves or caps. Reject chunky silhouettes, solid domes on thick trunks,
heavy outlines, mirrored branches and oversized inventory-style icons.

On `cross` and `low_cross`, root the main stem at the bottom center and
grow upward along the planes' intersection. Keep the leading tip, bloom
or cap above the root. Vary smaller shoots and leaves off axis. Leave
enough air around them that the second plane doesn't fill the gaps.
Before putting a draft into play, inspect the 16×16 silhouette and render
it in a patch from the front and diagonally at walking distance. If it
looks bulky, splits into two leaning plants or floats, revise it first.

Block textures are 16×16 grayscale layer images (or vertical strips of
16×16 animation frames) in a mod's `images/` folder
(the base game's are in `assets/mods/defaria/images/`), colored by material
palettes and stacked at runtime as the mod's texture files say
(`crates/defaria_client/src/block_texture.rs`). Layers use only the 8 gray levels that `cargo test`
checks for. Record where each of the base game's images came from in
`assets/mods/defaria/images/SOURCES.md`.

Color images, such as the drafts in the art repo (`~/Documents/defaria-art`),
become layers with `scripts/split-layers.py`: it splits an image by color
into a layer per material and gives each the gray levels. An image's
settings, with any pixels corrected by hand, are in
`scripts/layers/<name>.json`, so change those and run it again rather than
editing the layers it writes. For a new image:

1. `scripts/split-layers.py --colors <image.png>` prints its colors, to
   pick a few of each material's from.
2. Write `scripts/layers/<name>.json` (the format is at the top of the
   script), and correct it until `scripts/split-layers.py --show <name>`
   prints the split you want.
3. `scripts/split-layers.py <name>` writes the layers. Look at them in the
   game, in several materials, with a scenario such as
   `scenarios/tool-art.txt`.

`--check` says whether the layers still match their settings. After
changing the script, run `scripts/test_split_layers.py`, which CI doesn't.

## Content and mods

Blocks, items, models, textures and materials are data, not code: JSON5
files in mod folders under `assets/mods/`, loaded by `crates/defaria_core/src/content.rs` into
the `Content` resource. The base game is the `defaria` mod. To add or
change a block, edit or add files there rather than Rust. The formats are
documented in `docs/modding.md`; keep that file, the serde types in
`crates/defaria_core/src/content/schema.rs` and the base mod in step. Chunks store
`BlockState`s, which index `Content::states`; look blocks up by id
(`content.default_state("defaria:stone")`), and in tests use
`content::fixture()` and `content::block("stone")` (the test mods'
`fixture:stone`). The engine names no block or item: what the terrain is
made of and what a new player starts with are data too (`planets/`,
`features/`, `kits/`), and server commands take a block with no mod to be the first
mod's that has one so named. Content the base game doesn't have yet
belongs in the test mods, not in the base game, unless the user asks for
it there. Content the user wants to try out first is a mod in
`assets/trial-mods/`, on top of the live base game ("Trial mods" in
`docs/modding.md`): a change to the base game can break it.

Mods hot reload in the windowed game's dev builds (`src/mod_reload.rs`):
images and scripts reload through the asset server, and any other change
to a mod loads the content again and restarts the world in single
player, which comes back from its save under the new numbering. So
nothing needs to handle `Content` changing under a running world;
headless runs can reload with `reload-mods`.

A mod's `side` (`both`, `server` or `client`, in `mod.json5`) says where
it loads in multiplayer; only `both` mods may define anything
(`content::load::check_side`). A server sends its `both` mods to the
clients that join (`src/mod_transfer.rs`), which play with the content
built from exactly those, and their own again after
(`defaria_client::content_swap`). So code reading `Content` on the
client must cope with it being replaced between worlds: read it as it
goes, or rebuild what's cached from it when it changes.

## Conventions

- The game never uses function keys (F1 and up) for anything, developer
  tools included. Bind gameplay actions to letters, digits and the like
  (C switches creative and survival, E opens the inventory). Open a
  developer tool from the settings, as the frame profiler is, or with a
  command-line flag or a scenario's command, as the widget gallery is
  (`gallery`).
  Gameplay reads its keys and buttons through `input::actions::Actions`
  (`actions.just_pressed(Action::Inventory)`), never `ButtonInput`
  directly, so the player can rebind them on the Controls screen
  (`controls_screen`, from the pause menu; saved in `settings.json5`). A
  new gameplay key is a new `Action` with its default in
  `defaria_core::settings::bindings`. Escape and the UI's own keys
  (Enter, Shift-click, the wheel) aren't actions.

- Breaking changes are fine at this stage: to the mod file formats, the
  save formats, saved worlds, Rust APIs, anything. Don't add backwards
  compatibility, migrations, defaults or fallbacks just to keep old files,
  worlds or code working; change them, and bump a format's version if it
  has one.

- Derive `Reflect` and add `#[reflect(Component)]` on gameplay components.
- Keep systems small and give each one a single job. Prefer events, messages
  and observers over systems that reach into many unrelated queries.
- Clippy's `type_complexity` and `too_many_arguments` are allowed project-wide,
  because Bevy queries trip them. Fix every other warning.

## Code layout

The code is a Cargo workspace of five crates:

- **`defaria_core`** (`crates/defaria_core/`): what both sides know.
  Content and mods, the world's chunks and `Voxels`, physics and the
  player model (`player::step`, which the client predicts by), the
  protocol (`net`) and replication's types, and what the client is sent
  (inventories, the hotbar, game modes, machines' parts, a recipe's
  progress, `ChunkLight`), with the rules a client predicts by
  (`block_edit::placing_for`), and the script runtime both sides run
  mods' scripts in (`script`). Nothing in it draws, shows UI or reads
  the keyboard or mouse: gameplay acts on a player's intents
  (`Controls`, `UseAction`, `Mining::holding`, the active slot), so it
  works the same for any player.
- **`defaria_server`** (`crates/defaria_server/`): what only the server
  app runs. Terrain, streaming and saving, light propagation, fluid
  flow, networks and their solvers, machines' and recipes' logic,
  the gameplay script hooks and what scripts change, mining, placing, support, the wrench,
  every player's connection (`server`), chat (`chat`) and server
  commands (`command`). A module named as one in core
  (`light`, `streaming`, `save`, `fluid`, `machine`, `recipe`,
  `mining`, `block_edit`, `block_entity`, `game_mode`, `inventory`,
  `fluid_container`) has that one's systems; the types stay in core,
  and the server module imports them, never re-exports them.
- **`defaria_client`** (`crates/defaria_client/`): how the game is shown
  and played. Meshing and materials, the camera and fog, the UI and its
  screens, `input`, which turns the keys and mouse into the local
  player's intents, and the client's script hooks (`script`).
- **`defaria_editor`** (`crates/defaria_editor/`): the content editor,
  `EditorPlugin`, drawn with egui (`bevy_egui`): mods' definition files
  as forms built from their JSON Schema (`schema.rs`, `form.rs`), the
  files and their undo histories (`editor.rs`, `project.rs`), the
  loader's check of the files as edited (`check.rs`), the table that
  compares and changes their numbers (`balance.rs`; its columns are listed in
  `balance/table/groups.rs`, so add a new field worth comparing there), the references
  between files (`refs.rs`: what a field marked `x-ref`, or a map's
  keys marked `x-ref-keys`, in core's `schema.rs` names; mark new
  reference fields so), the pixel editor
  (`image.rs` the image, `pixels.rs` its UI), previews drawn by the
  client's own `block_texture` (`preview.rs`), the 3D preview of a
  block, drawn by the client's own `MeshingPlugin` and voxel material
  into an image (`preview3d.rs`), the script editor (`code.rs`; the
  check loads the scripts on both sides, so their load errors show at
  their lines), saving (`write.rs` and
  `write/patch.rs`, which keeps comments) and its headless script runner (`headless.rs`,
  documented at its top; `outside <json5>` changes the open form on disk
  in the temporary copy; scenarios in `scenarios/editor/`). It depends
  on core and the client, for drawing as the game draws.
- **`defaria`** (the root: `src/`): the one binary. `GamePlugin`, headless
  mode, dev tools, and the end-to-end tests that need the whole game.

The client and the server each depend on core and never on each other
(the client's tests excepted: they dev-depend on the server to run its
systems beside the client's); the compiler enforces that. When a type
both sides need has systems only the server runs, keep the type in core
and put the systems in the server's module of the same name.

The game runs as a server and a client, even in single player: two Bevy
apps in one process (see "Multiplayer" in `docs/decisions.md`).
`ServerPlugin` (in `src/lib.rs`) is the server app: the world, its
simulation, scripts, saving, and every player's connection
(`defaria_server::server`). `ClientPlugin` is the client app: drawing the
chunks the server sends (copies, in its own `ChunkMap`), the UI, and the
local player, which the client moves and whose intents it sends
(`defaria_client::net`). `IntegratedServerPlugin` (`src/integrated.rs`)
starts the server app and runs it: on a thread of its own in the
windowed game (`ServerThread`), or stepped at the end of each client
frame in headless runs and tests, which keeps them deterministic
(`cargo headless --server-thread` measures frame times the windowed
game's way); the messages between them are `defaria_core::net`. So:

- Game state changes on the server. A client feature that changes
  anything (moving items, the game mode) sends a request: write a
  `net::ToServer` message, and read what the server says back from
  `net::FromServer` (as the machine screen does).
- Gameplay systems act on any `Player`, not the `LocalPlayer`, which is
  the client's own.
- What happens on a click shows the next frame: the server acts on it at
  the end of the frame, the client sees the result at the start of the
  next.
- Multiplayer: `cargo server` runs a dedicated server (`src/dedicated.rs`;
  its standard input takes server commands, such as `stop` to save and
  stop it), and `--connect <host:port>` plays on
  one instead of starting a server (windowed or headless:
  `cargo headless <script> --connect 127.0.0.1:25575`), as joining from
  the Multiplayer screen does: in the background, from the menu
  (`src/connecting.rs`), playing once it's done. The messages
  cross the network as bytes over QUIC (`src/quic.rs`); a server and
  clients in one test are `headless::test_multiplayer` (in memory;
  `test_multiplayer_over` with `Conditions` delays the messages a number
  of frames and loses a share of those that may be lost, the same every
  run, and round-trips each through the codec) or a
  `quic::listen` the server takes clients from
  (`dedicated::take_clients_from`). Every message type derives serde;
  `net::encode`/`decode` round-trip them. Give a scenario's server a
  world folder in your scratch directory, never the default
  `server-world`, and give `cargo server` a `--data` folder there too.
- Joining a server takes its mods: after the hello, the server lists its
  `both` mods, the client fetches those it lacks (into the data folder's
  `mod-cache/`), builds `Content` from them and says its fingerprint,
  which the server checks before welcoming it (`src/quic.rs`,
  `src/mod_transfer.rs`). `quic::listen` takes a `mod_transfer::Offer`
  and `quic::connect` a `mod_transfer::Library`, and returns the
  content to play with; `integrated` swaps it in.
- Players are who their keys say (`src/identity.rs`): each install's
  key pair, in its data folder, is its TLS client certificate, and a
  player's id (`defaria_core::identity::PlayerId`, a component on the
  server's player) is the key's hash, read from the handshake; single
  player uses the install's own. A player joins as a
  `server::Joining` (id, name, link). Clients keep their saved servers
  and the servers' key fingerprints in `servers.json5`
  (`defaria_core::server_list`) and refuse a changed key. Players are
  saved by id in the world's `players/<id>.json5`
  (`crates/defaria_server/src/inventory/player.rs`).
- The client moves its own player at once and the server checks it: the
  client sends its inputs, numbered, each physics step; the server steps
  the player on them with the same `player::step` and says where the
  last left it; on a difference the client takes the server's, steps
  again through the inputs since and glides to it
  (`crates/defaria_client/src/prediction.rs`,
  `crates/defaria_server/src/server/movement.rs`). Anything that moves the
  local player on the client (a scenario's `camera`) inserts
  `player::Teleported`, so the server does too. Gameplay that changes
  where a player is, on the server, needs nothing more: the client
  follows.
- A block placed shows at once: the client places it if the server would
  (`block_edit::placing_for`, `claimed_before_placing`) and keeps it over
  what the server sends until the server answers the use; a refused one
  goes (`crates/defaria_client/src/edit_prediction.rs`).
- Entities the server shows clients are marked `replication::Replicated`
  (players and dropped items now; mobs should be too, rather than a
  message of their own): each client is told of those in the chunks it
  has and sent snapshots of them, and draws them as `Replica`s a little
  behind, between snapshots
  (`crates/defaria_server/src/server/replication.rs`,
  `crates/defaria_client/src/replication.rs`). What a client draws of
  one beyond where it is goes in a component of its own, sent when it
  changes: `replication::HandLight`, the light a player's hand gives
  off, lights the world around its replica.
- The client is in a `session::GameState`: `Menu` (the main menu, the
  world list and the new world screen, `crates/defaria_client/src/menu.rs`,
  and the Multiplayer screen, `menu/multiplayer.rs`) or `Playing` a
  world. Joining a server happens in `Menu`: the screen sends a
  `connecting::Connect` and shows the `connecting::ConnectStatus`, which
  `src/connecting.rs` keeps up to date as it connects in the background,
  and it enters `Playing` once it's done. The windowed game starts at the menu
  (`StartAtMenu`); headless runs and tests start playing. What belongs
  to the world on the client (its chunks, the local player) has
  `DespawnOnExit(GameState::Playing)`; the integrated server starts on
  entering `Playing` (with the world in `WorldFolder`, or one in memory)
  and saves and goes on leaving it. Escape opens the pause menu
  (`crates/defaria_client/src/pause.rs`), which pauses a server in the
  game's own process (`server::PauseWithPlayers`). A screen opened from
  it or the main menu (settings, controls) is a `pause::SubMenu`: still
  paused, and closing it goes back there.

Each crate's `dev` feature turns on the same Bevy features, so building
or testing any crate on its own (`cargo test -p defaria_core`) shares
the one compiled Bevy; keep them identical. Tests in one crate use
another's test helpers through its `test-support` feature (core's
`testing`, `content::base` and the like; the server's `testing`; the
client's `meshing::testing`): mark helpers other crates use
`#[cfg(any(test, feature = "test-support"))]`. Tests run in their own
crate's folder, so find `assets/` with `content::assets_dir()` or
`mods_dir()` (`.cargo/config.toml` sets `BEVY_ASSET_ROOT`), not a
relative path.

- `src/main.rs`: CLI flags and `App` setup only.
- `src/lib.rs`: `GamePlugin`, `ClientPlugin` and `ServerPlugin`, which
  register one plugin per feature on each side.
- `src/planets.rs`: a world's planets, each a server app of its own
  (`Planets`, which `integrated` and `dedicated` run): who's on which,
  which run (the first always; others while they have players or chunk
  loaders), and what's shared between them (the time, mods' `storage`,
  chat, pausing). A planet's app plays the planet in its `PlanetToPlay`,
  saved in the world's `planets/<id>/`; `defaria_server::planet` sends a
  player off to another (`Departures`, which the `planet` command fills)
  and takes them in (`Arrivals`). So a server app is one planet: what's
  the world's (players' files, `ops.json5`, `storage.json5`, the time)
  is read and written by each, kept in step by `Planets`.
- `src/signals.rs`: `SIGTERM` and `SIGHUP` exiting the windowed game and a
  dedicated server as their own ways out do, so the world is saved.
- `src/integrated.rs`: the server in the game's own process, unless the
  client plays on a remote one (`connecting::RemoteServer`, joined in the
  background by `src/connecting.rs`, its key checked against the saved
  servers, `defaria_core::server_list`). `src/server.rs` builds a server
  app; `src/dedicated.rs` runs one on its own; `src/quic.rs` is the
  network; `src/identity.rs` the install's key and name
  (`LocalIdentity`; the data folder is `save::DataFolder`);
  `src/mod_transfer.rs` the mods a server sends and
  the client's cache of them (`Offer`, `Library`, `Package`).
  `crates/defaria_client/src/content_swap.rs` puts other content in
  place on the client (the block texture, icons and scripts with it).
  `src/mod_reload.rs` hot reloads the mods (watched by
  `defaria_core::content::watch`), restarting the world with them.
- `crates/defaria_core/src/net.rs`: the messages between server and
  client, and the link in memory that carries them.
  `crates/defaria_server/src/server.rs`: the server's side: each client a
  player with a `Connection`, its inputs and intents applied, and the
  chunks in its range, its state, the entities it sees and its open
  machine sent.
  `crates/defaria_client/src/net.rs`: the client's side: the chunks
  spawned, changed and dropped, the player's state applied, and its
  uses, mining and hotbar sent.
- Chat and commands: T opens the chat line (a slash opens it with `/` typed)
  (`crates/defaria_client/src/chat.rs`), which sends what's typed as
  `ClientMessage::Chat`, or a line starting with `/` as
  `ClientMessage::Command`, and shows the `ServerMessage::Chat` lines and
  `CommandReply`s that come back. `crates/defaria_server/src/chat.rs`
  passes chat on to everyone, limited and cleaned
  (`defaria_core::chat`); `crates/defaria_server/src/command.rs` (and
  `command/`) parses and runs server commands, from players, the
  console (`command::Console`, which `dedicated` feeds from standard
  input) and headless scenarios alike: `parse.rs` the one parser,
  `scene.rs` the scene-building ones (`fill`, `give`, `tp`, ...),
  `report.rs` `fluids` and `network`, `ops.rs` who may (`Host`, the
  world's `ops.json5` as `Operators`). A new command goes there, not
  in the headless runner.
- `crates/<crate>/src/<feature>.rs` (or a folder): one plugin per
  gameplay feature, with its components, systems and tests, in the crate
  it belongs to (what both sides need in core, what only the server runs
  in the server; drawing, UI and input in the client). Put new features in new modules so parallel work doesn't
  collide. Touch `lib.rs` only to register the plugin.
- `src/devtools.rs`: CLI flags, windowed screenshot mode and BRP.
- `src/editor.rs`: the `editor` subcommand, which opens the content
  editor in its own window, or runs it headless on a copy of the mods.
- `src/content_tools.rs`: the `content-check` and `content-schema`
  subcommands. Which folder of a mod holds which kind of file, and the
  JSON Schema of each, is `crates/defaria_core/src/content/kind.rs`
  (`DefKind`), which the loader sorts files by.
- `src/headless.rs` (and `src/headless/`): headless mode and the scenario
  script runner; the script format is documented at the top of
  `headless.rs`. `script.rs` parses scripts into `Command`s; `runner.rs`
  is `HeadlessPlugin`, which steps through them a frame at a time and
  exits when they end; `input.rs` the keys, characters and pointer
  target that simulated input uses; `world_commands.rs` the commands
  that act on this process directly (`camera`, `lookups`), `point.rs`
  finding what says some words on screen (`point`, `click`), while the
  runner sends server commands (`fill`, `give`, `fluids`, ...) to the
  server and takes their replies; `capture.rs` the offscreen
  image, screenshots, `grain`, `timing` and `inspect`; `pipelines.rs`
  failing the run on a broken shader; `memory.rs` the `memory` and
  `lookups` commands; `test_app.rs` the test helpers (`test_game`,
  `run_more`, `settle`); `tests.rs` end-to-end tests of whole scripts,
  and `tests/` the tests of each feature that need the whole game
  (`test_game`), since only this crate has `GamePlugin`.
- `crates/defaria_core/src/testing.rs`: helpers for tests (and for other
  crates' tests, through `test-support`): chunk apps, content with a
  `test` mod and a fresh folder to save in.
  `crates/defaria_server/src/testing.rs`: the world and patch apps, and
  settling streaming. They have no meshing; client tests add
  `MeshingPlugin` themselves.
- `crates/defaria_core/src/world.rs` (and `crates/defaria_core/src/world/`): the world's voxels, which
  everything else reads and writes: `Chunk` (`world/chunk.rs`, with the
  fluid amounts it keeps), `ChunkCoord`, the loaded chunks (`ChunkMap`,
  `spawn_chunk`), `Voxels` (`world/voxels.rs`) for reading and writing by
  world position, and the messages edits send (`VoxelChanged`,
  `FluidChanged`, `PropertiesUpdated`). `world/chunk_array.rs`:
  `ChunkArray`, a value per voxel of a chunk, kept as a single value
  while the chunk is one value throughout, or as a palette of its few
  values and a few bits a voxel; what `Chunk` keeps its block
  states in and `ChunkLight` its light. Writing makes it dense; chunks
  left alone for a second since they changed are compacted. A voxel of two halves (a double slab) keeps them in its chunk
  beside its state, the engine's `combined` one for their axis
  (`VoxelBlock`, `Chunk::halves_at`, `Voxels::set_block`; see
  `content/combine.rs`).
- `crates/defaria_client/src/meshing.rs` (and `crates/defaria_client/src/meshing/`): drawing chunks. Remeshing the
  ones that changed (`RemeshChunks`, `MeshTask`, `AwaitingNeighbours`) and
  showing the meshes: opaque faces on the chunk's entity, cut-out and
  translucent ones on child entities (`ChunkParts`), with the translucent
  faces sorted back to front. `meshing/build.rs` builds the meshes from a
  `Neighborhood` (culling, face shading); `meshing/packed.rs` is the
  packed 20-byte vertex they're made of, and `meshing/model_faces.rs` the
  table of every block model's faces that vertices name theirs in, built
  from `Content` and read by the shader (`voxel_material`).
  `meshing/draw_order.rs` puts see-through meshes in order in the render
  world, by the cube of land each is in (`LandCube`): chunks', distant
  land's, and what isn't land (rain, cracks, items), which a `LandSide`
  puts before or after all its cube's land.
  `meshing/connect.rs` picks the pieces each quarter of a connected
  texture's face shows from its neighbours, and
  `block_texture/connect.rs` makes those pieces as layers of the block
  texture.
- `crates/defaria_server/src/worldgen.rs` (and `crates/defaria_server/src/worldgen/`): terrain generation (`Terrain`,
  and `TerrainSettings`, the world's seed) for the world's planet
  (`content::Planet`, from `planets/`), with the land's shape and the splines it's made of,
  `worldgen/trees.rs` where trees grow and their shapes,
  `worldgen/veins.rs` the veins of ore in the rock, and
  `worldgen/pools.rs` pools of a fluid (lava, oil) sunk into the land
  or in pockets under it, closed so they're still when they load, and
  `worldgen/rocks.rs` rock formations (boulders, outcrops, spires,
  arches) standing on it.
  Only `streaming`, which runs it, uses it outside tests.
- `crates/defaria_client/src/ui.rs` (and `crates/defaria_client/src/ui/`): the UI toolkit that the HUD and screens are
  built from: the theme (`ui/theme.rs`, whose colours are the first
  `themes/` file's, `content::Theme`; never write a colour in a screen),
  screens (`UiScreen`, and the `playing` run
  condition gameplay input runs under), the pointer (Bevy's picking),
  scrolling, the font, buttons, text fields (and the `typing` run
  condition), item icons, item slots, bars and tooltips. Build new UI from these,
  in the feature's own module. A scenario's `gallery` opens a gallery of the
  widgets in dev builds (`crates/defaria_client/src/ui/gallery.rs`), for working on how they look.
  `ui/scale.rs` sizes it all to the window (`UiScale`), so lay screens out
  in at least 1280×720 of the UI's pixels, and turn window positions into
  the UI's before comparing them (`UiPointer::position` does).
- `crates/defaria_client/src/frame.rs`: the frame the inventory,
  machines, quests, the journal and the recipe book open in, one size and place for all, with its title
  and a button to close it, and two halves to fill (`frame`). What the
  player carries, always in the left one, is
  `inventory_screen::carried::carried`: sorted (the player's
  `sort_items` setting) and searched, with the picked item and its
  buttons at the bottom (the inventory screen has those on the item's page
  instead). New menus use it too. A list to pick from is made
  of `ui::pick_row`s, on the left, with what's picked on the right. What needs less, such as
  the main menu's pages and the death screen, goes in a `panel`, the
  smaller one, with its buttons in a `button_row`.
- `crates/defaria_client/src/input.rs` (and `input/`): the local player's
  keys and mouse as its intents: `movement` (WASD, jump, sneak, sprint,
  double-tap to fly, N to fly through blocks, into `Controls`), `using` (right click into a
  `UseAction`), `mining` (left click into `Mining::holding`) and
  `game_mode` (C), all read through `actions` (the player's bindings,
  `defaria_core::settings::bindings`, rebound on the Controls screen,
  `crates/defaria_client/src/controls_screen.rs`). `input/tests/`
  drives editing with the mouse end to end.
- `crates/defaria_core/src/use_action.rs`: right click as a `UseAction` on the player (a
  `Use`: the eyes, the crosshair's block, Shift), set by `input::using` and
  acted on in order of precedence by the steps of `UseStep` (putting down
  what's in hand, the wrench,
  a fluid container, a block's script, reading a block that holds a
  clue, a machine's screen, an item's script or analysing the item,
  eating food, putting on what's worn, placing), each claiming the use when it's theirs. New things
  that do something on right click add a step there, not another reader
  of the mouse.
- `crates/defaria_core/src/block_edit.rs`: what the crosshair targets
  (raycasts against block shapes) and where a placed block goes;
  `crates/defaria_server/src/block_edit.rs` places it.
  `crates/defaria_client/src/crosshair.rs`: the crosshair and the outline
  of its target. `crates/defaria_core/src/mining.rs`: how mining
  works, for both sides: hits a set time apart (`Mining`, on the
  player: whether the button's held, and the wait for the next hit), what
  one does to a block (`hit_rule`, from the tool the block's materials
  need, `State::tool`, and the one in hand, `Content::tool`).
  `crates/defaria_core/src/mending.rs`: damaged blocks mending by
  themselves, as their planet's `mending` says. Nothing runs for it: a chunk
  keeps each one's damage as it was left and when it mends from
  (`PartDamage`), and a `MendClock` works out what's left now, so read
  damage through `Voxels::damage`. `crates/defaria_server/src/mining.rs` lands them: `strike` aims
  each, scripts change it (`HitFilter`, `script/hit.rs`), and `land_hits`
  damages the block (`Voxels::hit`, kept in the world, saved, and sent
  as `ServerMessage::Damage`) or breaks it. The hit that finishes a tree
  that's felled whole (`mining/felling.rs`, by its feature's `felling`)
  queues a `Fell` instead, which scripts change (`FellFilter`,
  `script/fell.rs`) before `fell_trees` brings it down. A damaging hit is a `HitLanded`,
  which wears the tool and tires the player.
  A block the item in hand can't damage switches to the first hotbar slot
  that can (`tool_slot`, by the same `hit_rule`; one that's venting only
  if no other can), as `strike` does before judging the hit, unless the player's `switch_tools` setting is off
  (`SwitchTools`, sent as `ClientMessage::SwitchTools`); the server's pick
  reaches the client as `PlayerState::hand`.
  `crates/defaria_client/src/cracks.rs`: the crack overlays on damaged
  blocks nearby. `crates/defaria_client/src/mining_hint.rs`: what a block
  that a hit did nothing to needs, under the crosshair.
  `crates/defaria_server/src/support.rs`: blocks that need support (plants, a block's
  `support`) break when what's under them goes; `block_edit` places
  them only where they stand (`Content::supports`), and `mining` gives
  a survival player what breaks with the block mined. One with
  `drops_unsupported` leaves its drops in the world otherwise.
  `crates/defaria_core/src/durability.rs`: tools wearing out (a tool's
  `durability`, a copy's `ItemData::wear`) and being mended (a hand
  recipe's `repair`); `crates/defaria_server/src/durability.rs` wears
  the tool in hand on each hit that does damage (`HitLanded`); one worn
  through is broken (`is_broken`), which mining takes for a bare hand
  (`mining::wielded`).
  `crates/defaria_core/src/tool_parts.rs`: taking tools apart and changing
  their parts (an item's `parts`, baked in `content/item_parts.rs`), worked
  out on a copy of the inventory (`change`); `crates/defaria_server/src/tool_parts.rs`
  does what players ask (`ClientMessage::ChangeParts`), and
  `crates/defaria_client/src/inventory_screen/tool_parts.rs` lists what each
  part could be, for the page of a tool or a loose part (`carrying.rs`).
  `crates/defaria_core/src/tool_heat.rs`: tools that heat up as they work,
  hit more often hot, and vent once they overheat, such as the drill (a
  tool's `heat`): how hot each of a player's is (`ToolHeats`), which both
  sides cool, and how long the next hit takes (`pace`);
  `crates/defaria_server/src/tool_heat.rs` heats them (`HitLanded`) and
  sends it (`ServerMessage::ToolHeat`);
  `crates/defaria_client/src/tool_heat.rs` is the heat bar and what comes
  off it, as the tool's `look` and `words` have them (`content::HeatLook`).
- `crates/defaria_server/src/connections.rs`: keeps blocks' connection properties (a pipe's
  joined sides) in step with their neighbours, after edits and on chunk
  load, through `Voxels::update`. Whether a neighbour takes a connection
  is decided in one place, `Content::accepts` (`crates/defaria_core/src/content/connect.rs`).
  A conduit's faces blocked with a wrench (`BlockedFaces`, in its block
  entity) never join; `crates/defaria_server/src/wrench.rs` is the wrench.
- `crates/defaria_server/src/network.rs` (and `crates/defaria_server/src/network/`): networks of conduits (wires,
  pipes, tubes; blocks with a `conduit`): `Networks` keeps which conduits
  form which network, following the connection properties, merging and
  splitting as blocks change and chunks load. A chunk that unloads
  leaves its conduits on their networks, remembered
  (`network/remembered.rs`, `RememberedConduits`), and every conduit is
  saved in the world's `conduits.json5`; a network freezes only where it
  reaches into a chunk whose conduits aren't known. Solvers keep what each
  network holds in a `NetworkMap` (`NetworkState`), which merges and
  splits with it. Network kinds are data (`networks/` in a mod).
  `NetworkPlugin` adds the solvers too (energy, fluid, items);
  `NetworkCorePlugin` is the networks and clock alone, for tests.
  `crates/defaria_server/src/network/tick.rs`: the network clock (`NetworkClock`), 20 network
  ticks a second (`TICKS_PER_SECOND`, in `crates/defaria_core/src/network.rs`,
  which recipes' times are baked in) counted out of `FixedUpdate`; every ticked system runs
  in a phase of `NetworkTick` (`Clock`, then `Solve` for the solvers,
  then `Machines` for recipes and machine scripts) under the
  `on_network_tick` run condition.
  `crates/defaria_server/src/network/energy.rs`: the `energy` solver, first in
  `NetworkTick::Solve`: moves energy between machines' `EnergyBuffer`s
  by their ports' roles, each wire passing on no more than it can
  (`network/routing.rs`, used only when that matters), makes it
  in generators and uses it up in machines with `use`, and reports each
  network's (`EnergyReport`) and each machine's last second
  (`EnergyMoved`).
  `crates/defaria_server/src/network/item.rs` is the item solver: tubes carry items, as
  entities (`network/item/transit.rs`), between machines' slot groups, round-robin,
  by `turn` (machines, then storage told what to keep, then the rest),
  through port filters, at the slowest tube's rate; and creative
  machines with `emits` (`ItemSource`) keep a slot group full. Each
  solver counts what its networks moved in the last second
  (`network/last_second.rs`; `ItemsSent`, `FluidMoved`), and
  `network/limits.rs` works out what a network's conduits allow, for all of
  them (`NetworkLimits`).
  `crates/defaria_server/src/network/spans.rs` is cables between poles (a
  conduit's `spans`): strung as poles are placed (`NewPoles`) or with a
  wrench (`use_pole`), edges of the networks like any joint;
  `crates/defaria_core/src/cables.rs` is where one can go (`can_string`),
  for both sides, `server/cables.rs` sends those near a player and
  `crates/defaria_client/src/cables.rs` draws them.
- Lines marked in the world: `crates/defaria_core/src/line_view.rs` is what
  a player with a wrench or conduit in hand is sent of the networks on the
  block they look at (`LineView`), `crates/defaria_server/src/server/line_view.rs`
  works it out, and `crates/defaria_client/src/line_view.rs` draws it.
- What players tell machines: `crates/defaria_core/src/machine/orders.rs`
  is `Orders` (what a `choose` machine makes, what `storage` keeps) and
  what goes by it (`Content::group_takes`, by hand; `brings` and
  `brings_up_to`, by tube); `crates/defaria_server/src/server/orders.rs`
  takes them (`ClientMessage::Order`), and the machine screen's
  `makes.rs` and `keeping.rs` are the controls.
- `crates/defaria_core/src/game_mode.rs`: creative and survival (`GameMode` on the player,
  C switches; saved with the player, and new ones start in survival,
  but in headless runs and tests, `NewPlayerMode`): whether breaking
  gives items, placing uses them up and the player may fly;
  `crates/defaria_server/src/game_mode.rs` keeps the weight limit with it.
- `crates/defaria_core/src/inventory/`: inventories. `model.rs` has `Inventory` (how many of
  each item, limited only by weight), a component any entity can have;
  `player.rs` what a new player starts with (the server's
  `crates/defaria_server/src/inventory/player.rs` gives players theirs,
  or what they had, and saves each by id in `players/<id>.json5`: what
  they carry, their game mode and where they were); `transfer.rs` moving items between
  inventories and the creative catalog. A copy of a unique item is told
  apart by its number (`ItemData::copy`; `ItemStack::is` is what a request
  names).
  `packed.rs` is what a block held, taken up with it (`Packed`, in
  `ItemData::packed`: its block entity's parts as saved, and `About` them,
  which is all clients are sent). `crates/defaria_server/src/packed.rs`
  takes it out of a block that's broken (`mining`, `dropped_item`) and puts
  it in one that's placed (`PlacedContents`); a new `BlockEntityPart` says
  in `taking` whether it goes along. An item with something in it
  (`Inventory::spare` leaves it out) is never used up.
  `crates/defaria_client/src/inventory_screen/`: the inventory screen (E)
  and what other screens build on: `list.rs` sorted item lists on
  screen, grouped by category and filtered by the search; `search.rs`
  search queries and the search box any screen can have; `gesture.rs`
  the mouse on lists and the hotbar (clicks, drags, binding the hotbar);
  `trash.rs` the prompt that destroys the picked item once it's
  confirmed (the server's `inventory/trash.rs` does it);
  `second_click.rs` keeps a double click from doing more than one;
  `screen.rs` the screen itself: what's carried on the left, and on the
  right the list to pick from (what can be crafted, or the creative
  catalog) or the page that opens over it. `page.rs` is that page, its state
  and what clicks on it do (`Act`); `page/draw.rs` draws a `PageView`
  (`page/view.rs`), which is only data, worked out by `carrying.rs` (something
  carried: its parts, and what another would change), `making.rs`
  (something to craft), `catalog.rs` (something from the catalog) or itself
  (anything else). So a new thing to say about an item is a field or a
  section of a `PageView`.
  `attributes.rs` is what an item is like in numbers, and beside another;
  `lookup.rs` the recipes that make something, use it, or that a machine
  makes, which every page has tabs for (those the player knows, or in
  creative all); `outcome.rs` plans making something by every way at once
  and adds up just what that takes and gives (`Ledger`).
- Items put down: `crates/defaria_server/src/laid_item.rs` puts the item in
  hand in the block a player's `lays` names (`UseStep::Lay`: Shift and right
  click, with one that places no block) and keeps it in its block entity
  (`LaidItem`); `mining` gives it back, and it drops if the block goes
  another way. Clients draw it as a replica that never moves
  (`replication::Kind::Laid`).
- Things to wear: an item's `wear` and a player's `wears` are baked in
  `crates/defaria_core/src/content/wear.rs`; `crates/defaria_core/src/worn.rs`
  is what a player has on (`Worn`), working out a change to it (`change`),
  and what it does, in one place each (`max_weight`, `light`), which both
  sides go by; `crates/defaria_server/src/worn.rs` does what players ask
  (`ClientMessage::Wear`, and using an item, `UseStep::Wear`) and
  `crates/defaria_client/src/inventory_screen/worn.rs` shows the slots, over
  what's carried. Saved in the player's file, and in their gravestone.
- Quests: `crates/defaria_core/src/content/quest.rs` bakes `quests/`
  in a mod; `crates/defaria_core/src/quest.rs` is a player's
  `QuestLog` (done, and how far each open quest's goals are);
  `crates/defaria_server/src/quest.rs` counts goals, finishes quests,
  gives rewards and sends the log (`ServerMessage::Quests`);
  `crates/defaria_client/src/quest_screen.rs` is the quest screen (J)
  and the tracked quest on the HUD; `crates/defaria_client/src/notice.rs`
  the notices at the top of the screen (a quest done, a clue found, a
  script's `player:notify`).
- HUD readouts: `crates/defaria_client/src/readouts.rs` is the column at
  the top right (`HudCorner`): the frame rate, the coordinates and the way
  the player faces, each with a setting of its own
  (a `settings_screen::Switch`). A new line there is a
  `corner_line` added to the column, as `noclip_hud`'s is. The minimap
  and the tracked quest are in it too, so they never overlap.
- The frame profiler: `crates/defaria_core/src/profile.rs` (and
  `profile/`) times every system of both sides and the render world, while
  it's on, by wrapping each as its app is built (`wrap.rs`,
  `time_systems`), into spans kept by thread (`record.rs`). A thread of its
  own splits each frame's time among areas (`split.rs`), so that they add
  up to it, and keeps the last minute (`history.rs`). `area.rs` says which
  area each module's systems are, by its path: give a new module that
  isn't what its crate's others are a line there. Work handed to a thread
  pool isn't a system: time it with `profile::task`, or `profile::part` if a
  client's system waits for it.
  It's held while the player's in a menu (`profile::hold`), so saving it
  from the Settings screen saves what was played.
  `crates/defaria_client/src/profiler.rs` is what's shown (`view.rs`,
  `graph.rs`), saving it, and the GPU's time (`gpu.rs`).
- What the player looks at: `crates/defaria_client/src/looked_at.rs` is the
  panel at the top of the screen (in `notice`'s `HudTop`, under the
  notices): the block's icon and name, which the client knows, and lines
  on how a machine, wire, pipe or tube is doing (`lines`), from what the server sends
  of it (`defaria_core::looked_at::LookedAt`,
  `crates/defaria_server/src/server/looked_at.rs`). A new block entity
  part worth seeing at a glance goes there too.
- The map: `crates/defaria_client/src/map.rs` (and `map/`), the client's
  own, made from the chunks it's sent: `explore.rs` works out the columns
  near the player as their chunks come and change, `surface.rs` what's
  seen of one from above (by its blocks' textures, so mods say nothing
  for it), `tile.rs` a square of it and its file, `store.rs` the tiles by
  world and planet (`WorldMap`), read and written in the background, and
  `draw.rs` anything with a `MapView`, which only moves the tiles'
  images, and is a circle with `RoundMap`: the minimap (`minimap.rs`) and the map screen (M,
  `screen.rs`). Past what's explored it shows distant land
  (`distant.rs`). `waypoints.rs` is the places the player has marked
  (`Waypoints`, a file beside the tiles), made and changed in
  `waypoint_editor.rs` (P, or a click on the map screen) and shown on the
  maps and in the world by `markers.rs`, as the player's gravestones are
  (`graves.rs`, from `ServerMessage::Graves`). It points nothing else out:
  what's to be found is for players to find.
- Clues: `crates/defaria_core/src/content/clue.rs` bakes `clues/` in a
  mod (with the blocks reading finds each in, the items analysing does,
  and their links); `crates/defaria_core/src/clue.rs` is a player's
  `ClueLog`; `crates/defaria_server/src/clue.rs` finds clues (reading a
  block, `UseStep::Read`; analysing an item; scripts'
  `player:find_clue`; the `clue` command) through `FindClue`, and sends
  the log (`ServerMessage::Clues`); `crates/defaria_client/src/journal.rs`
  is the journal (L).
  `crates/defaria_core/src/hotbar.rs`: the hotbar (`Hotbar`, nine slots
  naming kinds of item, and which copy where they're told apart) and `ActiveSlot`;
  `crates/defaria_client/src/hotbar_ui.rs` shows it, with how many the
  player has and each slot's key, picks the slot with the number keys and
  wheel, and has a pod on either side: the player's stats, and what's in
  hand with how much they carry (`HandPod`).
- `crates/defaria_core/src/physics.rs`: boxes colliding with block shapes (swept, sliding,
  stepping up), in `FixedUpdate`. `crates/defaria_core/src/player.rs`: the player's
  walking, jumping, sneaking, sprinting and flying: a
  physics body on its own entity (the `LocalPlayer` one is this game's
  player), its `Transform` at its feet, moved by its `Controls` (the
  keys fill the local player's) and facing its `Look` (yaw turns the
  body, pitch the head). Gameplay aims from the player's `Eyes`, never
  from the camera. `crates/defaria_core/src/feel.rs` is every number of
  how the player moves and how the view moves with it (`FEEL`), to
  retune in one place, but for the jump and the gravity it sets, which
  are the player's rules (`jump` in `players/`). `crates/defaria_client/src/fly_camera.rs`: the camera, a child of the local
  player at its eyes, and the mouse turning its `Look`.
- `crates/defaria_server/src/fluid.rs` (and `crates/defaria_server/src/fluid/`): fluid flow. A voxel holds a fluid
  and its amount beside its block (`Chunk::fluid_at`, as much as the
  block's `fluid_room` leaves), and `crates/defaria_server/src/fluid/flow.rs` moves amounts
  between voxels: falling a voxel at a time, and sideways by stacks (a
  column's run of fluid) and the links between them, which carry it
  downhill (`flow/stack.rs`), each body levelling as one (`flow/pool.rs`),
  losing fluid only to blocks placed into it with
  nowhere to push it and to reactions (`reactions/` in a mod), which it
  counts. `crates/defaria_server/src/fluid/evaporation.rs` dries up films under open sky, also
  counted. `crates/defaria_core/src/fluid.rs` is what both sides see of
  it: `FluidView`, what the player swims in, and `FluidAmount`.
  `crates/defaria_core/src/world/fluid_fall.rs` is the shape of falling
  fluid, a sheet as thick as what falls, which is drawn and
  burned by alike.
  `crates/defaria_server/src/fluid/quiet.rs` redraws (and resends) a chunk
  once the flow in it has gone quiet, and
  `crates/defaria_client/src/meshing/scroll.rs` works out which way a
  fluid's faces scroll their texture as it flows.
- `crates/defaria_server/src/streaming.rs`: loading, unloading and saving chunks around
  each player: a cylinder at full render distance plus the terrain
  at any height, including fixed cave layers below the surface
  (`streaming/bands.rs`, from the surface tracker). The world has no
  edges, up and down included.
  `crates/defaria_core/src/streaming.rs`: how much is loaded
  (`StreamingSettings`) and whether it all is (`StreamingStatus`), which
  the client keeps too. `crates/defaria_server/src/loader_block.rs`:
  chunk loader blocks (a block's `loads_chunks`), each a `ChunkLoader`
  patch at its voxel, remembered in the world's `loaders.json5` and
  capped at `LoaderBlockSettings::max`.
- Particles: `crates/defaria_client/src/particles.rs`, small squares
  that fly, fall and fade; anything spawns them with a `Burst` message.
  Blocks broken and placed are shown with them: the server writes a
  `defaria_core::effect::BlockEffect` where mining and placing happen
  and sends it to the clients that have the chunk
  (`ServerMessage::BlockEffect`), and bits coloured by the block's
  texture fly off, and chips on each hit, or the effects its `particles`
  name (`content::BlockParticles`). `particles/emitters.rs` finds the
  blocks near the player with `gives_off`, and has the nearest give their
  particles off.
  `crates/defaria_client/src/lighting.rs` colours what isn't a chunk by
  the light where it is, as the chunk shader does.
- What's around the local player, for `when`s (the sky light, the time,
  the rain, whether it's under a fluid):
  `crates/defaria_client/src/surroundings.rs` (`AroundPlayer`), which music
  and ambience go by; `hazard` is the server's.
- Sounds: `crates/defaria_client/src/sound.rs` plays a `PlaySound`
  (one of `Content::sounds`, mod data in `sounds/`, named by
  materials' and blocks' `sounds`) where it happens: for each
  `BlockEffect` (broken, placed, each hit of mining, `Hit`, and
  those that do nothing, `Blocked`),
  every player's footsteps, and each `defaria_core::effect::SoundAt` the
  server writes (sent as `ServerMessage::Sound`): a script's
  `world.play_sound`, and the engine's events a sound `plays`
  (`content::GameSound`, through `SoundAt::game`: an item picked up or
  thrown, food eaten, a tool breaking; a button's click is the client's
  own; `SoundAt::item` where the item may have its own `sounds`). Something new that should sound writes a `SoundAt`, of a sound
  mod data names or a new `GameSound`'s. It counts each in the `SoundLog`, which is
  all headless runs and tests get (no `AudioPlugin`; the `sounds`
  command prints it). `crates/defaria_client/src/music.rs` plays a
  planet's `music` (`content::Music`): a track matching the player's biome
  and `when` conditions, with silences between, at the music volume.
  `crates/defaria_client/src/ambience.rs` plays the looped
  sounds (`Loops`): machines working (`Content::running_sound`, a
  machine's `sound` in its active state) and fluid flowing, found per
  chunk as it changes (`ChunkSounds`), the nearest few heard from where
  they are; the rain's; and a planet's `ambience`, each fading in and
  out and counted in the `SoundLog` as it starts.
  `crates/defaria_client/src/settings.rs` is the
  player's settings (`defaria_core::settings`, `settings.json5` in the
  data folder), which `crates/defaria_client/src/settings_screen.rs`
  changes: a new one goes there, in its group, as an `Amount` (a slider),
  a `Switch` (a toggle) or a `Choice` (a few buttons), with what it does
  in a sentence. Debug options go in its **Debugging** group.
  `crates/defaria_client/src/video.rs` puts those of the window, the
  frame rate and brightness into effect; `src/integrated.rs` passes the
  view distances on to the player's own server.
- `crates/defaria_client/src/fog.rs`: distance fog that follows the edge of the drawn world.
- `crates/defaria_client/src/hand.rs` (and `hand/`): the local
  player's hand in first person and what it holds (a block's model, an
  item's tile extruded), small and close to the `EyeView`, inside the
  body so it never reaches into a wall, and drawn from the eyes rather
  than from where it is in the world (`hand/material.rs`), so it never
  jitters far out; it swings with each hit and on using,
  and is lit by the light at the eyes. Its boxes are the planet's
  player's `look` (`content::HandLook`), and `HandPose`'s `POSE` how it's
  held and swings.
- Distant land: `crates/defaria_core/src/far.rs` is its tiles (coarse
  chunks, each level of detail reaching twice as far) and which are
  wanted around a player; `crates/defaria_server/src/worldgen/far.rs`
  makes them from the generator, `crates/defaria_server/src/far.rs`
  from the world's chunks where it has them (`from_chunks`), sends them
  to each client and makes them again after edits, and
  `crates/defaria_client/src/far.rs` draws them, hiding each eighth
  where finer land is drawn, which fades in over it (`far/fade.rs`).
- `crates/defaria_client/src/culling.rs`: chunks hidden behind terrain
  aren't drawn: each chunk's openings (which faces see each other
  through it), and a walk from the camera's chunk through them.
- Food: items with `food` (`content::Food`) are eaten while right
  click is held (`use_action::HoldingUse`, which the client sends as it
  changes): `crates/defaria_server/src/food.rs` starts it as a step of
  a use (`UseStep::Food`) and eats one after its time, feeding the
  stats it names.
- Dropped items: `crates/defaria_server/src/dropped_item.rs`, items
  lying in the world as replicated entities with a `Body`: they fall,
  merge with their kind nearby, are collected by players walking near
  (`dropped_item/collect.rs`, by their rules' `pickup`) or right clicking
  them (the first step of a use, `UseStep::PickUp`; which item the crosshair
  is on is `defaria_core::dropped_item::targeted_item`, and
  `crates/defaria_client/src/item_target.rs` outlines it), go after
  `LIFETIME`, and are saved with their chunk (the chunk's
  `SavedEntities`, written in `BeforeChunkSave`). Clients draw them
  lying flat, a block as a small model and an item as its tile extruded
  (`replication`, with `hand::mesh`). Q throws one of the
  item in hand (`crates/defaria_client/src/input/dropping.rs`), Ctrl+Q
  the stack, and dragging an entry out of the inventory screen's panel
  throws it (`ClientMessage::Drop`).
- The rules players play by: `crates/defaria_core/src/content/player.rs`
  is `players/` in a mod (health, healing, carry weight, reach, the
  jump, bare hands, falls), which each planet names. Read them only through
  `Content::player_rules`.
- Stats: `crates/defaria_core/src/stats.rs` is a player's `Stats` (a
  value and a most of health, the engine's own, and of each stat mods
  define in `stats/`, `content::StatKind`: hunger, temperature and the
  like are data). `crates/defaria_server/src/stats.rs`
  changes them: `Damage` messages take health in survival, health comes
  back while the player is fed (stats with `heals`), mods' stats change at their rate and hurt at none, a player at
  none is `Dead` until they respawn
  (`ClientMessage::Respawn`); `stats/fall.rs` follows each player's fall
  after every physics step and hurts them on landing. Their client is
  sent them as they change (`ServerMessage::Stats`), and they're saved
  in the player's file. `crates/defaria_client/src/stats_hud.rs` draws a
  line for each in the pod left of the hotbar (`hotbar_ui::StatsPod`),
  which pulses while the stat `warns` (`content::StatWarns`), and flashes
  the screen
  (`ScreenFlash`) as one starts to or the player's hurt, and
  `crates/defaria_client/src/death.rs` is the death screen. Something
  new that hurts a player writes a `Damage`.
  `crates/defaria_server/src/grave.rs`: a survival player who dies
  leaves what they carried in the planet's gravestone (its `grave`, a
  block with `grave`; `GraveItems` in its block entity), which anyone takes back by using
  it and which goes once emptied; `grave/owners.rs` keeps whose each is
  and tells their client.
  `crates/defaria_server/src/hazard.rs`: blocks' and fluids'
  `contact` and the planet's `atmosphere` (`content::hazard`) hurting
  and changing the stats of survival players.
  `crates/defaria_server/src/respawn_point.rs`: a block with `respawn`
  (a bedroll) sets the user's `RespawnPoint`, saved with them, which
  they come back to while it stands.
  `crates/defaria_server/src/spawn.rs` puts new and respawning players
  on the ground at the start (`PlaceOnGround`), and is how the server
  moves a player at once (`put_player`: body, eyes, fall, and the
  client told); use it rather than moving a body by hand.
- Days and nights: `crates/defaria_core/src/day.rs` is the world's time
  (`WorldTime`, ticks that only go forward); a planet's `sky`
  (`crates/defaria_core/src/content/sky.rs`) says how long its day is and
  the sky's and sky light's colours through it, and its star, moons
  and stars.
  `crates/defaria_server/src/day.rs` counts the time, saves it in
  `world.json5`, sends it to clients (`ServerMessage::Time`) and is the
  `time` command; `crates/defaria_client/src/sky.rs` counts on from what
  the server last said and colours the sky and sky light by it;
  `crates/defaria_client/src/sky_bodies.rs` draws the star, moons and
  stars where the time puts them.
- Star systems: `crates/defaria_core/src/content/system.rs` bakes
  `systems/` in a mod (a star, and which planets are on the orbits round
  it); `crates/defaria_client/src/star_chart.rs` draws the one the
  player's in beside the pause menu's list, and the last one played in
  (at first, the first planet's) beside the main menu's
  (`list_and_chart`), over the far stars that the pages opened from both
  have too, with two UI shaders
  (`assets/shaders/star_chart.wesl` and `stars.wesl`).
- Weather: `crates/defaria_core/src/weather.rs` is the world's
  `Weather` (how hard it's raining, and when that changes); a planet's
  `weather` (`crates/defaria_core/src/content/climate.rs`, a `Climate`)
  says how it rains there. `crates/defaria_server/src/weather.rs` takes
  turns of dry spells and rain, saves it in `world.json5`, sends it to
  clients (`ServerMessage::Weather`) and is the `weather` command;
  `crates/defaria_server/src/fluid/soak.rs` leaves its puddles and fills
  hollows (counted fluid) by how much of it the planet's land has had
  (`weather::Soaked`), the same near players and far;
  `crates/defaria_server/src/fluid/rain.rs` drops it on lava near them. `crates/defaria_client/src/weather.rs` eases
  the clouds in and out (`Clouds`), which grey the sky (`sky`) and hide
  what's in it (`sky_bodies`); `crates/defaria_client/src/rain.rs` draws
  the raindrops, as the planet's `look` has them (`content::RainLook`).
- Ships on launch pads: `crates/defaria_core/src/ship.rs` finds the ship
  on a pad (`find`: what's joined to its seat, its cabin's air and the
  gaps in it, which `ship/cabin.rs` picks), and has what one adds up to
  (`ShipStats`) and the trips that allows (`trips`); what blocks do on
  one, and pads and their controls, are
  `crates/defaria_core/src/content/ship.rs` (a block's `ship`,
  `launch_pad` and `launch_control`), and where planets are is a planet's
  `space`.
  `crates/defaria_server/src/ship.rs` opens its screen on using a pad's
  controls, weighs what's aboard (`Ships::report`) and sends it as it
  changes (`ServerMessage::Ship`).
  `crates/defaria_client/src/ship_screen.rs` is the screen (a
  `frame::panel` at the side, not the frame, so the ship can be seen), and
  `crates/defaria_client/src/ship_outline.rs` outlines the ship's
  outside and, through walls, what's wrong with it. `src/planets/ships.rs`
  coordinates launches and landings between updates, using the server's
  `ship/landing.rs` (local voxel search) and `ship/flight.rs` (ship and
  crew in transit). The client's `meshing/lift.rs` shows lift-off.
  See `scenarios/ship-flight.txt` for a complete trip.
- `crates/defaria_server/src/light.rs` (and `crates/defaria_server/src/light/`): block and sky light
  spreading; the levels (`Light`, `ChunkLight`) are
  `crates/defaria_core/src/light.rs`. `crates/defaria_server/src/light/sky.rs`
  decides where sky light comes in above the loaded chunks, from the
  surface tracker (`light/surface.rs`: where the sky stops in every
  column, loaded or not, kept from the loaded chunks, the save's region
  files and the generator); see `docs/decisions.md`.
- `crates/defaria_server/src/block_entity.rs` (and `crates/defaria_server/src/block_entity/`): block entities, the
  data a voxel keeps beyond its state (`BlockEntity`, under the chunk's
  entity while it's loaded). Features add parts with
  `register_block_entity_part`; `BlockEntities` finds the one at a voxel.
  What parts are (`BlockEntityPart`, `Value`) and what a chunk keeps of
  them (`BlockEntityData`) are `crates/defaria_core/src/block_entity.rs`.
- `crates/defaria_server/src/machine.rs` (and `crates/defaria_server/src/machine/`): machines (blocks with a
  `machine`; baked per state in `crates/defaria_core/src/content/machine.rs`). Their block
  entities get `Ports`, `EnergyBuffer`, `Tanks`, `Slots` and
  `MachineActive` (which puts the voxel in its `active_state`), and
  `MachinePorts` lists each network's machine ports and their roles for
  the solvers. The parts but `Ports` are
  `crates/defaria_core/src/machine.rs` (and `machine/`), since the
  client is sent them. `crates/defaria_client/src/machine_screen.rs`: the screen
  using a machine opens, laid out from its definition, with what a recipe
  machine makes in a list whose rows put in what they take
  (`machine_screen/makes.rs`), rows that are added as a group limited by
  weight fills (`machine_screen/by_weight.rs`) and buttons that empty slot
  groups (`machine_screen/moving.rs`);
  `crates/defaria_core/src/machine/exchange.rs`: moving items between the player and a
  machine. Using a block (right click) is
  its step of a use (`use_action::UseStep::Screen`), before placing.
- `crates/defaria_server/src/simulation.rs`: the simulation distance.
  Chunks further than `StreamingSettings::simulation` from every player,
  and outside every chunk loader block's patch, are `Frozen`, as if
  unloaded: flow reads them as unloaded (`FrozenChunks`), machine and
  network systems skip frozen block entities (`Without<Frozen>`), and
  random and scheduled ticks wait. A frozen chunk saves as simulated
  until it froze, and thawing gives it `SimulatedUntil` and a
  `ChunkThawed`, so it catches up and wakes as a chunk just loaded does.
  A new system that runs the world over time skips frozen chunks too.
- `crates/defaria_server/src/catch_up.rs`: machines catching up on the
  time their chunk was unloaded (`SimulatedUntil`), capped at
  `CatchUpSettings::max_seconds`: machines on no network replay the
  missed ticks by their own rules (`run_alone`, `recipe::step`), and
  scripted ones get `on_catch_up` instead (`script::machine`).
- `crates/defaria_server/src/recipe.rs` (and `crates/defaria_server/src/recipe/`): recipe machines (a `machine` with
  `recipes`), in `FixedUpdate` on network ticks: start a recipe on what's
  in their input slots and tanks, draw its energy (or make a generator's)
  a tick at a time, and put out its outputs; `RecipeProgress`
  (`crates/defaria_core/src/recipe.rs`) is the saved part. Recipes are data (`recipes/` in a mod), baked in
  `crates/defaria_core/src/content/recipe.rs`, templated ones once per material combination.
  A recipe's tags say who makes it: machines whose `recipes` name one,
  and the player for `hand` (`content::HAND`).
- Recipes a player knows: `crates/defaria_core/src/recipe_knowledge.rs`
  (what they've carried and learned, `RecipeKnowledge`, saved with
  them; a recipe is known once its ingredients can be made, and crafting
  uses only those); `crates/defaria_server/src/recipe_knowledge.rs`
  keeps it as their inventory changes and sends the client the ids
  (`ServerMessage::KnownRecipes`, kept in the client's `KnownByServer`),
  and analyses items: using one whose item `teaches` recipes learns them
  (`hidden` recipes are only learned so, or from a script).
  `crates/defaria_client/src/recipe_book.rs` is the recipe book (R): the
  known recipes by who makes them, searchable, with those learned since
  it was last opened marked new, and the picked one's page beside them:
  each way to make it, by hand or in a machine.
- Crafting by hand: `crates/defaria_core/src/crafting.rs` plans a
  request for a `hand` recipe from what the player carries, making
  missing ingredients with other hand recipes first (`plan`), and is
  what the client is sent of the queue (`CraftView`);
  `crates/defaria_server/src/crafting.rs` is each player's
  `CraftingQueue`, run on network ticks, with what it took given back
  on cancelling or saving; `crates/defaria_client/src/inventory_screen/crafting.rs`
  is the recipes and the queue on the inventory screen in survival, and
  the queue's copy beside the hotbar, and `making.rs` beside it the page of
  what's picked there: what goes in, what comes out, how many, its variants,
  and what to leave alone (`ClientMessage::Craft`'s `keep`).
- `crates/defaria_server/src/fluid_network.rs` (and `crates/defaria_server/src/fluid_network/`): the fluid solver. A
  network is one shared tank (`FluidNet`, in a `NetworkMap`) moving fluid
  between machines' tanks by role, on network ticks (20 Hz); pumps and
  outlets (`pump_rate`, `outlet_rate` stats) draw from and pour into the
  world; tanks with a `level` property show how full they are. A broken
  pipe spills its share; a network keeps its whole pool while its pipes'
  chunks unload, and it's saved with the networks (`SavingFluid`), with
  a copy of each pipe's share in its block entity (`PipeFluid`) for pipes
  the networks' file doesn't list, written in `streaming::BeforeChunkSave`.
- `crates/defaria_server/src/fluid_container.rs`: fluid containers (items with a
  `fluid_container`, the bucket): what one holds is its `ItemData::fluid`
  (a `FluidAmount`); right click takes from or pours into the world or a
  machine's tanks, through `fluid_network::world`'s `take` and `pour`.
  How much one holds is `crates/defaria_core/src/fluid_container.rs`.
- `crates/defaria_core/src/save.rs`: the worlds' folders on disk, the
  world list and `world.json5`, and `save/files.rs` `WorldFiles`, through
  which a running server writes a world's files but its regions, off the
  frame (never write one in a system yourself: the disk takes
  milliseconds; `docs/world-format.md` lists the exceptions), and
  `save/lock.rs` `WorldLock`, which keeps a world to one game or server
  at a time (`IntegratedServer` holds it, or a dedicated server's
  `Planets`);
  `crates/defaria_server/src/save.rs` (and
  `crates/defaria_server/src/save/`): the store of saved chunks and the
  region, chunk and player formats, documented in
  `docs/world-format.md`. Keep the two in step, and bump a format's
  version when it changes. A world or planet that can't be opened is
  refused before anything in it is written (`save::check_world`); the menu
  says why (`crates/defaria_client/src/menu/warning.rs`, which also warns
  of mods' load errors). What no loaded mod defines is kept and saved
  again: items as `ItemState::MISSING` (`inventory::saved::restore`, which
  everything that reads items uses), blocks and fluids beside their voxels
  (`crates/defaria_core/src/world/kept.rs`).
  `crates/defaria_server/src/warnings.rs` tells players in chat what went
  wrong with the save.
- `crates/defaria_core/src/script.rs` (and `crates/defaria_core/src/script/`):
  mod scripts (Luau, through `mlua`), the runtime both sides load every
  mod's `scripts/` into (`ScriptRuntime`, for a `Side`): the sandbox,
  budgets, errors and reloading. `api/` is what every side reads with
  (block handles, the `world` global, `WorldView`; `call_read_only` is a
  client's call, where writing is an error); `channel.rs` is the mod
  message channel (`net.send`, `on_message`), its limits and the
  `Outbox` each side empties onto the connection.
  `shape.rs` runs the scripts that shape trees (`on_shape`) apart from
  the runtime, in Luau states of their own on the threads that make the
  land (`ShapeScript`, kept in the tree's baked form): the same tree
  every time, by steps and memory, never time.
  `crates/defaria_server/src/script/`: the server's hooks and writes.
  `api/` adds what the server's hooks are handed (changing blocks,
  players, items, blocks' `data`, machines' handles) and
  `ScriptWorld::call`, which calls a hook with it; `hooks.rs` calls
  blocks' and items' scripts (`on_use`, `on_placed`, `on_broken`,
  `on_neighbour_changed`; the names of every hook are
  `defaria_core::script::hook`) and `random_tick.rs` gives
  blocks random ticks, `schedule.rs` the ticks they ask for
  (`block:schedule`, saved with the chunk), `storage.rs` what
  scripts keep beyond blocks' `data` (each mod's `storage`, in the
  world's `storage.json5`, and `player.data`, in the player's file); `using.rs` is the steps of a use (see
  `use_action`) for scripted blocks and items (after every block use);
  `message.rs` runs `on_message` for what clients send and sends what
  the server's scripts send. `crates/defaria_client/src/script.rs`: the
  client's hooks (`on_join`, `on_message`). Documented in
  `docs/scripting.md`.
- `scenarios/`: reusable scenario scripts for `cargo headless`.
- `crates/defaria_core/src/content.rs` (and `crates/defaria_core/src/content/`): mod loading and the `Content`
  registry. Shapes (`shapes/` in a mod: slabs, stairs) are made into
  block definitions before blocks bake (`content/bake/shape.rs`).
- `assets/`: loaded through `AssetServer`. They hot reload in dev builds.
  Mods are in `assets/mods/`; their JSON5 files load once at startup.
- `docs/modding.md`: the mod file formats.
- `docs/world-format.md`: the save format.
- `docs/decisions.md`: deliberate shortcuts to revisit, and what should
  replace them. Add to it when you make one.
- `scripts/`: helper scripts, such as `pr-screenshots.sh` for PR
  descriptions, `roadmap.sh` for keeping the roadmap project in step with
  the issues, `split-layers.py` for turning color images into layers (see
  Art), `soften-sound.py`, which makes the pickup sounds, and the ones
  that write the test mods' conduit models (`wire-models.py`,
  `pipe-models.py`).
