# World save format

A saved world is a folder. The game plays
`<data folder>/worlds/world` unless it's started with `--world <folder>`.
The data folder is:

| System | Data folder |
|---|---|
| macOS | `~/Library/Application Support/Defaria` |
| Windows | `%APPDATA%\Defaria` |
| Linux | `$XDG_DATA_HOME/defaria`, or `~/.local/share/defaria` |

`--data <folder>` uses another data folder. Headless runs (`cargo
headless`) keep their world in memory and save nothing, unless they're
given `--world`, and use a new data folder in the temporary folder each
run, unless they're given `--data`.

```text
world/
  world.json5          the world's seed, time, first planet and format version
  server.pem           a dedicated server's key (see "Identity" below)
  world.lock           empty: locked while the world is played (see below)
  ops.json5            the players allowed to run server commands
  flights.json5        ships and passengers between planets, if any
  storage.json5        what mods' scripts keep (`storage`), if any
  players/
    3f9a…c2.json5      each player's things, and the planet they're on, by id
  planets/
    defaria.home/      each planet played, named by its id (`:` as `.`)
      planet.json5     the planet's id, sea balance, weather and how wet it is
      loaders.json5    where its chunk loader blocks are
      built.json5      the chunks blocks have changed in, for distant land
      graves.json5     whose gravestones are where
      conduits.json5   every conduit of its networks, and their fluid
      regions/
        r.0.0.0.dfr    chunks 0..16 on every axis
        r.-1.0.0.dfr   chunks -16..0 in X, 0..16 in Y and Z
        ...
  map/
    defaria.home/      the player's map of each planet, in single player
      t.0.-1.dfm       (see "The map" below)
      waypoints.json5  the places they've marked there
```

A world holds several planets: every planet the loaded mods define
(`planets/` in a mod) is one of its, and the world starts on one
(`world.json5`'s `planet`). Each planet played has a folder of its own
in `planets/`, made the first time a player arrives there, with its own
chunks, chunk loaders, distant land, networks, sea and weather; the
world's time, players, operators and mods' `storage` are shared. A
player is on one planet at a time: the server plays each planet with
players or chunk loaders on it (`src/planets.rs`), and sends a player
only their planet's chunks. The `planet` server command lists the
world's planets and sends a player to another (see
`crates/defaria_server/src/planet.rs`). A planet's folder is named by its
id, `:` written `.` and anything a folder name can't have everywhere `_`;
its `planet.json5` says whose it is.

The code is in `crates/defaria_core/src/save.rs` (folders and `world.json5`),
`crates/defaria_server/src/save.rs` (the store), `crates/defaria_server/src/save/region.rs`,
`crates/defaria_server/src/save/chunk.rs` and `crates/defaria_server/src/save/player.rs`; the
data folder's files in `src/identity.rs` and `src/mod_transfer.rs`. Every format here has a version
number. When a format changes, bump its version and keep reading the old one. A build that finds a
version newer than it knows leaves the file alone: a newer region file or
chunk means that region is played (generated afresh) but never written, and a
region file the game can't read at all is treated the same way. Players are
told of both in chat (`crates/defaria_server/src/warnings.rs`).

A world that can't be opened isn't played at all, and nothing in its folder
is written: one whose `world.json5` can't be read, is of a newer format, was
made by a newer generator or names a planet no loaded mod has, or whose
folder can't be written to. The menu says why, and a dedicated server prints
it and exits with an error (`save::check_world`). It's the same for one of
its planets (`planet.json5`): a player who'd go there stays where they are
and is told why, and one saved there starts on the world's first planet.

## `world.json5`

```json5
{
  format: 8,          // this file's format
  seed: 233808922,    // the terrain's seed, every planet's
  generator: 1,       // the version of the terrain generator that made it
  planet: "defaria:home",  // the planet it starts on, by id
  time: 52000,        // the world's time, once it's been played
}
```

Format 8 holds several planets, each in its folder in `planets/`, with
its own regions, `loaders.json5`, `built.json5`, `conduits.json5` and
`planet.json5` (its sea's balance and weather, which `world.json5` kept
before); `planet` names the one the world starts on, where new players
arrive. A world of an older format had one planet: as it opens, its
regions and those files are moved into that planet's folder, with the
sea's balance and weather its `world.json5` kept, and `world.json5` is
written as format 8. Every planet is generated with the world's `seed`
and `generator`, and shares its `time`.

Format 7 keeps the weather, `weather`: how hard it's raining, `rain`
(0 for not at all, up to 1), and the world's time it changes next,
`until`, if that's been decided (`weather::Weather`). A world without
it starts dry, and its first dry spell is decided as it's played.

Format 6 records the version of the terrain generator that made the
world, `generator` (`GENERATOR` in `crates/defaria_core/src/save.rs`;
version 2 added caves, so a version 1 world has none where it's still
generated, version 3 biomes, so a world from before has its
planet's own ground and shape everywhere, version 4 rivers and
plateaus, version 5 biomes' own features and version 6 regional pools,
rocks and structures plus pool and rock clearings around the actual start,
version 7 broader regions, smaller fossil trunks and regional ores and
ground cover on the first planet, version 8 seas and pools short of the
brim, as their `fill` says: an older world's stay full, and its sea is
kept at the brim). The planet's `earlier_regions` keeps
its previous biome and feature lists for generators 1 through 6, so
the world keeps generating as that version did, so a change to how
planets generate doesn't leave seams where saved land meets new. A
world with no `generator` (of an older format) was made by version 1.
A world made by a newer generator than the build's isn't opened. Format 5
names the world's planet, `planet`, picked when it's made: the
world is generated, lit and timed by it whatever planets other mods add.
A world with no `planet` (of an older format) is put on the first planet
loaded, and keeps it. A world naming a planet no loaded mod has isn't
opened. Format 4 keeps the sea's balance, `sea`: what the world's sea has taken
in (fluid poured into it) less what it's given (to a cut breached from
it, a pump), in thousandths of a block (`fluid::SeaBalance`). It moves
the sea's level, spread over its planet's `sea.area`, so fluid is never
made or lost. A world with no `sea` (one not yet played, or of an older
format) has its sea where its planet puts it. Format 3 keeps the world's `time`: ticks, 20 a second of play, from its
first day's midnight (`day::WorldTime`); how far into its day that is
depends on the planet's day (see "Days and the sky" in
`docs/modding.md`). A world with no `time` (one not yet played, or of an
older format) starts at its planet's `start`. Format 2 keeps players by
id in `players/`. A format 1 world is played (and written back as this
build's format), but the single `player.json5` it kept is left alone,
unread: its player starts as a new one.

Written when the world is created, again each time it's opened, and again
with the time whenever the chunks are saved (every autosave, the `save`
command, and as the game stops), so when it was last written is about
when the world was last played: the world list puts the most recently
played first. A world keeps its seed for good, whatever seed the game
would otherwise use.

Worlds are folders in the game's `worlds` folder, named after the world: the
name given on the new world screen, with characters folder names can't have
left out, and a number after it if one of that name is there already.

## `ops.json5`

The players allowed to run server commands (`fill`, `give`, `save`,
`stop`, ...; see `crates/defaria_server/src/command.rs`) on a dedicated
server, by id (64 hex digits, as `list` shows them). There's no file
until someone's listed; then nobody but the console may run commands
(anyone may run `list` and `help`). The player hosting a world in the
game's own process (single player) always may, listed or not.

```json5
{
  format: 1,          // this file's format
  operators: [        // players' ids
    "3f9a…c2",
  ],
}
```

The console's `op <name or id>` and `deop <name or id>` add and remove
ids and write the file (through `ops.json5.tmp`, renamed over it),
starting from the file as it is then, so what was changed by hand is
kept; a name two players share is refused (give the id). The server
reads the file as it starts and again before every command that needs
an operator, so an edit by hand (adding or removing someone) counts at
once. A file it can't read, or of a newer format, allows nobody until
it's fixed, and `op` and `deop` won't write over it. The code is in
`crates/defaria_server/src/command/ops.rs`.

## `planets/<planet>/planet.json5`

What's saved of a planet beside its chunks: written the first time it's
played, and again with the time whenever its chunks are saved.

```json5
{
  format: 2,          // this file's format
  planet: "defaria:home",  // whose folder this is, by id
  sea: -184000,       // what its sea holds over what it started with, once it's moved any
  weather: { rain: 0.6, until: 61000 },  // its weather, once it's been played
  soaked: { fallen: 1.25, wet: 0.1 },    // how much rain its land has had, likewise
}
```

`sea` is what the planet's sea has taken in (fluid poured into it) less
what it's given (to a cut breached from it, a pump), in thousandths of
a block (`fluid::SeaBalance`): it moves the sea's level, spread over
the planet's `sea.area`. A planet with none (one not yet played) has
its sea where the planet puts it. `weather` is how hard it's raining,
`rain`, and the world's time that changes next, `until` (see format 7
of `world.json5`); a planet without it starts dry. `soaked`
(`weather::Soaked`, new in format 2; without it, none) is what of the
rain lies on the land: how much has ever `fallen`, and how much of it is
`wet` still, in blocks deep. A folder whose file
names another planet, or is of a newer format, isn't opened: nobody can
go to that planet, and nothing in the folder is written. The code is in
`crates/defaria_core/src/save.rs`.

## `planets/<planet>/built.json5`

The chunks of the planet a block has ever changed in (placed, broken, filled), so
distant land there is made from the saved chunks rather than the
generator, without reading every chunk a player has been near (see
`crates/defaria_server/src/far/built.rs`). A fluid moving doesn't count.
There's no file until a block changes; it's written (through
`built.json5.tmp`) with the autosaves and as the game stops, when it's
changed. A file that can't be read is reported, and what was built
before it shows from afar as generated until it's written again.

```json5
{
  format: 1,          // this file's format
  chunks: [
    [2, 4, -1],       // a chunk's coordinates, in chunks
  ],
}
```

## `planets/<planet>/loaders.json5`

Where the planet's chunk loader blocks (blocks with `loads_chunks`) are,
so their chunks load as the world opens (and the planet with them), before anyone goes near. There's
no file until one is placed. It's written (through `loaders.json5.tmp`)
whenever a loader is placed or broken, or one that loads `while_active`
starts or stops, and lists only those that load, and those that did
whose block no loaded mod defines: at most 16 on a planet.

```json5
{
  format: 1,          // this file's format
  loaders: [
    // Its voxel, and what it loaded when the file was written (chunks
    // from its own, sideways and up and down; 0 for an idle one that
    // loads `while_active`), which the world loads before its chunk is
    // there to say.
    { at: [24, 40, 24], radius: 1 },
  ],
}
```

When a listed loader's chunk loads, the block there is checked: if it
isn't a chunk loader (the file and the chunk disagree), the loader is
dropped and the file written without it, unless it's a block no loaded mod
defines, which stays in the file but loads nothing until one does; if its block reaches otherwise
now, the file takes the block's. A file the server can't read, or of a
newer format, loads no loaders, and is written over once one is placed
or broken. The code is in `crates/defaria_server/src/loader_block.rs`.

## `planets/<planet>/graves.json5`

Whose gravestones are where on the planet, so each player's client can
mark theirs (`ServerMessage::Graves`) with their chunks not loaded.
There's no file until someone dies there and leaves one. Once one's made,
or goes (emptied by anyone), it's written with the chunks and players, so a
crash leaves a gravestone and its marker, or neither.

```json5
{
  format: 1,          // this file's format
  graves: [
    // Its voxel, and the id of the player who died.
    { at: [24, 40, 24], player: "3f9a…c2" },
  ],
}
```

When a listed gravestone's chunk loads and it isn't there, it's dropped
from the file, unless a block no loaded mod defines is kept there. What
it holds is in its chunk (the `grave` part below), so losing this file
loses only the markers. One the server can't read, or of another format,
is reported and written over the next time someone dies. The code is in
`crates/defaria_server/src/grave/owners.rs`.

## `planets/<planet>/conduits.json5`

Every conduit (wire, pipe, tube) of the planet's networks, loaded or
not, and what each fluid network holds, so networks run through chunks
nobody has loaded since the world opened: a power line between two
chunk loaders' patches works before anyone goes near its middle. It's
written (through `conduits.json5.tmp`) whenever the loaded chunks are
saved (autosaves and stopping), and read as the world opens.

```json5
{
  format: 1,                       // this file's format
  states: ["fixture:wire[...]"],   // block states, saved by name as chunks save them
  conduits: [24, 40, 26, 0, ...],  // x, y, z and an index into `states`, for each conduit
  joined: [5, 2, 1],               // chunks (x, y, z of each) with no conduits but a
                                   // block a conduit is joined to (a machine)
  fluid: [                         // what each fluid network held, at one of its conduits
    { at: [24, 40, 26], held: [{ fluid: "fixture:water", amount: 9000 }] },
  ],
}
```

Every chunk it lists is remembered until it loads: its conduits are on
their networks, and the networks see air elsewhere in it. When a chunk
loads, what it really holds replaces what was remembered (a conduit
that isn't there any more leaves its network, as if broken). A pipe's
copy of its share in its block entity (`pipe`, below) is dropped as its
chunk loads if the pipe is remembered, since its network has the
fluid; a pipe the file doesn't list gives its copy to its network. A
state that isn't there any more is read as its block's default, or left
out if it's no longer a conduit; one of a material no loaded mod defines
is read and written back as its block's default one until its chunk loads
with that mod; one no loaded mod defines is on no
network, but stays in the file until something is put in its place, so
its network has what it held once a mod defines it again. If that's the
conduit its fluid is saved at, the fluid moves to the nearest left, or is lost with the last. A
file the server can't read, or of a newer format, is ignored (the networks are built from the chunks as
they load, as if it weren't there) and written over at the next save.
The code is in `crates/defaria_server/src/network/remembered.rs`.

## `flights.json5`

Format 1. One list of ships for the whole world. Each has a source,
destination, landing search box and aim, seconds left, and offsets
from the ship's lowest corner. The blocks carry their states by name,
damage, remaining time to a scheduled tick and saved block entity parts.
Items in tubes keep their relative positions and find routes again.
Each pipe network's pool travels once, in one pipe. Fuel has already
been deducted from the tanks.

While a player is aboard, their entry here (id, relative position and
player file) takes precedence over their file on disk. A returning
connection waits for landing too. Touchdown writes the player files
at the new positions and takes the ship out of this list. Connections,
temporary chunk loaders and checks before departure aren't saved.

## `players/<id>.json5`

One file per player who has played in the world, named by their id: the
SHA-256 hash of their install's public key, as 64 lowercase hex digits
(see "Identity" below). The same install is the same player in single
player and on any server.

```json5
{
  format: 22,         // this file's format
  name: "Player",     // what they were called, for people reading this
  // The planet they're on, by id: they join there, and `position` is on
  // it.
  planet: "defaria:home",
  // Where their feet were, whether they were flying and which way they
  // looked (radians: yaw turning left from north, pitch up). Left out for
  // a player who's never been anywhere, or who left before they were put
  // on the ground where players start.
  position: {
    feet: [64.5, 54.38, 92.5],
    flying: false,
    look: { yaw: 0.52, pitch: -0.3 },
  },
  game_mode: "survival", // or "creative"; new players start in survival
  active_slot: 2,     // the hotbar slot in hand, 0 to 8
  // Each hotbar slot's item, or null for an empty slot.
  hotbar: ["defaria:dirt", null, "defaria:pickaxe[handle=defaria:oak,head=defaria:iron]"],
  // Which of `inventory` each slot naming one copy of a unique item
  // names, from 0. Left out when none does.
  hotbar_copies: [null, null, 2, null, null, null, null, null, null],
  inventory: [        // what the inventory holds, how many of each
    { item: "defaria:dirt", count: 1250 },
    { item: "defaria:pickaxe[handle=defaria:oak,head=defaria:iron]", count: 1 },
    // A worn one: 37.5 of its durability used.
    { item: "defaria:pickaxe[handle=defaria:oak,head=defaria:iron]", count: 1, wear: 37500 },
    { item: "defaria:bucket", count: 2 },
    // Two more, each holding 600 thousandths of a block of water.
    { item: "defaria:bucket", count: 2, fluid: { fluid: "defaria:water", amount: 600 } },
    // A crate with stone in it.
    { item: "defaria:crate", count: 1, packed: {
      block: "defaria:crate",
      parts: { slots: { version: 3, value: { items: [{ item: "defaria:stone", count: 12 }] } } },
    } },
    // A unique item whose data a script changed (`item.data`).
    { item: "defaria:journal", count: 1, data: { pages: 3 } },
  ],
  // What they wear, by the slot of the planet's player it's in, each as an
  // entry of `inventory`. Left out when it's nothing.
  worn: { backpack: { item: "defaria:ribbon_pack", count: 1 } },
  // Their stats, by id: how much of each they have: `health`, and those
  // mods define (`stats/`) by their ids. One left out is at its `start`
  // (health is full); one no mod defines any more is kept, and saved again. At no health
  // they're dead, and join dead.
  stats: { health: 65, "defaria:hunger": 40 },
  // What each mod's scripts keep for them (`player.data`), by mod id: a
  // table of plain values each. Left out when there's none.
  script_data: { quests: { found: 3, clues: ["well", "mill"] } },
  // Their quests (`quests/` in a mod), by id: those done, and how far
  // each goal of those open is, in the quest's order. Left out when
  // they've none of either.
  quests: {
    done: ["defaria:first_light"],
    progress: { "defaria:gathering": [2, 0] },
  },
  // The block they respawn on (a bedroll, a block with `respawn`), if
  // they've used one: they come back there when they die, while it
  // stands. Left out when they haven't.
  respawn: [41, 101, 41],
  // The planet that block's on: it counts only there.
  respawn_planet: "defaria:home",
  // What decides the recipes they know: every item they've carried, by
  // saved name, and recipes learned otherwise, by id. Left out when
  // they've neither.
  recipes: {
    carried: ["defaria:log[wood=defaria:oak]", "defaria:stone"],
    learned: [],
  },
  // The clues they've found (`clues/` in a mod), by id. Left out when
  // they've found none.
  clues: ["fixture:plaque"],
  // Where they've been: the planets, the biomes of each, and the planet they
  // were last on.
  visits: {
    planets: ["defaria:home"],
    regions: [["defaria:home", "defaria:meadow"]],
    last_planet: "defaria:home",
  },
  // Only while they're respawning and the air there hasn't been checked: at
  // their respawn point ("bed"), or where players start ("start"). A file with
  // it has no `position`.
  checking_air: "bed",
}
```

An inventory has no slots: it's how many of each item it holds, limited only
by weight. A unique item (see `docs/modding.md`) is listed once per copy. A
fluid container holding fluid has `fluid`: the fluid's block id and how much,
in thousandths of a block, as chunks count fluid; containers holding
different amounts are listed apart. Fluid an item can't hold any more (it
isn't a container now, or it's more than it holds) is dropped with a
warning, the container kept. A worn tool has `wear`: how
many thousandths of its durability it has spent (left out for a new one); read
back, it's kept to the tool's durability at most, at which the tool is
broken, and dropped for an item that no longer wears. An item with something in it has `packed`, as in a chunk
(see "Chunk blob"), and is listed by itself. The
hotbar names kinds of items rather than holding them, so a slot can name
something the inventory has none of. A slot of a unique item, or of one with something in it, names one copy
of it too (`hotbar_copies`, since format 15); one that names none, or one
that isn't there, takes up any copy no other slot names.

Items are saved by name, like blocks in chunks: the item's id, then its
property values in brackets, sorted by property name, if it has any. An item
no loaded mod defines is kept: it's read as a missing item, which can be moved
and thrown but not used, and written back under the name it had, with its count,
`fluid`, `wear` and `data`, so it's itself again once a mod defines it. So is
one of a material no mod defines, and a container of a fluid none does. One
whose other properties changed comes back in its default state. Missing
items of a unique kind that are alike are listed once, with how many. A
hotbar slot that names a missing item is emptied. This holds
wherever items are saved: players' files, machines' and crates' slots,
graves, dropped items and items in tubes.

Each player's is written with the chunks, those of every planet being played:
every 30 seconds while they play, when the server stops, and soon after anyone
leaves or goes to another planet, which has the whole world saved, though not
within five seconds of the last save. A player who leaves is saved then too,
as they left. So a server that's killed seldom comes back with something both
in a crate and on the player who took it, or in neither ("Saves are synced to
the disk" in `docs/decisions.md` says when it still can). The file goes to
`<id>.json5.tmp` and is then renamed over the old one; a player who joins gets
what it says. A player without one (new to the world) starts as a new player,
on the ground where new players start, in survival (creative in headless runs
and tests), with a new player's inventory and hotbar. A client keeps which way
its player looks, so a player who joins is turned the way their file says by a
message of its own. A player's file that can't be read (newer than the build,
or damaged) is reported, to them in the chat too, and left alone: that player
starts as a new player, and nothing is saved over the file while they play, on
any planet. It's tried again when they next join. The name is only for
reading: who a player is is the file's name.

Format 3 moved the file from the world's `player.json5` to
`players/<id>.json5` and added `name` and `position`. Format 4 added
`look` to the position; a format 3 file still reads, its player looking
where new players do. Format 5 added `stats`; an earlier file's player
has every stat at its `start`. Format 6 added `script_data`, format 7 a unique
item's `data`, format 8 `quests` and format 9 `respawn`. A quest no mod defines any more
is kept, unseen, and comes back if the mod does; a goal's count past
what the quest asks for now counts as all of it. Format 10 added a tool's
`wear`, and format 11 `recipes`; an earlier file's player has carried
nothing, and knows what their inventory opens once they join. An item
or recipe no mod defines any more is kept, and counts again if the mod
does. So is the value of a stat none does. Format 12 added `clues`; an earlier file's player has found none.
A clue no mod defines any more is kept, unseen, and comes back if the
mod does. Format 13 added `planet` and `respawn_planet`; an earlier
file's are the planet the world starts on. A player sent to another
planet is saved there with no `position`, and arrives where new players
do; one whose `planet` no loaded mod has joins the world's first. Format 14
counts `wear` in thousandths of a use, where earlier files counted whole ones
(blocks mined): a worn tool in one reads as nearly new. Format
15 added `hotbar_copies`, and format 16 an item's `packed`; an earlier
file's items hold nothing. Format 17 added
`visits`, recording discovered planet ids, planet and biome id pairs, and the
last settled planet, and format 18 `worn`; an earlier file's player has
discovered nothing and wears nothing. The two were made apart, each without the
other's fields: 17 without those of 15 and 16 either. Format 19 has those of 17
and before.

What's worn in a slot the player hasn't any more, or doesn't go in it any
more, goes back with what they carry as they join, whatever it weighs. One
that no loaded mod defines stays on, as a missing item, doing nothing.

Format 20 added the optional `checking_air`. A pending bed check resumes at the
bed, and a pending fallback resumes at the start, including after a transfer.
Ordinary arrivals leave it out.

Format 22 has all of these. It reads 1–20; nothing wrote 21, so a file that says
it is one isn't read.

## `storage.json5`

What each mod's scripts keep for the world, beyond blocks' `data`: the
`storage` table of each mod (see `docs/scripting.md`), by mod id. Written
with the chunks (every autosave, and when the server stops), when it's
changed; a world whose mods have kept nothing has no file.

```json5
{
  format: 1,
  mods: {
    quests: { started: true, bells_rung: 4 },
  },
}
```

Values are plain: numbers, strings, booleans, lists and tables of them
(a whole number comes back as an integer). A file that can't be read
(newer than the build, or damaged) is reported, the mods' storage starts
empty, and nothing is saved over the file. The code is in
`crates/defaria_server/src/script/storage.rs`.

## Identity: the data folder's own files

```text
<data folder>/
  identity.pem         this install's key pair
  profile.json5        the player's name
  servers.json5        the saved servers, and their keys
  settings.json5       the player's settings
  profiles/            the frame profiler's recordings (see below)
  mod-cache/           mods fetched from servers, by hash (see below)
  worlds/              the saved worlds
  server-world/        a dedicated server's world, unless given --world
```

`identity.pem` is an ECDSA P-256 key pair, PKCS#8 PEM, made the first time
the game needs it and readable only by its owner: on macOS and Linux it's
created with mode 600 (never readable by others, even while it's being
written); on Windows it relies on the per-user permissions of `%APPDATA%`.
It's only ever put in place if there's no file yet, so two copies of the
game starting for the first time end up with the same key. The game presents it to
servers as a self-signed TLS client certificate (made afresh from the key
each time), and the player's id is the SHA-256 hash of its public key (the
certificate's DER `SubjectPublicKeyInfo`): the server reads it from the
handshake, so a client can't claim someone else's id. Single player, with
no handshake, uses the same id, so a world played alone and then hosted
keeps its player. Losing the file loses that player everywhere; a file that
can't be read is reported and left alone, and the game plays single player
as someone new, and refuses to join servers (where it would be a stray
player), until it's fixed.

`profile.json5`, written with the default name if it isn't there:

```json5
{
  format: 1,
  name: "Player",     // shown to others: at most 32 characters, trimmed
}
```

`settings.json5`: the player's settings, read as the game starts and
written whenever they change (on the Settings and Controls screens, and
the order of what's carried). Left out, a setting is its default. An entry
this version doesn't know (another version's) or can't read is reported and
left out, and the rest count; a file that doesn't parse at all is reported,
and the defaults are used. Either way what's left is written over it at the
next change. It has no format version: settings are added with defaults.

```json5
{
  volume: 0.8,        // how loud everything is, 0 (silent) to 1
  music: 0.5,         // how loud music is, 0 (none) to 1, times `volume`
  window: "windowed", // or "fullscreen"
  vsync: true,        // a frame each time the screen shows one
  frame_rate_limit: 0,    // frames a second at most, 30 to 240; 0: no limit
  brightness: 1,      // of the world, times the usual, 0.5 to 2
  smooth_edges: true, // smooths the edges of blocks
  field_of_view: 70,  // degrees seen up and down, 50 to 110
  speed_widening: 1,  // how much the view widens sprinting and flying, sways
  view_bob: 1,        // walking, and flashes as you're hurt: each 0 (not at
  screen_flashes: 1,  // all) to 1
  mouse_sensitivity: 1,   // times the usual, 0.1 to 4
  invert_mouse: false,    // moving the mouse up looks down
  distant_land: 0,    // levels of distant land past the loaded chunks,
                      // 0 (none) to 5, each reaching twice as far
  render_distance: 24,     // chunks out the land is loaded and drawn in full,
                           // 6 to 48, in single player
  simulation_distance: 8,  // chunks out the world runs (fluid, machines,
                           // random ticks), 2 to 32 and at most the render
                           // distance, in single player; past it, frozen
  switch_tools: "tools_only", // switch when holding a tool, "always" even
                              // with empty hands, or "never"
  interface_size: "large", // "small", "medium" or "large" (as big as fits the
                           // window)
  sort_items: "kind", // how what you carry is sorted: "kind", "heaviest"
                      // or "newest"
  show_frame_rate: false,  // the HUD's readouts: the frames drawn a second,
  show_coordinates: true,  // the voxel the player's feet are in,
  show_direction: true,    // and the nearest of eight compass directions
  show_minimap: true,      // the HUD's minimap
  show_waypoints: true,    // waypoints in the world and on the minimap
  show_profiler: false,    // the frame profiler
  show_looked_at: true,    // the name of what you look at, and how a machine or wire is doing
  bindings: {              // the actions rebound; the rest are the defaults
    jump: "KeyV",          // a KeyCode name (either side's Shift, Ctrl, Alt
    use: "MouseMiddle",    // or Super is the Left one), MouseLeft, MouseRight,
    command: "/",          // MouseMiddle, MouseBack, MouseForward, or one
  },                       // character: whichever key types it
}
```

The actions are `forward`, `back`, `left`, `right`, `jump` (twice
quickly: fly), `sneak`, `sprint`, `noclip`, `mine`, `use`, `drop`,
`inventory`, `recipe_book`, `quests`, `journal`, `map`, `waypoint`, `chat`,
`command`, `game_mode`, `pause` and `hotbar_1` to `hotbar_9`
(`defaria_core::settings::bindings`). An unknown action or key is
left out, as above; a function key, Enter, left click for `pause` or an
action's default isn't kept. A single letter or digit is that key
(`"V"` is `KeyV`); any other character is whichever key types it.

The distances apply to single player, as they're changed; a dedicated
server sets its own (`--radius` and `--simulation`), and `--radius` or
`--simulation` on the game's command line override them.

`profiles/frames-<n>.json`: what the frame profiler recorded in the last
minute of playing, saved by the button beside its switch on the Settings
screen (or by a scenario's `profile save`). Time in menus isn't recorded,
nor counted in when frames start.
The game never reads one. It holds times, counts and the names of the
engine's own systems, and nothing of the world, its players or the
computer. `defaria_core::profile::recording` writes it:

- `format`: 1.
- `counts`: how much there was to do as it was saved: `chunks`,
  `entities`, `meshes_drawn`, the distances in use, the window's size, and
  whether it's an `optimized_build` (1 or 0) with the `dev_features`.
- `frames` and `server_ticks`: the client's frames and the server's. Each
  has `all`, every one as `[start, length]`, with the GPU's time third
  where it's known, and `slowest`, the 200 slowest in detail: `at_ms`,
  `ms`, `gpu_ms`, `areas` (`[name, ms]`, which add up to `ms`) and
  `systems` (the few that took the most of it, as `[name, ms]`).
- `recorded_ms`: how long it had been recording, which `systems` covers.
- `systems`: everything timed since the profiler was turned on, which can
  be longer ago than the first frame kept, the most first: its `name`, what it's `of`
  (`game`, `extract`, `render`, `server` or `task`), its `area`, how many
  times it ran (`runs`), its time in all (`ms`) and its `worst_ms`.

Times are in milliseconds, and starts count from the first frame kept.

The area "Not accounted for" is when nothing that's timed was running: what
Bevy does between systems, or, when it's most of a slow frame, often the
system giving the processor to other programs. "Helping the server" is the
server's work, done by a thread of the client's while it waited, and
"Helping the game" the other way round.

`servers.json5`: the saved servers, as the Multiplayer screen lists them
(in the file's order, new ones last), each with its name (only shown;
the list shows the address of one without), its address, and once the
game has connected to it, its key's fingerprint (the SHA-256 hash of its
public key, as for players). Addresses are kept as `host:port`, the host
in lowercase (letters, digits, `-`, `_` and `.`, or an IPv6 address in
brackets), with the default port (25575) added to one given without a
port and brackets around a bare IPv6 address, and no two servers share
one: the address is what a server is known by. Addresses are normalized
as the file is read too, so one written by hand as `Example.org` is
`example.org:25575`. A server's certificate is self-signed, so the
first connection to an address trusts its key and remembers it here;
after that, a server at that address with another key is refused, with
an error saying so and showing the new key's fingerprint (as SSH's
`known_hosts`). **Trust new key** on the error screen connects expecting
exactly that key, and saves it in place of the old one once the server
has proved it holds it (and only if the old one is still the one saved);
a retry that fails or is called off keeps the old key. Removing the
`fingerprint` by hand trusts whichever key answers next.
Giving a server another address on the edit screen forgets its key too,
and removing it forgets the server. Connecting to an address that isn't
on the list (`--connect`) adds it, unnamed. The file is read again just
before every change, and written whole through a temporary file of its
own, so what another copy of the game changed meanwhile is kept.

```json5
{
  format: 2,
  servers: [
    { name: "Home", address: "example.org:25575", fingerprint: "9c1e…4b" },
    { name: "LAN party", address: "192.168.1.20:25575" },
  ],
}
```

Format 2 gave servers names; a format 1 file (addresses and
fingerprints alone) reads as a list of unnamed servers, and is written as
format 2 at the next change. A file of a newer format, or one that can't
be read, is an error: the game won't connect anywhere rather than trust a
server it can't check, and the list can't be changed until it's fixed.
So is one that can't be trusted to say which key a server has: a
`fingerprint` that isn't 64 hex digits, an address that isn't one, or two
entries for the same address. A first visit whose key can't be saved
fails to connect, since every visit would otherwise be a first.

A dedicated server's key is `server.pem` in the world's folder, the same
kind of file as `identity.pem`, made the first time, so the server keeps
its fingerprint across restarts (and when its world is moved). A server
with its world in memory makes a new key each start.

`mod-cache/` holds the mods servers sent (`src/mod_transfer.rs`; see
"Multiplayer" in `docs/modding.md`), so they aren't fetched again:

```text
mod-cache/
  5b0e…7d/             a mod, named by the SHA-256 hash of its files
    mod.json5
    blocks/…           its definitions, images and scripts, as sent
```

The hash covers every file's path and bytes (each with its length first,
in path order). A mod is written into a hidden folder beside its own and
renamed into place once it's whole, and checked against its name each
time it's used: one whose files no longer hash to it, or that holds
anything a mod doesn't send, is removed and fetched again. Each use
sets the folder's modified time; once the cache holds more than 256 MiB
(after a mod is added), the folders used longest ago are removed until
it doesn't, never the ones being played with. Half-written folders
(`.<hash>.<process>.<n>.partial`) more than a day old go too. Deleting
the folder is safe. The cache has no format version: a folder's name is
all there is to it.

## The map

The map is the client's own: the server neither reads nor sends it
(`crates/defaria_client/src/map.rs`). In single player it's in the world's
folder, `map/<planet>/`; on a server, in the data folder,
`maps/<the server's key fingerprint>/<planet>/`, so a server keeps its map
when its address changes, and two players of one install share it. Planets'
folders are named as they are in `planets/`. A world kept in memory keeps
its map there too. Deleting the folder forgets what was explored and
the player's waypoints, and nothing else.

A file `t.<x>.<z>.dfm` is a tile of 128×128 columns of blocks, column
`128x..128(x+1)` by `128z..128(z+1)`:

| Bytes | What |
|---|---|
| 4 | `DFMT` |
| 2 | the format, 1 (little-endian) |
| the rest | the tile, compressed (raw DEFLATE) |

Decompressed, it's 81,920 bytes: for each column, along `x` and then `z`,
the height of its top block less the height of the column before's (16
bits, wrapping; all the low bytes, then all the high ones), and then the
reds, the greens and the blues of its colour (sRGB). A height of -32768 is
a column that hasn't been explored.

Tiles are written every 30 seconds while they change, and on leaving the
planet or the world, each through a temporary file: in the background, but
as the world's left or the game stops. One that can't be made
sense of is reported, and starts empty; one of a newer format, or that
can't be read, is left alone and isn't written over.

`waypoints.json5` is the places the player has marked on the planet,
written as they change:

```json5
{
  format: 1,
  waypoints: [
    {
      name: "Home",      // at most 32 characters
      at: [120, 71, -8], // the block it marks
      color: 3,          // which of the theme's eight, from 0
      shown: true,       // in the world and on the minimap; one that isn't
    },                   // is on the map screen alone
  ],
}
```

One that can't be made sense of, or of another format, is reported and
left alone; what's marked then lasts until the player leaves the planet.

## Chunks and regions

Each planet has no edges, up and down included. It's stored a **chunk** at a
time, in its folder's `regions/`: 16×16×16 voxels, chunk `(cx, cy, cz)` covering voxels `16·cx ..= 16·cx +
15` on X and the same on Y and Z.

Chunks are grouped into **regions** of 16×16×16 chunks, one file per region:
chunk `c` is in region `floor(c / 16)` (on each axis), named
`r.<x>.<y>.<z>.dfr`, at index `(y · 16 + z) · 16 + x` within it, where `x`,
`y` and `z` are `c mod 16` (always positive).

Every chunk the game has generated is saved, edited or not, when it unloads and
when the game exits, so the world stays as it was first generated even if the
terrain generator changes. Edited chunks are also saved every 30 seconds, soon
after a player leaves or goes to another planet, and by the `save` command:
that's an autosave wherever this file names one. `SIGTERM` and `SIGHUP` (on
Unix) exit the game and a dedicated server as closing them does, saving all of
it (`src/signals.rs`); what's killed outright loses what changed since the last
save. A region file is rewritten whole, to `<name>.tmp` and then renamed over
the old file, so it's never left half written.

A world is played by one game or server at a time, which has the system lock
its `world.lock` meanwhile (`crates/defaria_core/src/save/lock.rs`): another
that opens it, or a player who deletes it, is told so, and nothing is written.
The system lets go of the lock when the process ends, even one that's killed,
so the file being there means nothing by itself. A volume that can't lock
files, as some network ones can't, doesn't stop two.

Every file of a world is written that way, and synced to the disk before it's
renamed, so a power cut leaves the old file or the new one, never an empty one.
(A volume that can't be asked to sync, as some network ones can't, takes them
unsynced.) As that takes the disk several milliseconds a file, a server does it
in the background: regions by the store's flush, and the others by `WorldFiles`
(`crates/defaria_core/src/save/files.rs`), which the world's planets share.
Those written at once are few, and written as a world or planet is opened
(`world.json5` and `planet.json5`), as `op` or `deop` runs (`ops.json5`), as a
dedicated server first starts (`server.pem`), or as damage is found (the
`.broken` copies). Only a server that's stopping waits for the disk. What can't
be written is kept in memory and tried again by the next save. Until then
players are told so in the chat, and a planet nobody's on stays loaded if what
it lacks is its own. If the last save fails too, the menu says so (or the chat,
when a mod reload restarted the world), and a dedicated server exits with an
error.

### Region file (`.dfr`), format 2

All numbers little-endian.

| Bytes | Field |
|---|---|
| 4 | Magic: `DFRG` |
| 2 | Format: `2` |
| 2 | Region size in chunks along each axis: `16` |
| 4 | Number of chunks saved, `n` |
| 10 × `n` | Table, sorted by index: `u16` index, `u32` offset of the chunk's blob from the start of the file, `u32` its length |
| … | The chunk blobs |
| 4 | Number of surface leaves, `m` |
| … | `m` leaves, sorted by index: `u16` index of a saved chunk, then its leaf |

Chunks that aren't in the table have never been saved, and are generated when
they're loaded. A region file that's damaged is renamed to `<name>.broken`
(and logged), and the region starts over. A chunk whose blob is damaged is
generated again, and the blob first copied to `c.<x>.<y>.<z>.broken` in the
same folder (the chunk's coordinates, in chunks; `.broken.1` and on if
another is there); if it can't be copied, the region isn't saved. Players
are told of both in the chat.

A chunk's **surface leaf** says where the sky stops in each of its 16×16
columns, for the surface tracker (`crates/defaria_server/src/light/surface.rs`),
which reads it without decoding the chunk: for each column 0 if nothing in it
stops full sky light coming straight down, or 1 + the height in the chunk of
the highest voxel that does. It's a byte `0` and one height for a chunk with
the same height in every column, or a byte `1` and 256 heights, `x` fastest.
Saved chunks with no leaf here stop the sky nowhere. Format 1 had no leaves.

### Chunk blob, format 11

| Bytes | Field |
|---|---|
| 1 | Format: `11` |
| rest | The payload below, zlib-compressed |

A chunk of format 10 still reads: it's the same, but its items hold nothing
(`packed`, below). The game saves format 11.

The payload uses unsigned LEB128 varints (seven bits a byte, lowest first, the
top bit set on every byte but the last).

```text
varint  the world's time (`world.json5`'s `time`, in ticks) the chunk
        was simulated until: when it was saved
varint  palette length P (at least 1)
P ×     varint name length, then the name in UTF-8
packed  4096 voxels, B bits each, B = ceil(log2 P)
        (0 bits when P is 1: the chunk is one block)
varint  H, the number of voxels holding two halves
H ×     varint voxel index, then varint palette index of the low
        half, then of the high half
varint  fluid palette length Q (0 for a chunk with no fluid)
Q ×     string: a fluid's block name
packed  4096 voxels' fluid, C bits each, C = ceil(log2 (Q + 1)):
        0 for none, else 1 + its index in the fluid palette
        (0 bits when Q is 0)
varint  F, the number of voxels with fluid that isn't a full block
F ×     varint voxel index, then varint amount (1 to 999)
varint  E, the number of block entities
E ×     varint voxel index
        string kind: the id of the block that has it
        varint part count N
        N ×  string key, varint version, value
varint  S, the number of scheduled ticks
S ×     varint voxel index, then varint the world tick it's due at
varint  S, the number of entities saved with the chunk
S ×     string kind (`item`, `tree` or `rain`), then value: its data
varint  D, the number of voxels whose block is damaged
D ×     varint voxel index, then varint damage of the block or its low
        half, then of its high half (0 to 65534)
```

Strings are a varint length in bytes, then UTF-8.

The **time** is what catching up on load goes by (#129): a chunk is saved
when it unloads if it was edited or has never been saved, and also if
it has block entities (machines), edited or not, so theirs is when they
stopped. Format 8 added it; older chunks aren't read.

The **entities** are those lying in the chunk when it was saved, each
written and read by the feature of its kind. Format 9 added them. A
dropped item (`item`) is a table: `pos`, a list of three floats (the
middle of the bottom of its box), `item`, its saved item name (as in a
player's file), `count`, `age` in seconds, and for a fluid container
holding something, `fluid` (the fluid's block id) and `amount` (in
thousandths of a block), for a worn tool `wear` and for a unique item
whose data a script changed `data` (both as in a player's file). One
that can't be read is dropped with a warning; one whose item no mod
defines is kept, as in a player's file. An
item in a tube (`carried`) is a table of the same but `count` (it's
always one), `pos` and `age`, with the voxel of its tube (`tube`), the
one it came from (`behind`), how far through it is (`along`) and where
it's going (`to`, `face` and `group`). Entities of a kind nothing reads
are kept and saved again as they were.

A `rain` entity records what of its planet's rain the chunk has had
(`world::RainHad`), so it's given only the rest: a list of how far its
hollows have risen since the world began and how far its puddles have
spread, each in steps (`fluid::soak`). A chunk with none has had none.

A `tree` entity records the part of one natural tree in this chunk.
Its list holds the feature id, root x, y and z in world coordinates,
trunk height (1 to 64), and a list of voxel indices in increasing
order. Script-grown trees append their growth tick, so a new tree at
the same root cannot support leaves beyond its own crown. Terrain
trees and earlier records have no tick. A tree in a shape of its own
(from a structure) ends with another list: how far its leaves may be from
a log and stay up (1 to 255), how far sideways its logs are from its root
(0 to 8), and the voxel indices of those of its parts that are logs; its
height is its highest log's over the root, and one more. A tree with an
upright trunk, whose logs are those in the root's column, has no such
list. A voxel shared by two crowns
occurs in both lists. Replacing a block removes its membership.
The existing format 10 entity list
carries these records, so old chunks stay readable. Unmarked logs
and leaves are treated as placed. Leaf timers are rebuilt on load.

**Damage** is what hits have taken off a block, less what has mended by
the chunk's time (see "Mending" in `docs/modding.md`): a share of its
hardness, of 65535, which would break it, so it holds if a mod changes how
hard the block is. When a block was last hit isn't saved: it loads as if
that was at the chunk's time, so it has mended for as long as the chunk
was away, less the planet's delay. (So damage saved before blocks mended by
themselves goes the same way.) One that's whole by then has no entry. Entries
are in increasing index order. One in a voxel whose block no mod defines
any more is lost, though the block is kept. Format 10 added it.

A **block entity** is data a voxel keeps beyond its block state (see
`docs/modding.md`). Entries are in increasing index order. Each has
*parts*, one per feature that adds one (the block's plain `data` is the
part `data`), sorted by key, each with the version of its own form, so a
feature can change how it saves without the chunk format changing. When
loading, an entry whose block no mod defines any more is kept with the
block (see the palette, below), and one whose voxel isn't that block any
more, or whose block no longer has a block entity, is dropped; a part no
feature adds is dropped, and one at a version its
feature can't read starts over from the block's defaults. A voxel whose
block has a block entity but that has no entry gets a new one.

A **scheduled tick** is a block's script asking to run its
`on_scheduled` hook later (`block:schedule(ticks)`, see
`docs/scripting.md`): the world tick (`world.json5`'s `time`) it's due
at. Entries are in increasing index order, at most one a voxel. One
that came due while its chunk was unloaded runs soon after the chunk
loads.

A **value** is a tag byte and what it says follows:

| Tag | Value | Followed by |
|---|---|---|
| 0 | false | |
| 1 | true | |
| 2 | integer | varint, zigzag-encoded (`(n << 1) ^ (n >> 63)`) |
| 3 | float | 8 bytes, an IEEE 754 double |
| 4 | string | string |
| 5 | list | varint count, then that many values |
| 6 | table | varint count, then that many string keys, each followed by a value |

Lists and tables nest at most 128 deep: a script's data 32, a mod file's 64,
and what's around them where a crate in a crate in a crate holds an item
with data.

The parts the base game saves:

| Key | Version | Who has it | Value |
|---|---|---|---|
| `data` | 1 | blocks with `block_entity: { data }`, and scripts | a table of plain values |
| `energy` | 1 | machines with `energy` | the integer energy stored |
| `tanks` | 1 | machines with `tanks` | a table by tank name of `{ fluid, amount }`, the fluid's block id and the amount in thousandths of a block; an empty tank is left out |
| `slots` | 3 | machines with `slots` | a table by group name of lists, a table per slot: `{}` when empty, or `{ item, count }`, the item by its saved name (as in players' files), with `fluid` (a block id) and `amount` for a fluid container holding some, `data` (a table) for a unique item whose data a script changed, `wear` for a worn tool (as in players' files), and `packed` for a block's item with what the block held in it (below) |
| `grave` | 2 | gravestones (blocks with `grave`) | `{ carried, worn }`: a list of what its player carried, a table per stack as a slot's (`{ item, count }`, with `fluid`, `amount`, `data`, `wear` and `packed` as in `slots`), and a table of what they wore, by slot, each as such a stack. Version 1 was the list alone |
| `laid_item` | 1 | items put down (blocks with `laid_item`) | `{ stack, turn }`: the item, a table as a slot's, left out where nothing lies; and how many quarter turns it's turned, counter-clockwise from above, from 0, its top to the north, to 3 |
| `recipe` | 1 | machines with `recipes` | `{ recipe, ticks }` while one is running: the recipe's id (`defaria:smelt_ore[ore=defaria:iron]` for one of a templated recipe's materials) and how many of its network ticks have run; `{}` when none is. Its inputs were taken when it started, so they're in no slot |
| `status` | 1 | machines with a `script` | what the script last said it's doing (`m:set_status`), a string of at most 40 characters, empty for nothing |
| `pipe` | 1 | conduits on a network the `fluid` solver runs (pipes) | a list of `{ fluid, amount }`, the fluid's block id and the amount in thousandths of a block: the pipe's share of its network's fluid when its chunk was saved; an empty list when it held none |
| `sides` | 1 | machines with item or fluid ports | a list of changes from the mod's layout. Each has `kind` (network id) and `face`. A closed face has just those two. Otherwise `source` names a declared face on the same network and `role` is input, output or store. Both faces are local direction names, with north the front for machines with a facing. |
| `blocked_faces` | 1 | conduits with a face blocked with a wrench | an int, a bit for each side, `1 << side` with up 0, down 1, north 2, south 3, east 4, west 5; only while some face is blocked: a conduit with every face open has none |

An item with something in it (a crate that was broken with its items in it)
has **`packed`**: `{ block, parts }`, the block it was, by id, and what its
block entity saved, a table by the parts' keys of `{ version, value }`, each
as it is in a chunk. Its slots' items have `packed` of their own, at most
three containers deep. Parts and items no loaded mod knows are kept as they
are elsewhere, and one whose block no mod defines keeps all of it. A
dropped item or one in a tube has it too.

Every conduit (wire, pipe, tube) has a block entity, but a block entity
with no parts to save (a wire or tube with every face open) gets no
entry: it's made afresh when its chunk loads.
A fluid network's fluid is kept for the network, not per pipe, and
saved with the networks in `conduits.json5`. Just before a chunk is
saved, each of its pipes also gets a copy of its share of its network's
fluid (divided by capacity) in `pipe`: when the chunk loads, a pipe
`conduits.json5` lists drops its copy, and one it doesn't gives what it
holds to its network; either way it's emptied. The server rebuilds the live ports from the voxel's
state and any saved side changes. A machine without side changes uses
the mod's ports. The voxel's state also says whether it's working. A tank or slot group the block doesn't have
any more is dropped, as are slots past a group's count; items no mod defines
are kept. A group limited by weight (`max_weight`) has no count: it's saved
the same way, and everything in it is kept as it loads, over its limit too
(nothing more goes in until it's under). Its empty slots go and stacks of a
kind are put together, so one saved as a number of slots loads as it is. A running recipe no loaded mod defines is kept beside what the
machine runs next, as `missing: { recipe, ticks }`, since it has taken its
inputs, and goes on once a mod defines it again.

A voxel holds a fluid (a block with `fluid` set, such as water) in a layer
of its own, beside its block: a voxel of water alone is air with water in
it, and a slab in a pond is the slab with half a block of water. The
fluid's amount is in thousandths of a block. Most fluid is full, so only
the voxels that aren't are listed, in increasing index order; a voxel
with fluid that isn't listed holds a full block of it. A listed voxel
with no fluid is an error. On loading, a fluid no mod defines any more is
kept as blocks are (below), unless another flows into the voxel, one that
isn't a fluid any more is dropped from every voxel it was in, a voxel's
fluid is cut to the room its block leaves now
(`fluid_room`), and dropped where that's none, and a block that's become
a fluid is air holding a full voxel of it.

Voxels are in the order `index = (y · 16 + z) · 16 + x`. Each voxel's value is
its index into the palette, packed least significant bit first into
`ceil(4096 · B / 8)` bytes.

The palette lists block states by name: the block's id, plus its property
values in the block's property order (sorted by name) if it has any, as in
`defaria:lamp` and `defaria:log[axis=x,wood=defaria:birch]`. A material
property's value is the material's id, or `none`. Air is `air`. Names, rather than the game's internal
state numbers, keep saves valid when mods are added, removed or reordered. When
loading, a state whose properties changed becomes its block's default state.

A block no loaded mod defines is air while the world is played, and one of
a material none does is of its block's default one, but the chunk keeps its
name and its block entity (`crates/defaria_core/src/world/kept.rs`) and is
saved with them where they were, so it's back once a mod defines it. What
changes of the rest of its state meanwhile (which way it faces) is saved in
the name. A block put in its place, or breaking what shows there, takes it
for good. Its scheduled ticks and damage aren't kept.

A voxel holding two halves (a double slab, see "Halves" in
`docs/modding.md`) is saved as the engine's `combined` state for the
axis they split it along (`combined[axis=y]`), and its two halves are
listed after the voxels, in increasing index order: each by its
palette entry, the one on the low side (west, down or north) first.
The palette has the halves' names whether or not a voxel of the chunk is
one alone. When loading, each half is read as above; if no mod defines one
the voxel shows the other alone, and both are kept as above, and if the
two don't fit together any more it keeps the first. A `combined` voxel with no halves listed is
air.

An all-air or all-dirt chunk takes about 15 bytes and a chunk of hillside a
few hundred, against 8 KiB in memory; a freshly explored area averages about
45 bytes a chunk.

## Saved fires

The `burning` block entity part stores remaining and total ticks. Version
2 also stores the heat of the fire and its buffer, plus any interrupted
fires with their remaining ticks and buffered energy. Version 1 has no
fuel identity. Its remaining time works for ordinary jobs. Existing
recipe progress resumes when a fuel of sufficient heat is available.
