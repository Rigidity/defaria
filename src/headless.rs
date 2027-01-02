//! Headless mode: run the real game with no window, driven by a script.
//!
//! `cargo headless <script>` (an alias for `cargo run -- --headless <script>`)
//! renders every frame into an offscreen image instead of a window, feeds the
//! game the input the script describes, and exits when the script ends. Time
//! advances a fixed 1/60 s per frame, so runs are deterministic.
//! Frames run back to back, except playing on a server over the network
//! (`--connect`): that server steps the player in real time, so there
//! each frame also takes at least 1/60 s of wall-clock time (inputs made
//! faster would pile up there and be dropped, a `camera` jump with them).
//!
//! The server in the game's own process is stepped with the client, a
//! frame each, so its frames count in the client's. `--server-thread`
//! runs it on its own thread in real time instead, as the windowed game
//! does, to measure frame times as a player would see them: frames then
//! take at least 1/60 s too (the time slept isn't counted in `timing`),
//! runs aren't deterministic, and `inspect` and `lookups` can't reach
//! the server's world, nor `systems` its systems.
//!
//! Frames are 1280×720 unless `--size <width>x<height>` says otherwise
//! (blending costs per pixel, so a full-screen window can cost more).
//! Add `--no-render` to run without a GPU at all: everything works except
//! `screenshot` and `grain`, which are skipped. `--radius <chunks>` loads
//! a smaller world than the default, so the script starts sooner. CI runs
//! every scenario with both (`--no-render --radius 4`). `--simulation
//! <chunks>` simulates the world (fluid, machines, random ticks) only that
//! far around the player, freezing what's beyond. `--far <levels>`
//! draws that many levels of distant land beyond the loaded chunks (0 for
//! none), and `settle` waits for it too.
//!
//! The game loads the base game's mods (`assets/mods`) unless the script's
//! first line is `mods <folder>`, naming another folder of `assets/` to load
//! them from (or the run is given `--mods <folder>`). The engine's
//! scenarios start with `mods test-mods`, the test mods (see "Tests and the
//! test mods" in `docs/modding.md`). A `planet <id>` line before every
//! command puts the world on that planet rather than the first loaded,
//! as `planet fixture:masses` does (after a command, `planet` is the
//! server command below). A block or item with no mod, in any
//! command, is the first mod's that has one so named, and a material
//! property's value with no mod is the block's own mod's
//! (`soil[soil=dirt]`).
//!
//! The game is a client and a server (see `crate::integrated`); the script
//! drives the client. The commands that set up the world (`fill`, `pour`,
//! `put`, `hotbar`, `give`, `random-ticks`, `evaporation`, `time set`, `weather <...>`,
//! `health <amount>`, `stat <stat> <amount>`, `quest <quest>`, `clue <clue>`) and the `fluids`, `network`, `time`, `weather`, `health`, `stat`,
//! `quests` and `clues` reports are server commands
//! (`defaria_server::command`, the same a player types after `/` in chat
//! and a dedicated server's console takes): the runner sends each line to
//! the server as the player, which runs it at the end of the frame, and
//! its answer arrives the next. One that fails (a block that doesn't
//! exist, a player not allowed to run commands on the server joined)
//! fails the run; a report is printed when it arrives. The player hosting
//! the server in the game's own process may run any command. `camera`
//! moves the client's player, as the mouse and keys do; `lookups` times
//! the server's voxels in this process; `reload-mods` loads the mods
//! again; `player-light` puts a light in the client's player's hand, and
//! `light` one anywhere;
//! `inspect` looks in the client's
//! world, then the server's. A run starts playing a world in
//! memory; its pause menu's **Save and leave** leads to a world list in a
//! temporary folder of the run's own (never the player's saved worlds).
//!
//! # Script format
//!
//! One command per line. Blank lines and `#` comments are ignored.
//!
//! | Command | Effect |
//! |---|---|
//! | `wait <frames>` | Let that many frames run before the next command. |
//! | `press <button>` / `release <button>` | Press or release a key or mouse button. |
//! | `hold <button> <frames>` | `press`, `wait <frames>`, `release`. |
//! | `mouse <dx> <dy>` | Move the mouse by that many pixels this frame. |
//! | `cursor <x> <y>` | Put the cursor at that pixel of the frame (0 0 is the top left), for pointing at UI. |
//! | `point <words>` | Put the cursor in the middle of what says those words on screen: some text, such as a button's, or an item's slot, by its full name. It's what says just that, or else what starts with it or has it in it, whatever the case, and the first from the top of several. `point <place>: <words>` looks only in the part of the screen with that `Name`, if there is one (`point Recipes: Brindle Chunk`). The run fails if there's none in sight. Prefer it to `cursor`, which breaks when a layout changes. |
//! | `click <words>` | `point <words>`, `wait 1`, `hold MouseLeft 1`. |
//! | `scroll <lines>` | Turn the mouse wheel that many notches this frame: positive away from you (up), negative toward you. |
//! | `screenshot <path.png>` | Save this frame as a PNG. |
//! | `grain` | Print a texture-noise number for this frame (see below). |
//! | `inspect <Type>` | Print that component on every entity that has it, or that resource. |
//! | `fill <x0> <y0> <z0> <x1> <y1> <z1> <block>` | Set every voxel in the box between the two corners (both included, at most 256³ voxels) to a block, by id (`defaria:stone`, or `stone` for the first mod's with one; `air` clears, fluid too), in its default state or with some properties set as in a saved name (`log[axis=x,wood=birch]`; a material with no mod is the block's mod's), or two halves joined by `+` for the voxel of both, as saves name it (`slab(stone)[half=bottom]+slab(planks)[half=top]`). As placing does, a block keeps as much of the fluid in a voxel as it leaves room for (half a block for a slab, none for stone), and a fluid (`water`) fills the room each voxel's block leaves, or takes the place of a block that leaves none. Like any edit, it's followed by the engine setting connection properties, so `pipe` joins the pipes next to it, and by support: a block that rests on something (a wire, a plant) and has nothing to rest on once that frame's commands have run breaks, so a `fill` that put any prints how many. |
//! | `pour <x> <y> <z> <fluid> <amount>` | Put `amount` blocks of a fluid (`water`, `lava` or any block with `fluid` set, named as for `fill`) in one voxel, from a sliver to `1`, a full block, replacing what's there: any other fluid, and a block that leaves no room for fluid. A block that leaves some (a slab) keeps it, and holds at most its room. It flows from there. |
//! | `hotbar <slot> <item>` | Put an item in a hotbar slot (1–9) and make it the one in hand: an item id (`fixture:wrench`, or `wrench` for the first mod's with one), in its default state or with some properties set as for `fill` (`wrench[head=copper]`), or `none` for an empty hand. It doesn't put any in the inventory. |
//! | `give <item> <count> [<fluid> <amount>]` | Put `count` of an item (named as for `hotbar`) in the player's inventory, as many as its weight limit lets in. A fluid container can be given filled, each holding `amount` blocks of a fluid (named as for `pour`): `give bucket 2 water 1`. |
//! | `network <x> <y> <z>` | Print the network the conduit at that voxel is part of: its id, kind and solver, how many conduits and chunks it has (and how many of its conduits are remembered: in chunks that aren't loaded), its capacity, whether it's running or frozen (a face joined into a chunk whose conduits aren't known) and the machine faces (ports) it's joined to, each with its role (`produce`, `store`, `input`, ...). On an energy network, also what its storage holds and could, what producers gave and consumers took in the last second, and its throughput (its weakest wire's); on a fluid network, what it holds. Or `none`, and what the voxel holds instead (often `air`, where a block put with nothing to rest on broke), or that its chunk isn't loaded. |
//! | `put <x> <y> <z> <name> <amount> <what>` | Put something in the machine at that voxel: `amount` of an item (named as blocks are for `fill`, `stone[ore=iron]`) into its slot group `name`, or `amount` blocks of a fluid (`lava`) into its tank `name`, as a tube or a pipe would. The run fails if there's no machine there, it has no such slot group or tank, or not all of it fits. |
//! | `fluids [<x0> <y0> <z0> <x1> <y1> <z1>]` | Print how much of each fluid there is in a fixed part of the world, in thousandths of a block: the voxels and machines' tanks in the box between the two corners (both included), or without corners in the box of chunks the camera's position loads around it (its window, without the land beyond it or the margin chunks stay loaded for after it moves on). A fluid network with a pipe in the region counts whole, remembered pipes in unloaded chunks too, since its fluid is one shared amount, not kept per pipe, and so does what a network held when the world was saved, until it's given back to it. It says how many chunks that is and how many of them aren't loaded (and so weren't counted), and, for a fluid that's in pipes or tanks too, where it is, so two counts of the same box compare. Also how many voxels of fluid are active in the whole world (see `fluid`), what the sea holds over what it started with, and what it has given and taken in since this server started, if it's moved any (`; sea: holds … (gave …, took in … this run)`: the sea is finite, and keeps that rather than voxels), and how much fluid has been lost anywhere since the start, if any (`; lost: displaced …, reacted …, evaporated …`): what blocks placed into it displaced with nowhere to push it (deleted), what reactions used up and what evaporated, for all fluids together. |
//! | `camera <x> <y> <z> <yaw> <pitch>` | Put the camera (the player's eyes) at a position, turned `yaw` degrees left of north (−Z) and tilted `pitch` degrees up. The player stops there, flying, so the view stays put until input moves it. |
//! | `timing` | Print the mean, 95th percentile and worst wall-clock frame time since the last `timing` (or the start), and if any `fill` ran since, how many voxels they changed (not ones already that block, nor ones in unloaded chunks) and how long the fills took (setting them, not relighting or remeshing, which come in the frames after). |
//! | `systems [<count>]` | Print, for the frames since the last `systems` (or the start), the busiest frame (the one whose systems used the most CPU time) and the `count` systems (12 by default) that used the most CPU in it, each with its CPU time there, its mean and worst per frame over all those frames, and its wall-clock time there; then, if it's another frame, the slowest frame by wall-clock time and the `count` systems that took the most wall-clock time in it, with the same columns. Render-world systems are marked `render:` and the integrated server's `server:` (the server is stepped by `integrated::step_server`, whose wall-clock time is the whole server frame, so a frame the server slows shows its systems). CPU time is barely changed by other work on the machine, where wall-clock time can be. Systems run in parallel, and the asynchronous distant land tasks are counted separately (summed across workers on completion), and other work handed to threads and deferred commands is omitted, so the times don't add up to the frame's. The runner's own systems count too (an `inspect` of thousands of entities can make its frame the busiest). Only a script that uses `systems` times them (see `system_timing`). |
//! | `profile [<count>]` | Print how the frame times since the last `profile` (or the start, and at most the last minute) are spread, and the server's tick times, then the `count` slowest of each (3 by default): what each went on, by the areas the game's own profiler shows, which add up to it, and by the systems that took the most of it. Unlike `systems` it says what the frame waited for, and has the server's systems when it's on its own thread (`--server-thread`). Only a script that uses `profile` records. |
//! | `profile save <path>` | Save what's been recorded since the last `profile` before this frame (so one just after a `profile` saves what it printed) as the game's own profiler does (`docs/world-format.md`). |
//! | `type <text>` | Type the text (the rest of the line), a key press and release per character, into whatever has the keyboard. |
//! | `random-ticks <n>` | Pick `n` voxels in each loaded chunk for random ticks each tick (1 by default, at most 4096, a chunk's voxels), so blocks that grow or spread on random ticks (see `script::random_tick`) do it quickly enough to watch. |
//! | `evaporation <speed>` | Make films of fluid evaporate `speed` times as fast as their fluid's rate (1 by default, 0 stops them, at most 1000), so puddles dry up in seconds rather than minutes (see `fluid::evaporation`). |
//! | `settle` | Wait until the world around the camera has loaded and been meshed, what has gone out of reach has unloaded, and the fog has opened up to the draw distance, and print how many frames and seconds that took. |
//! | `joined` | Wait until joining a server (clicking one on the Multiplayer screen, or `--connect`) is done, one way or the other, and print how: joined, or why not. Joining happens in the background, in real time, so frames go by meanwhile; the run fails if it takes more than a minute. |
//! | `connect-timeout <seconds>` | Give servers being joined that long to answer (10 seconds by default), so a scenario showing a server that doesn't answer needn't wait long. |
//! | `memory` | Print what the loaded chunks hold, counted from their data rather than the process's memory, so it's the same every run: how many chunks, how many are air or one other block throughout and how many have one light level throughout, the bytes of block states, light and partial fluid, how much of that (in KiB) is in chunks that are one value throughout but still kept a value per voxel, and how many such chunks there are (0 once compaction has caught up), and the chunk meshes and the bytes of vertices and indices they keep in the main world; and what the meshes sent the GPU: vertices, of how many chunks, bytes of vertices and of indices, bytes a face and a meshed chunk on average, and the model face table's size; and how many of the meshed chunks were drawn last frame (in view and not hidden behind terrain) with how many vertices, and how many loaded chunks are hidden behind terrain (see `defaria_client::culling`).; and the distant land's tiles, the meshes drawing them, their vertices and bytes on the GPU, and the vertices drawn last frame. |
//! | `sounds` | Print the sounds played since the last `sounds` (or the start), by id with how many times each, then how many in all and since the start: `sounds: fixture:stone 3 (3, 5 since the start)`, or `none`. Headless runs play no audio, so this counts what would have played: blocks broken, placed and struck while mined, and footsteps (see `defaria_client::sound`). |
//! | `loader <x> <y> <z> <radius>` | Keep the chunks within `radius` chunks (0 to 8, sideways, up and down) of a place loaded and running for as long as the server runs, as a chunk loader does: light, fluids, networks, machines and scripts run there, but it isn't drawn unless the camera comes within reach, and `settle` doesn't wait for it. |
//! | `structure <x0> <y0> <z0> <x1> <y1> <z1> <mod> <name>` | Save the box between the two corners (both included, at most 48 a side) as structure `name` of mod `mod`: `structures/<name>.json5` in its folder (see "Structures" in `docs/modding.md`). |
//! | `drop <x> <y> <z> <item> [<count>]` | Put `count` (1 by default) of an item (named as for `hotbar`) in the world as a dropped item, the middle of the bottom of its box at that place: it falls, merges with others of its kind nearby, and lies there until the player right clicks it to pick it up. |
//! | `tp <x> <y> <z>` | Put the player's eyes at a position (at most ten million blocks from the middle on each axis), on the server, flying; the client follows. (`camera` is quicker for setting up a view: it's at once, and turns the player too.) |
//! | `time [set <when>]` | Print the world's day and time of day (`day 1, 12:00`), or move the world's time on to the next time of day `when` names (`midnight`, `sunrise`, `noon`, `sunset`, a clock's `HH:MM`, or a number from 0 to 1, as in a planet's `sky`) and print it; the sky's colours follow the next frame. A planet with no `day` can't change it, and the run fails. |
//! | `time season <name> [day]` | Advance to this local season and day (default 1), keeping the time of day. |
//! | `weather <kind> [strength] [seconds]` | Set a named precipitation variant, e.g. `weather hail 1 60`. |
//! | `weather [clear [<seconds>] \| rain [<strength> [<seconds>]]]` | Print the weather (`raining, 0.80 hard, for 4m 10s`, or `dry for 25m 03s`), or make it rain (`strength` more than 0 to 1, 1 by default) or stop, for `seconds` or a time picked from the planet's `weather`, and print it. It leaves puddles all over the land as it gets wet (see `defaria_server::fluid::soak`), the sky greys and raindrops fall the next frames. A planet with no `weather` can't rain, and the run fails. |
//! | `planet [<planet> [<player>]]` | Print the planet the player is on and the world's others, or send the player (or another, by name or id) to another of the world's planets: their client drops this planet's chunks, entities and distant land, and they arrive where new players do on that one, whose server app starts if it isn't running (see `src/planets.rs`). The player leaves at the end of the frame, so put a `wait 1` after it before commands meant for the new planet. A planet no mod has, or the one they're on, fails the run. |
//! | `wear <uses>` | Wear the tool in the player's hand by that much of its durability, or until it's broken, as hits do (see `defaria_server::durability`). |
//! | `health [<amount>]` | Print the player's health (`health 65 of 100`, and `(dead)` if it is), or set it, kept between none and the most; lowering it counts as being hurt, and at none the player dies, as in survival a fall too far does (see `defaria_server::stats`). |
//! | `stat <stat> [<amount>]` | Print one of the player's stats (`fixture:hunger 40 of 100`), or set it, kept between none and its most: `health`, or a stat a mod defines (`stats/`), by id or, with no mod, the first mod's so named (see `defaria_server::stats`). |
//! | `quests` | Print the player's open quests, each goal and how far it is (`Gathering (fixture:gather): Have 2 ingots of any metal 0/2, ...`), and how many quests are done (see `defaria_server::quest`). |
//! | `quest <quest>` | Meet every goal of one of the player's open quests, by id, so it's done this frame, its rewards given; one that's done or not open yet fails the run. |
//! | `clues` | Print the clues the player has found, by title and id, and how many of all the clues that is (see `defaria_server::clue`). |
//! | `clue <clue>` | The player finds a clue, by id, as a script's `player:find_clue` does: their journal gets it and shows a notice; one found already fails the run. |
//! | `save`, `stop`, `list`, `help`, `say <text>`, `op <player>`, `deop <player>` | The rest of the server commands (see `defaria_server::command`): save the world, stop the server (back to the menu, for the server in the game's own process), print who's playing or the commands, say something to everyone, let a player run commands or stop letting them. |
//! | `command <line>` | Send any server command, a mod's own (`commands.register`, in `docs/scripting.md`) too, whose names a script can't know before the scripts load: `command greet Ada`. A mod's command's answer is printed. |
//! | `lookups <x0> <y0> <z0> <x1> <y1> <z1>` | Read every voxel in the box between the two corners three times, timing each: by world position as most systems do ([`Voxels::get`](defaria_core::world::Voxels::get), a query per voxel and a hash per voxel in another chunk than the last), by world position through a [`ChunkReader`](defaria_core::world::ChunkReader) (a hash and a query per run of voxels in one chunk), then a chunk at a time, and print all three. A box of more than 16,777,216 voxels (256 a side) fails the run. |
//! | `player-light <r> <g> <b>`, `player-light off` | Put a light in the player's hand, at its eyes, of those red, green and blue levels (0 to 15, as a block's `light`), in place of any it held; or take it away. The player holds none to start with. It's apart from the light the item in hand gives off (a torch's; see `dynamic_light`), which `hotbar` puts there. |
//! | `light <x> <y> <z> <r> <g> <b>`, `light off` | Put a dynamic light of those red, green and blue levels at a position in the world, where it stays, beside any put there before (to look at how one is shadowed from somewhere else, as a held light can't be from the eyes holding it); or take every one away. |
//! | `distant-land <levels>` | Draw that many levels of distant land beyond the loaded chunks (0 to 5; 0, none, as the settings have it by default), whatever the settings say, as `--far` does: the client asks the server for it, and the tiles come (follow it with `settle`) or go. |
//! | `gallery` | Open the widget gallery (`ui::gallery`), a screen with every widget, if no other screen is open. Dev builds only. |
//! | `reload-mods` | Load the mods folder again and play on with it, as editing a mod does in the windowed game (`mod_reload`): the world saves, restarts with the new content and loads again around the player, so follow it with `settle`. The world must be on disk (`--world`); a world in memory, or mods with new errors, fail the run. |
//!
//! The mouse commands (`cursor`, mouse buttons, `scroll`) also drive
//! `bevy_picking`'s mouse pointer, aimed at the image the frame renders
//! into (the primary window without rendering), so UI responds to them as
//! it does to a real mouse: hovering, clicking and dragging nodes.
//!
//! Buttons are Bevy [`KeyCode`] names (`KeyW`, `Space`, `ShiftLeft`,
//! `Escape`, …) or `MouseLeft`, `MouseRight`, `MouseMiddle`. Components are
//! reflected type names, short (`FlyCamera`, `Transform`) or full
//! (`defaria::fly_camera::FlyCamera`).
//!
//! The world loads around the camera in the background, so the script
//! starts only once the world around the starting position has loaded and
//! been meshed, and the fog has opened up (as if it began with `settle`). After a `camera` jump to
//! somewhere that isn't loaded yet, `settle` waits for it the same way. A
//! run fails if the world doesn't settle within [`SETTLE_TIMEOUT_FRAMES`].
//! Headless runs play a world kept in memory, so every run starts from the
//! same world; `--world <folder>` plays (and saves) one on disk instead. A
//! run of one that can't be opened fails, saying why, with nothing written.
//! Each run is a new install (a new key, in a temporary data folder), so
//! it's a new player there; `--data <folder>` plays as the install whose
//! data folder that is, to come back as the same player.
//!
//! `fill` and `camera` set up exact situations (a sealed room, a lamp, a
//! view) without steering there with input. Edits go through the same path
//! as the player's: they're made on the server at the end of their frame,
//! and the client draws them from the next (so a `screenshot` on the same
//! frame as a `fill` doesn't show it yet). A `timing` waits for the fills
//! sent before it to be answered, so it counts them.
//!
//! Typing goes into a text field at the end of its frame, so a script
//! that types into the chat line (T) waits a frame before pressing Enter
//! (see `scenarios/chat.txt`).
//! `timing` is for comparing performance between runs on the same machine;
//! put a `timing` just before the stretch to measure, to leave startup out.
//!
//! Commands between two `wait`s all happen on the same frame. `screenshot`,
//! `grain` and `inspect` see the state at the end of that frame, so put a
//! `wait` between a `screenshot` and input meant to come after it.
//!
//! `grain` is the mean difference between neighbouring pixels (0–255,
//! averaged over RGB) across every pair where neither pixel is the sky
//! ([`ClearColor`]). Lower is smoother. Block edges, face shading and how far
//! apart the tile colours are all count, so only compare it between runs of
//! the same view with the same art, for example before and after a shader or
//! filtering change.
//!
//! A rendered run fails (exits with an error) if a render pipeline failed to
//! compile, such as a shader with an error, since that otherwise only shows
//! up as missing geometry in screenshots. When the script ends, the run waits
//! for pipelines still compiling, but a pipeline that hasn't been requested
//! yet (say, because its textures are still loading on the first frames)
//! can't be checked, so scenarios should run for at least a few frames.

use std::time::Duration;

use bevy::{
    app::PluginGroupBuilder,
    audio::AudioPlugin,
    prelude::*,
    render::{RenderPlugin, settings::WgpuSettings},
    window::{ExitCondition, WindowResolution},
    winit::WinitPlugin,
};

mod capture;
mod input;
mod memory;
mod pipelines;
mod point;
mod profile_report;
mod runner;
mod script;
mod system_timing;
#[cfg(test)]
mod test_app;
#[cfg(test)]
mod tests;
mod world_commands;

pub use runner::HeadlessPlugin;
pub use script::Script;
#[cfg(test)]
pub use test_app::{
    Conditions, Multiplayer, finish_saving, run_more, server, server_world, settle, test_client,
    test_game, test_multiplayer, test_multiplayer_over, test_player_id, test_server,
    test_server_with,
};

/// Fixed time step for every headless frame.
pub(crate) const FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// Size of the offscreen image the camera renders into, unless
/// `--size` gives another.
pub const RESOLUTION: UVec2 = UVec2::new(1280, 720);
/// Give up if captures are still pending or pipelines still compiling this
/// many frames after the script ended, so a broken capture or a shader that
/// never loads can't hang an agent forever.
const END_TIMEOUT_FRAMES: u32 = 600;
pub use defaria_core::streaming::SETTLE_TIMEOUT_FRAMES;

/// [`DefaultPlugins`] set up to run without a window. With `rendering` off
/// there's no GPU at all (for CI); screenshots are then skipped. There's no
/// audio either: opening an output device is slow, and on a machine without
/// a sound card (CI) ALSA prints a screenful of errors for every app.
pub fn default_plugins(rendering: bool) -> PluginGroupBuilder {
    sized_plugins(rendering, RESOLUTION)
}

/// [`default_plugins`], rendering frames `size` pixels big.
pub fn sized_plugins(rendering: bool, size: UVec2) -> PluginGroupBuilder {
    let mut wgpu = WgpuSettings::default();
    if !rendering {
        wgpu.backends = None;
    }
    DefaultPlugins
        .build()
        .disable::<WinitPlugin>()
        .disable::<AudioPlugin>()
        .set(WindowPlugin {
            // A primary window entity still exists so cursor grabbing and
            // window-targeted input work, but nothing creates an OS window.
            primary_window: Some(Window {
                resolution: WindowResolution::new(size.x, size.y),
                ..default()
            }),
            exit_condition: ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        })
        .set(RenderPlugin {
            render_creation: wgpu.into(),
            // Compile shaders up front so early frames aren't blank.
            synchronous_pipeline_compilation: true,
            ..default()
        })
}
