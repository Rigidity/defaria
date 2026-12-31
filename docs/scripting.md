# Scripting

Mods describe what blocks, items and machines are in JSON5
([modding.md](modding.md)). Scripts are for what data can't describe: what
something *does*. They're written in [Luau](https://luau.org), a fast,
sandboxed dialect of Lua 5.1 with optional types (why Luau: see
`docs/decisions.md`).

Blocks, items and trees name a script with `script` (see
[modding.md](modding.md#scripts)), and its hooks run as things happen to
them. A machine is a block, so it names its script the same way, and has
hooks and an API of its own besides ([Machines](#machines)).

## Types for your editor

[`docs/defaria.d.luau`](defaria.d.luau) describes the whole API in
Luau's types: block and machine handles, `world`, `net`, `log`,
`commands`, `storage`, players, items and every hook's signature. Point
[luau-lsp](https://github.com/JohnnyMorganz/luau-lsp) at it
(`luau-lsp.types.definitionFiles` in VS Code's settings, or
`--definitions=docs/defaria.d.luau` on the command line), with its
platform set to standard Luau (`luau-lsp.platform.type: "standard"`)
rather than Roblox, whose own `Player` and `Light` would clash, for
completion and type checking in your mod's scripts. Hooks' types are
named after them (`on_tick`), to see what each is handed; annotate a
hook's arguments to check it: `function on_tick(m: Machine, dt: number)`
(a hook is a global function, so it can't be given the type itself).

`cargo quick-test` checks that it names every hook and everything in the
shared globals, and that a block handle and what `world` hands back have
just what it declares; when the API changes, change it too.

## Where scripts go

Each mod's scripts are `.luau` files in its `scripts/` folder. A script's
id is its mod's id and its filename without the extension, like every
other id: `scripts/furnace.luau` in mod `defaria` is `defaria:furnace`,
and `scripts/machines/pump.luau` is `defaria:pump`. In a mod's
files, `"furnace"` means `<this mod>:furnace`.

A `.luau` file anywhere else in a mod is reported and ignored.

## Hooks

A script implements **hooks**: global functions whose names start with
`on_`, which the engine calls when something happens. Scripts don't run
every frame, only when a hook is called; a script that doesn't define a
hook costs nothing for it.

```lua
-- scripts/counter.luau, a machine's script
local count = 0

function on_tick(m, dt: number)
	count += 1
	log.info("ticked", count, "times")
end
```

Every script in every mod loads when the game starts: its top level runs
once, defining its hooks (and anything else it keeps). Variables at a
script's top level keep their values between calls, but they're shared by
everything that uses the script and they're lost when the scripts reload,
so state that belongs to one block goes in its saved data ([Data](#data)).

A global function whose name starts with `on_` but isn't one of the
engine's hooks is never called, so loading warns about it, naming the
hook it's nearest to, if one is near (a `both` mod's scripts load on
the server and the client, so each warns):

```text
WARN mods/mymod/scripts/lamp.luau: `on_used` isn't a hook, so nothing calls it; did you mean `on_use`? (`mymod:lamp`, on the server)
```

Name helper functions without the `on_` prefix, or make them `local`.

The hooks themselves and what they're passed are below, for
[blocks and items](#block-and-item-hooks), for
[machines](#machines) and for [the client](#the-client).

## Sides

The game always runs as a server and a client, even in single player
(see "Multiplayer" in `docs/decisions.md`): the server decides the
world, and a client draws its copy of it and sends what its player
does. A `both` mod's scripts (the default) load on both, the same way,
with the same sandbox and limits, so a module one side uses the other
can too; a `server` mod's load only on the server, and a `client` mod's
only on the client (see `side` in `docs/modding.md`). A server sends its
`both` mods, scripts included, to the clients that join it. The `side`
global says which a script is running on: `"server"` or `"client"`.

Each hook belongs to a side. The gameplay hooks, the
[block, item](#block-and-item-hooks) and [machine](#machines) hooks,
run only on the server; a client never calls them, even though it has
the same scripts. A client calls [its own](#the-client): `on_join` and
`on_message`. `on_message` is on both sides, for what the other sent
([Messages](#messages)).

Each side can read the world the same way: [block handles](#blocks) and
[`world`](#the-world). Changing it is the server's: on a client the
world is read-only, and a client script asks the server's scripts to
change something by sending them a message.

## Block and item hooks

A block's script (`script` in its file) can define:

| Hook | When |
|---|---|
| `on_watered(m)` | A watering can transferred fluid into this soil tank. The machine sees the new amount. Does not change a scheduled tick. A full plot, rain and sprinklers do not trigger it. |
| `on_use(block, player)` | A player used the block: right click on it. Using a block whose script defines this doesn't place a block against it; sneaking with something in hand does. On a machine it takes the click from the machine's screen, and with a wrench in hand the wrench takes it. `player` may be nil for uses that aren't a player's. |
| `on_placed(block)` | The block was put in its voxel, by anyone: a player, a script, a scenario. One placed with [something in it](modding.md#taking-blocks-up-with-what-they-hold) has it back by then, its `data` too, so set only what isn't there yet (`block.data.count = block.data.count or 0`). The ticks it had asked for aren't kept with it: ask again here. |
| `on_broken(block, old)` | It was replaced by another block (air, when broken). `block` is the voxel as it is now, and `old` what was there: `{ id, name, state }`. Its block entity, and with it its `data`, is already gone (a machine's too: it gets a block handle, not its machine handle). |
| `on_neighbour_changed(block, face)` | The block on that face of it (`"up"`, `"north"`, ...) changed, or its properties did. |
| `on_random_tick(block)` | Now and then, at random: about once a minute on average. For things that grow or spread at their own pace. |
| `on_scheduled(block)` | The tick it asked for with `block:schedule(ticks)` came ([Scheduled ticks](#scheduled-ticks)). |
| `on_hit(block, player, hit)` | A player's hit is about to land on it, and this says what it does ([Hits](#hits)). |

An item's script can define `on_use(item, player)` too: a player used
the item in hand (right click) and the click didn't use the block it's
on (a block whose script defines `on_use`, a machine's screen, a wrench
on a conduit). Shift and right click puts an item that places no block
[down](modding.md#items-put-down) instead, where it can lie: for a script that
goes by `player.sneaking`, set the item's
[`uses_shift`](modding.md#items). In survival they need one of it for the hook to run (and one
that isn't broken, if it's a tool), and returning `true` uses one up. A script that both a block and an item
name gets both uses in its one `on_use`: its first argument is a block
handle for the block's and an item table (`{ id, name, state }`) for the
item's. A unique item's table has `data` too: the copy in use's own (the
one their hotbar slot names), which starts as the item's `data` and is
changed as a block's `data` is, kept if the hook succeeds:

```lua
-- scripts/journal.luau: a unique item counting the pages written in it.
function on_use(item, player)
	item.data.pages += 1
	player:tell("page " .. item.data.pages)
end
```

```lua
-- scripts/switch_lamp.luau: using it turns it on and off.
function on_use(block, player)
	block:set_state({ lit = not block.state.lit })
	block.data.switched += 1
end
```

Hooks run with the simulation (60 times a second), on the tick after
what caused them, and what they change are ordinary edits: they're lit,
drawn and saved like a player's, and run the hooks they cause in turn, a
tick later. A block whose script doesn't define a hook costs nothing for
it. An `on_neighbour_changed` for a face, or an `on_random_tick`, that's
still waiting to run isn't queued again: when it runs, it sees the block
as it is by then. When a block's hook fails, that voxel's script is
disabled until the scripts reload or another block is placed there (but
an `on_broken` that fails disables nothing, as its block is gone); when an
item's does, that item's script is.

### Hits

A player in survival mines a block by hitting it (see "Mining and tools"
in [modding.md](modding.md#tools)). What each hit does is worked out from
the block and the tool, and then scripts can change it, just before it
lands:

| Hook | Whose |
|---|---|
| `on_hit(block, player, hit)` | The block's script. |
| `on_hit(item, player, hit, block)` | The script of the item in hand (the block comes last), `item` as in `on_use` (a unique one's `data` too). |
| `on_block_hit(block, player, hit)` | Each mod's main script, for every block. |

`hit` is `{ damage, item, heat, block }`: how much hardness it's about to
take off, the item in hand (nil for none, or a broken tool), how hot that is (0 to 1; 0 for one
that doesn't [heat up](modding.md#tools-that-heat-up)) and the block hit, `{ id, name, state,
tool }` (the half, in a voxel of two, where `block.id` is `"combined"`; its
`tool` is as `block.tool`). Return a
number to take that much off instead, `false` or 0 for none, or nothing to
leave it. They're asked in that order, each given the damage the one before
left. A hit with something that can't damage the block is asked about too,
with a `damage` of 0, so a script can let a block be mined by something no
tool kind says:

```lua
-- scripts/brittle_ice.luau: anything breaks it, faster at noon.
function on_hit(block, player, hit)
	return if world.time().daylight > 0.9 then 1 else 0.25
end
```

```lua
-- scripts/prybar.luau, an item's: twice as hard on what's cracked already.
function on_hit(item, player, hit, block)
	if block.damage > 0 then
		return hit.damage * 2
	end
end
```

A hit that ends up doing damage wears the tool as usual, if the block needs
one of its kind. The hooks run as the hit lands, each within its own step
budget, so one that says nothing costs little. They aren't called for
creative players, whose hits break anything, nor for a block that's
`mineable: false`, such as a gravestone, which nobody mines. A script that both a block and an item name defines one
`on_hit`: only the item's call has a fourth argument, the block.

### Felling trees

A tree whose feature has [`felling`](modding.md#chopping-trees) comes down
whole. The hit that finishes it asks scripts what happens, before anything
of the tree changes:

| Hook | Whose |
|---|---|
| `on_fell(tree, player)` | The tree's script (`script` in its feature's file). |
| `on_tree_fell(tree, player)` | Each mod's main script, for every tree. |

`tree` is what's about to happen:

| | |
|---|---|
| `tree.id` | The feature it grew from: `"defaria:sailwood"`. |
| `tree.root` | Where it grew, a `vector`: the voxel above the ground. |
| `tree.block` | The log hit, a block handle. |
| `tree.logs` | The logs coming down, a list of block handles, the one hit first. |
| `tree.item` | The item in hand, `{ id, name, state }`. |
| `tree.wear` | How many uses of its [durability](modding.md#items) it costs the tool. |
| `tree.drops` | Where the logs go: `"player"`, to them, and by the log what doesn't fit. |

Return nothing to let it fall so, `false` to keep it up, or a table to
change any of three things:

- `logs`: which of `tree.logs` come down, a list of them (or of their
  positions). The rest stand.
- `wear`: how many uses it costs the tool instead.
- `drops`: `"player"`, `"world"` (each log's drops lie where it was) or
  `"none"`. What rested on the logs (a torch) is the player's either way.

```lua
-- scripts/great_oak.luau: it leaves a stump, and its logs where they fell.
function on_fell(tree, player)
	local falls = {}
	for _, log in tree.logs do
		if log.pos.y > tree.root.y then
			table.insert(falls, log)
		end
	end
	return { logs = falls, drops = "world" }
end
```

They're asked in that order, each given what the one before left; once one
returns `false`, the rest aren't asked. That hit then does nothing: the
tool isn't worn, and the log keeps the cracks it had, so the next hit asks
again. A hook can change any of the tree's logs, besides the blocks a hook
always can, so one can take the tree down its own way and return `false`
(it may call `block:destroy` once more for each of `tree.logs`). A log it
made another block isn't cut.

The hooks run as the hit lands, each within its own step budget. One that
fails is disabled until the scripts reload, and the tree falls as if it
had said nothing. They aren't called for a single log cut from a tree (a
sneaking player's, say), nor where the log hit wouldn't fit in the
player's inventory, which cuts nothing. A creative player's hits only
break the block they're on.

### Shaping trees

A tree's form can take each tree's shape from a script
(`forms: [{ script: "crooked_oak" }]`, see
[modding.md](modding.md#trees-in-shapes-of-their-own)). As the land is
made, its `on_shape(tree)` says where every log and leaf goes:

```lua
-- scripts/leaning_oak.luau: a trunk that leans one way or another.
function on_shape(tree)
	local lean = if math.random() < 0.5 then vector.create(1, 0, 0) else vector.create(0, 0, 1)
	local at = vector.zero
	for y = 1, math.random(5, 8) do
		tree:log(at)
		if y % 3 == 0 then
			at += lean
			tree:log(at)
		end
		at += vector.create(0, 1, 0)
	end
	for x = -2, 2 do
		for z = -2, 2 do
			tree:leaves(at + vector.create(x, 0, z))
		end
	end
end
```

| | |
|---|---|
| `tree:log(at, state?)` | Puts a log at `at`, a `vector` from the tree's root (`vector.zero`, which needs a log), rounded down. It's the `log` of the tree's feature, with the property values in `state` changed: `{ axis = "x" }` for one on its side. |
| `tree:leaves(at, state?)` | Puts leaves there, unless a log is, whichever came first. |
| `tree.id` | The feature: `"defaria:sailwood"`. |
| `tree.pos` | Where in the world its root is: the voxel above the ground. |

Blocks may be 8 sideways from the root and 0 to 63 up. The rest is as for
any tree: what's in the way of one, felling and leaves decaying.

The land is made a chunk at a time, on several threads, in any order, and
a tree that crosses from one chunk to the next is shaped for each. **The
same tree must come out every time**, so these scripts run apart from the
rest:

- `math.random` starts from the world's seed and the tree's place, for each
  tree. Use it for anything that varies.
- The script runs from its top for each tree, and so does what it
  `require`s: nothing it keeps lasts to the next. A `local` table of
  sizes or a helper from another script is fine; a count of trees isn't.
- It gets `math`, `vector`, `bit32`, `log`, `require` and most of `table`
  (`insert`, `remove`, `sort`, `concat`, `clone`, `find` without a start,
  `move`, `create` and `unpack`). There's no `world` or anything else of
  the game's, no `pcall`, `string` or `coroutine`. Text in backticks works
  (`` log.info(`{height} high`) ``), and a table's says only `table`. Keep these scripts in files of their own: every script also
  loads with the others, on both sides, where `on_shape` is never called.
- Don't go through a table whose keys are tables or functions with `for`
  or `pairs`: their order is different every run. Lists, and names or numbers as keys,
  are fine.

A tree may take 50,000 steps (some hundreds of blocks take a few
thousand) and 2 MiB of memory. That counts every table and text the script
makes, those it's done with too; vectors and the tree's own blocks are
free. Time isn't limited, as a slow computer would then grow other trees;
the `table` functions cost a step for every 16 entries they go through. One that fails isn't grown at all, anywhere
it would reach, and the first of each form's is logged. `content-check` and
the editor shape a few of each, twice, and report errors, and trees that
came out different.

Changing such a script reloads the mods and restarts the world, as
changing a definition does. Land already saved keeps the trees it has;
new land gets the new ones, so a tree across the border between them may
not match.

### Blocks

A hook's `block` is a handle on a block by position:

| | |
|---|---|
| `block.pos` | Its position, a `vector`. |
| `block.id` | Its block's id: `"defaria:stone"`, or `"air"`. A voxel's fluid isn't its block: under water, it's `"air"`, or a slab's. A voxel holding two halves (a double slab) is `"combined"`, its one state value its `axis` (`x`, `y` or `z`). |
| `block.name` | Its state's name: `"Granite Iron Ore"`. |
| `block.state` | Its property values, a table: `true`/`false` for the properties whose values are `"true"`/`"false"`, text otherwise (`block.state.rock == "defaria:granite"`). |
| `block.data` | Its block entity's data, a table, or nil for a block with no `block_entity` (see [Data](#data)). |
| `block.light` | The light in its voxel, `{ sky, red, green, blue }`, each 0 to 15, or nil where none is worked out yet. A solid block's own voxel is dark: read the light of the voxel next to it (`block:neighbour("up").light`). |
| `block.fluid` | The fluid in its voxel, `{ id, amount }` (`{ id = "defaria:water", amount = 1000 }`, in thousandths of a block), or nil for none. Flow moving fluid around a block doesn't count as a neighbour changing. |
| `block.damage` | How damaged it is, from 0 to nearly 1, where it would break (of two halves, the more damaged's). It gets less as the block [mends](modding.md#mending). |
| `block.tool` | The tool it needs to be mined, `{ kind, level }`, or nil if it breaks by hand (and for a voxel of two halves, which may need one each: see `hit.block`). |
| `block:set_damage(share)` | Damages it that much, from 0 (as good as new) up to nearly 1: it never breaks it, which `block:destroy()` does. Both halves of two. It [mends](modding.md#mending) from there as after a hit. Returns whether it changed. |
| `block:stat(name)` | A stat of its state (`hardness`, `weight` or one of the block's `stats`), or nil. |
| `block:is(matcher)` | Whether its state is one a matcher matches, written as in mod files (see `world.item_is`): `block:is("#rock")`, `block:is({ block = "defaria:soil", when = { turf = "defaria:fern_grass" } })`. |
| `block:neighbour(face)` | The block next to it on that face, or nil if that isn't loaded. |
| `block:schedule(ticks)` | Runs its `on_scheduled` `ticks` world ticks from now (20 a second; a whole number from 1 to 2^31). Returns whether it's scheduled: false if the block isn't loaded. See [Scheduled ticks](#scheduled-ticks). |
| `block:scheduled()` | How many ticks until its `on_scheduled` runs (0 for one that's due), or nil if it hasn't asked for one. On a client, an error. |
| `block:laid_item()` | The item lying there, if it's an [item put down](modding.md#items-put-down): a table as `player:items()` lists one, with its `data`, a copy, if it's unique. Nil for any other block. On a client, an error. |
| `block:set_state(values)` | Sets some of its properties: `block:set_state({ lit = true })`. Returns whether it changed. A property or value the block doesn't have is an error, as is a state with less room for fluid than the voxel holds (fluid is only ever moved). |
| `block:set(id, values?)` | Makes it another block, in its default state or with some properties set: `block:set("defaria:stone", { ore = "defaria:brindle" })`. Returns whether it changed; it doesn't where the voxel holds a block or fluid no loaded mod defines, or a block of a material none does, which would be lost. `block:set("air")` clears it, showing and dropping nothing (`block:destroy` breaks it), and breaks what stood on it and needed it, a plant with a `support` (a plant set where it can't stand breaks too). It's an error to put fluid in a voxel or replace fluid (a machine's tanks pour and draw it): to make a block where there's more fluid than it leaves room for (`fluid_room`; a voxel's fluid isn't its block, so a voxel of water is air with water in it), or to replace a block that has a block entity (a machine, a pipe, a block with `data`), which would lose what it holds, or to make one from another block unless the new block opts in with `block_entity.script_placeable`. Plain blocks it may make from air or turn into others (moss spreading over stone), so a script can make or remove what mining a block gives. |
| `block:destroy(options?)` | Breaks it, both halves of two, as mining does: bits of it fly off with its sound, what a machine's slots hold spills, an item put down is left lying there, and what stood on it breaks too (for nothing, unless it `drops_unsupported`, or has something in it: then it lies there with that). `block:destroy({ drops = true })` leaves what mining it with nothing in hand gives (its `drops` that need no tool, or its item) lying there, and what's given by what stood on it: a block's own item [keeps what it held](modding.md#taking-blocks-up-with-what-they-hold), its slots, tanks and `data` too, rather than spilling it. Any block, one that's [`mineable: false`](modding.md#tools) too, but a gravestone, which is an error; without `drops`, a block with a block entity loses what it holds but in slots or put down. One of a material no loaded mod defines is lost as if mined, and doesn't come back with the mod. Returns whether there was a block to break. A hook may call this and `world.drop` 16 times between them; a 17th is an error. |

A hook can change only its own block and the six next to it
(`block:neighbour(face):set(...)`); changing anything further is an
error (`world.place_feature`, a [machine’s](#machines) `m:drill()`, and the logs of a
tree [being felled](#felling-trees) aside). An item's `on_use` can change the block the player looks at and
the six next to it. Any loaded block can be read; the `data` of one out
of reach is a read-only copy. A position further
than 2^30 from the origin on any axis is an error.

Handles last as long as the hook they were given to. Keeping one in a
variable and using it in a later call is an error.

### The world

`world` is a global, read-only:

| | |
|---|---|
| `world.block(pos)` | A handle on the block at `pos` (a vector, or `x, y, z`), or nil if it isn't loaded. |
| `world.block_def(id)` | What a block is: `{ id, name, properties, script }`, with `properties` each property's values (`properties.lit == { "false", "true" }`), or nil if there's no such block. |
| `world.item_def(id)` | What an item is: `{ id, name, block, script, tags }`, `block` the id of the block it places and `tags` a list (a block's item has its block's tags too), or nil if there's no such item. |
| `world.item_is(item, matcher)` | Whether an item (a table as hooks are given, `{ id, state }`, or an id for its default state) is one a matcher matches, written as in mod files ("Matching blocks and items" in `docs/modding.md`), as a Lua string or table: `world.item_is(item, "#fuel")`, `world.item_is(item, { item = "defaria:planks", when = { wood = "defaria:sailwood" } })`. Ids name their mod. `not` is a Lua keyword, so it's written `{ ["not"] = ... }`. A tag or id no mod has doesn't match (it's no error), so a script can ask about other mods' content; a malformed matcher is an error. |
| `world.material_def(id)` | What a material is: `{ id, name, tags, stats }`, `tags` a list and `stats` its stats by name (`hardness`, `weight` and its own), or nil if there's no such material. |
| `world.find(pos, radius, matcher)` | Handles on the loaded blocks within `radius` (a whole number, at most 16) of `pos` on each axis that a matcher (as `block:is` takes one: `"defaria:water"`, `"#rock"`, a table, a list) matches, nearest first, at most 64. Searched in the engine, a step for every 64 voxels looked at (a radius of 16 is 561). |
| `world.place_feature(id, pos)` | On the server, grows feature `id` (a tree, from `features/`) from `pos`, the voxel above the ground, as the terrain generator grows them: into air and replaceable blocks (a plant, a sapling) without fluid or a block entity only, and not where there's a block or fluid no loaded mod defines, or a block of a material none does, as ordinary edits. A tree placed so is felled and decays as one the terrain grew, if its feature [asks for it](modding.md#chopping-trees). A tree needs room for its whole trunk (no water, no ceiling in the way), or for every log of one in a shape of its own, or nothing of it is placed. Returns how many blocks it placed (0 where there's no room, or where any of it would reach land that isn't loaded, so ask again later, or if the script that shapes it fails). A hook may place 4, a step for each block, within 16 blocks of its own block on each axis (a hook with no block of its own, a main script's, a command, `on_message`, isn't bound so: what it places is its mod's say); a fifth is an error, as is a feature that would make a block with a block entity. On a client, an error, as changing the world is. |
| `world.drop(id, place, count?, properties?, data?)` | On the server, puts `count` (1 if left out, at most 65,536) of item `id` in the world as a dropped item, which falls and lies there until it's picked up. `place` is a vector, the very place, or a block handle, for the middle of the block (`block.pos` is its corner). An item put inside a solid block comes out on top of it, or of what's stacked on it: drop it in the open block beside it (`block:neighbour("up")`). `properties` and `data` are as [`player:give`](#players-and-items) takes them. Returns whether it did: false where the world isn't loaded, or for a `count` of 0. A hook may call this and `block:destroy` 16 times between them; a 17th is an error. On a client, an error. |
| `world.play_sound(id, place)` | On the server, plays sound `id` (from a mod's `sounds/`) at `place`, as `world.drop` takes one, to every player within hearing of it: it fades with distance, and isn't heard past 48 blocks. A hook may call this and `world.show_particles` 16 times between them; a 17th is an error, as is a sound that doesn't exist. Players hear one of a sound in a block at once however many are played there, and at most 16 sounds a frame, the nearest. On a client, an error. |
| `world.show_particles(id, place)` | On the server, shows a burst of the particle effect `id` (from a mod's `particles/`) at `place`, to every player near enough to have the world there: one of an effect in a block at once, and at most 16 bursts a frame, the nearest. Counts towards the same 16 a hook as `world.play_sound`. An effect that doesn't exist is an error. On a client, an error. |
| `world.players()` | Every player playing, as [player](#players-and-items) tables, in order of their ids. On a client, nil. |
| `world.time()` | The world's time: `{ ticks, day, time, daylight }`. `ticks` count 20 a second of play (they stop while the game is paused, and only go forward), `day` is which day it is from 1, `time` the time of day from 0 up to 1 (0 midnight, 0.5 noon), and `daylight` how bright the sky's light is then, 0 to 1 (the luminance of the planet's sky light colour; see "Days and the sky" in `docs/modding.md`). Something that runs on sunlight goes by `daylight` as well as its sky light level, which is the same by night as by day: `light.sky / 15 * world.time().daylight`. On planets with calendars the table also includes `season` (name), `season_day` and `year` (from 1), `season_progress` (0 up to 1) and optional `temperature` (season ambient °C). |
| `world.weather()` | On the server, `{ kind, raining, rain, rate }`. The planet's `kind` is `"clear"`, `"rain"` or a named variant. All wet spells set `raining` and have strength `rain` (0–1) and `rate` in blocks of fluid per second per open column. On a client, nil. |
| `world.weather(pos)` | As above, with `raining`, `rain` and `rate` for the top of the block at the vector or three coordinates. Dry if unloaded, without full sky light above, or under a roof (checks 32 blocks up for transparent cover). `kind` stays planet-wide. This reads exposure and adds no water. |
| `world.faces` | The six faces' names: `up`, `down`, `north`, `south`, `east`, `west`. |

### Players and items

`player` is a table: `id`, a string of 64 hex digits that's the same
every time that player plays, on any server (the hash of their install's
key; see `docs/world-format.md`), so a script can keep it, and which
[`net.send`](#messages) sends to; `pos` (the eyes) and `look` (the way they look), vectors, `mode`,
`"creative"` or `"survival"`, `sneaking`, a boolean, and `target`, the
block they look at (a handle, or nil; always nil in `on_message`), with
`face`, the face of it they look at, and `data`, what the mod keeps for
them ([Data](#data)). `item` is `{ id, name, state }`.

On the server, a hook can act on any player it's handed, or finds with
`world.players()`:

| | |
|---|---|
| `player.stats` | Their stats by id, each `{ value, max }`: `player.stats.health.value`, and a mod's (`stats/`) by its id, `player.stats["defaria:hunger"]`. Read-only. |
| `player.item` | What's in their hand (the item their hotbar slot names), as `player:items()` lists it: `{ id, name, state, count, data }`, and `broken = true` for a tool that's worn through. Nil with nothing there, or none left in survival; in creative, `count` may be 0. Read as it's asked for, so it's nil once a hook takes the last one. |
| `player:give(id, count, properties?, data?)` | Puts `count` of item `id` (in its default state, or with some properties set: `{ metal = "defaria:luma" }`; each copy of a unique item with `data`, if given, rather than the item's own) in their inventory, as many as its weight limit lets in (survival has one, creative none), at most 65,536 at once. Returns how many went in. |
| `player:take(what, count, when?)` | Takes `count` of what a matcher matches (written as for [`block:is`](#blocks): an item id, a `#tag`, a table or a list), or of item `what` with the property values `when`: all of them, or none if they don't have that many, the latest first. One with [something in it](modding.md#taking-blocks-up-with-what-they-hold) (a crate of things) is never taken, nor counted towards them. Returns whether it did. |
| `player:items(what?, when?)` | What they carry (of what a matcher, or an item and `when`, matches; all of it without one), a list of `{ id, name, state, count, data }` (and `broken`, as `player.item` has it): `data` is a unique copy's own table, changed as a block's `data` is (kept if the hook succeeds). An item no loaded mod defines is listed with the `id` it had, the name `"Missing item"` and an empty `state`; no matcher matches it. |
| `player:count(what, when?)` | How many they have of what the matcher (or the item and `when`) matches, that `player:take` could take: not those with something in them. |
| `player:damage(amount, cause?)` | Hurts them (in survival), as a fall would; `cause` finishes the death message after their name (`"was zapped"`; `"died"` if left out). |
| `player:teleport(pos)` | Puts their feet at `pos`, a vector within 10,000,000 blocks of the origin on each axis. |
| `player:tell(text)` | Shows them a line in chat (at most 256 characters). |
| `player:complete(quest, goal)` | Completes the `script` goal named `goal` of quest `quest` (an id: `"defaria:first_light"`), for what a quest's data can't say (see "Quests" in `modding.md`). Naming a quest or a goal that isn't there is an error; completing a goal of a quest that isn't open for them yet does nothing. |
| `player:progress(quest, goal, count)` | Moves a `script` goal on by `count`, up to its own `count`, which completes it: `player:progress("defaria:first_light", "beacons", 1)`. `count` is a whole number, 0 or more. The same errors as `complete`, and does nothing for a quest that isn't open. |
| `player:find_clue(clue)` | They find clue `clue` (an id: `"fixture:plaque"`; see "Clues" in `modding.md`), for what a clue's `read` and `analyse` can't say: powering a structure, going somewhere, a quest's end. It goes in their journal, with a notice, if it's new. Naming a clue that isn't there is an error. |
| `player:knows_clue(clue)` | Whether they've found clue `clue`. Naming a clue that isn't there is an error. |
| `player:change_stat(stat, amount)` | Changes a stat by `amount`, within its most: `player:change_stat("health", 20)` heals them, `player:change_stat("mymod:warmth", 5)` warms them, and a negative amount takes away. In survival, if they're alive. Taking health hurts them as `player:damage` does, so `on_damage` hears it. A stat hurts at its `at_none` or `at_most` only if it's still there once its own `rate` has moved it, checked once a second: one a script fills that drains by itself never hurts, so use `player:damage` for that. A stat that isn't there is an error. |
| `player:learn(recipe)` | They learn a recipe, as [analysing](modding.md#items) an item that `teaches` it would: a recipe file's id for every combination it makes (`"defaria:smelt_ore"`), or one recipe's. In survival (creative knows them all). A recipe that isn't there is an error. |
| `player:wear_tool(uses)` | In an item use hook, wears the copy they used even if they switched slots. Otherwise wears the tool in their hand. Costs that many uses of its [durability](modding.md#items), breaking it at the end of it (it stays, and does nothing until it's repaired). In survival; does nothing to what doesn't wear. |
| `player:quest_done(quest)` | Whether they've finished quest `quest` (an id). A quest that isn't there is an error. |
| `player:notify(heading, title)` | Shows them a notice at the top of the screen, as a quest done has: `player:notify("Signal found", "Relay Nine")`. Each is at most 64 characters. A player is shown two at a time for a few seconds each, so keep it for what matters (`player:tell` for the rest): more than 4 in a frame, or once 8 are waiting, aren't shown. |
| `player:heat_tool(amount)` | Heats what's in their hand by `amount` (1 is from cold to overheating), or cools it by one below 0: a block that's hard on drills, a coolant. Does nothing to an item that doesn't [heat up](modding.md#tools-that-heat-up), or to one that's venting. |

The inventory changes at once. The rest (damage, moving, telling,
completing goals, changing stats, wearing tools) happens as the frame
ends, in the order it was asked for, if the player is still there: but
for damage (and health lost to `change_stat`), which is taken the frame
after, so healing asked for in the same hook comes before it. Unlike `data`, what a hook does to players stands even if the
hook fails afterwards, as a message it sent does. A player who's left can't be acted on: their methods are an error,
and `stats`, `item`, `count`, `knows_clue` and `quest_done` are nil.


### Data

A block with a `block_entity` keeps a table of its own between calls,
saved with the world: `block.data`. It starts as the block's
`block_entity.data`, or empty. Change it as any table; what's in it when
the hook returns is saved, if the hook succeeds (a hook that fails
leaves it as it was). It keeps only plain values: numbers, strings,
booleans, and tables of them with string keys or as lists, at most 32
deep and 16 KiB saved. Anything else (a function, a handle) is an error
when the hook returns.

Variables at a script's top level are shared by every block that uses
the script and are lost when the scripts reload, so anything that
belongs to one block goes in its data.

Two more tables are kept the same way, for what doesn't belong to one
block:

| | |
|---|---|
| `storage` | The mod's own table, saved with the world (`storage.json5`): the state of a mod's world-wide things, a quest line's progress. Each mod has its own; every script of the mod shares it. |
| `player.data` | The mod's table for that player, saved in the player's file: the clues they've found, what they've unlocked. Each mod has its own for each player. Nil for a player with no id. |

Both start empty, follow `data`'s rules (plain values, 32 deep, 16 KiB
saved each) and are kept only if the hook succeeds. They're read in
hooks on the server: `storage` is nil as a script loads (its top level
isn't a hook) and on a client, where `player.data` is nil too (a client
script asks the server's for what it needs with a [message](#messages)).

```lua
-- scripts/bell.luau: the world counts its bells; each player, theirs.
function on_use(block, player)
	storage.rung = (storage.rung or 0) + 1
	if player and player.data then
		player.data.rung = (player.data.rung or 0) + 1
	end
end
```

### Random ticks

Each tick, one voxel at random in each loaded chunk is picked, and if
its block's script defines `on_random_tick`, it runs: so each block is
ticked about once a minute on average. At most 64 run in a tick (picked
at random among those due), so a world full of growing things slows
them all evenly rather than slowing the game. None are picked while more
than a tick's worth of block hooks (1,024) is waiting. Chunks with no such block
in them cost nothing. In headless scenarios, `random-ticks <n>` picks `n`
voxels a chunk instead, to watch growth quickly.

`math.random` is seeded the same way every time the scripts load, so
headless runs repeat.

### Scheduled ticks

A block that does something after a while, rather than now and then,
asks for it: `block:schedule(ticks)` runs the block's `on_scheduled`
that many ticks of the world's time later (20 a second, `world.time()`'s
`ticks`, which stop while the game is paused). A door that closes
itself, a crop with fixed stages, a delayed trap:

```lua
-- scripts/pressure_plate.luau: pressed, it lights for two seconds.
function on_use(block)
	block:set_state({ lit = true })
	block:schedule(40)
end

function on_scheduled(block)
	block:set_state({ lit = false })
end
```

- A voxel has at most one: asking again replaces it, so a block that
  wants to keep ticking asks again in its `on_scheduled`.
- It's the block's that was there when it was asked for: when the voxel
  becomes another block (another state of the same block doesn't count),
  or a script breaks it, it's dropped.
- A block that must not miss its tick, such as a plant that grows, can
  make sure of it now and then: an `on_random_tick` that schedules one if
  `block:scheduled()` is nil starts one whose `on_placed` never ran (the
  game stopped first, or the script had an error then).
- A hook can schedule its own block and the six next to it, as it can
  change them.
- They're saved with the world. One that comes due while its chunk isn't
  loaded runs once the chunk loads, however long after: the time missed
  isn't made up (see "Scheduled ticks" in `docs/decisions.md`).
- They run with the other block hooks, within their budget, on the tick
  they're due or as soon after as the budget allows; those due on the
  same tick run in order of position.
- One whose `on_scheduled` can't run, because an error disabled the block's
  script or it didn't load, waits until the scripts reload or the world is
  opened again, and so does one whose `on_scheduled` fails: it runs again
  then, so a block that keeps asking carries on once its script is fixed.

## Machines

A machine (a block with `machine`, see
[modding.md](modding.md#machines)) whose block names a `script` gets
every [block hook](#block-and-item-hooks), and two of its own:

| Hook | When |
|---|---|
| `on_tick(m, dt)` | Every network tick, 20 times a second, `dt` (0.05) the tick's length in seconds. Machines' ticks are spread over the frames between network ticks (by position), so some run on the network tick, after the networks moved things, and some a frame or two later. Not while any network on its ports is frozen (it reaches into a chunk that isn't loaded), as the solvers skip those too. |
| `on_recipe_finished(m, recipe)` | A recipe machine finished a recipe: its outputs went in. `recipe` is `{ id, tags, ticks, energy }` (`tags` a list of the recipe's tags), `energy` the joules it used (negative for a generator's recipe, which makes them). |
| `on_catch_up(m, seconds)` | The machine's chunk loaded after being unloaded for `seconds` of the world's time (at most an hour's), and the machine is on no network. A scripted machine doesn't catch up on its own (its recipes don't run for the missed time either): this is its chance to make up what it would have done, or it resumes where it was. Called once, the frame after its chunk loads, with a block hook's budget shared between the machines catching up that frame (the rest wait for the next). |

They run after the network solvers and the recipe machines on the same
tick, so a script sees what the tick moved, and what it makes or moves
reaches the networks on the next one. Machines tick in order of position,
so runs repeat. A tick's `on_recipe_finished`s share a pool of steps and
time the size of block hooks'; those that don't fit run on the next
network tick. A machine broken or replaced before its hook runs doesn't
get it.

In every hook of a machine, `on_use` and `on_placed` too, the block
handle is the machine's own **machine handle**, `m`: everything a
[block handle](#blocks) has, and

| | |
|---|---|
| `m.energy` | Its energy buffer, or nil if it has none (below). |
| `m.tanks` | Its tanks by name: `m.tanks.fuel` (below). |
| `m.slots` | Its slot groups by name: `m.slots.input` (below). |
| `m.ports` | Its ports, a list of `{ face, source, kind, role, network, frozen }`: the face (`"north"`), the current world face of its declared source (for `set_port`), the network kind's id, the role (`"produce"`), the id of the network joined to it or nil, and whether that network is frozen. |
| `m.active` | Whether it looks like it's working: in its `active_state`. A machine with less than half the power it needs isn't, though it works on some ticks. |
| `m:set_active(on)` | Sets it working or not, which puts its block in its `active_state` (or back). A recipe machine, or one with `energy.use`, sets this itself every tick, over the script's. Returns whether it changed. |
| `m:drill()` | For a machine with [`drill`](modding.md#machines), once per `on_tick` only. Returns `"mined"` after moving one real block into its slots and spending the energy, or `"power"` (not charged), `"full"` (the next item doesn't fit), `"unloaded"` (part of the shaft is outside simulation), `"blocked"` (obstructions) or `"empty"` (shaft clear). A failed attempt leaves the energy, slots and world alone. Calling it again this tick, in another hook or on a machine without a drill is an error. |
| `m.status` | What it last said it's doing, or nil. |
| `m:set_port(kind, face, role, source?)` | Sets one side of this machine as a wrench would. Give the full network id, a world face, and `"input"`, `"output"`, `"store"` or `"off"`. For several matching routes, give the original world face of the declared port to copy, including its filter. Storage can also be restricted to input or output. Returns whether it changed. Connections and `m.ports` update when the server next rebuilds the network index. |
| `m:reset_ports()` | Restores this machine's declared layout. Returns whether it changed. |
| `m:set_status(text)` | Says what it's doing, such as `"Too dark"`, beside its name on its screen, if it has one (it has slots, tanks or `recipes`), and at the top of the screen while a player looks at it: one line, cut to 40 characters. It's kept, and saved, until it's set again; nil takes it back. Shown as well as what the engine says of a recipe machine. Returns whether it changed. |

**Energy** is in joules, rates in watts:

| | |
|---|---|
| `m.energy.stored`, `.capacity`, `.room` | What it holds, could hold, and has room for. Read-only. |
| `m.energy.max_in`, `.max_out`, `.max_generate` | Its rates, from its definition. |
| `m.energy:take(n)` | Uses up to `n` of what it holds (it's spent, as a lamp spends it), and returns how much. |
| `m.energy:generate(n)` | Makes up to `n`, and returns how much: no more than its `max_generate` allows this tick (a watt of it is a twentieth of a joule a tick, spread so a second adds up exactly), nor than it has room for. Only in `on_tick`; in any other hook it makes nothing. A machine with no `max_generate` makes nothing. |

**Tanks** count fluid in thousandths of a block (1000 is a block):

| | |
|---|---|
| `tank.name`, `.fluid`, `.amount`, `.capacity`, `.room` | Its name, the id of the fluid it holds (nil while empty), how much, and how much more it holds. |
| `tank:move_to(other, n?)` | Moves up to `n` (as much as it can, if left out) into another of the machine's tanks (a tank or its name), if that takes the fluid. |
| `tank:pour(target, n?)` | Pours up to `n` into the voxel `target`: a face (`"up"`) or a block handle, next to the machine. Into air, or onto the same fluid, as much as the voxel holds (a block). |
| `tank:draw(target, n?)` | Takes up to `n` of the fluid in the voxel `target`, if the tank takes it. A voxel it empties becomes air. |
| `tank:evaporate(n)` | Soil only. Removes up to `n` units, counts the loss as evaporation and returns the amount lost. |
| `tank:sprinkle(level, offsets)` | Sprinklers only. Pass a list of up to 26 vector offsets for neighboring cells (integer coordinates −1 to 1, excluding the origin). Tops up the specified soil tanks to `level` units, driest first. Skips frozen plots and incompatible fluids. Returns how much actually moved. |

**Slots** hold items, up to 100 items or 100 weight per slot, whichever
comes first. The group can override both limits with `size`. Unique or
overweight items take one slot each. A group with a `max_weight` has only
as many slots as it needs, so `#slots` changes: go through `1` to `#slots`,
some of which may be empty.

| | |
|---|---|
| `slots.name`, `slots.size`, `#slots` | Its name, the count and weight limit per slot (or its `max_weight`), and how many slots it has. |
| `slots.max_weight`, `slots.weight` | What it may hold in all by weight, or nil if it goes by its slots, and what it holds now. |
| `slots:get(i)` | What slot `i` (counting from 1) holds, `{ id, name, state, count }`, or nil. (A missing item is as `player:items()` lists it.) |
| `slots:count(id?)` | How many items it holds, of item `id` or in all. |
| `slots:move(i, to, n?)` | Moves up to `n` (all it can, if left out) out of slot `i` into another of the machine's slot groups (a group or its name), onto slots of the same kind first. |

Each of these returns how much moved.

**Nothing is made or lost.** These go through the same code the
engine's own machines use, and they only move things: fluid and items
between the machine's own tanks and slots, or between a tank and the
world next to it, or a block from the drill’s shaft into a slot. A drill spends energy only for a successful cut. A script makes
energy only with `generate`, within the `max_generate` its definition
gives it; fluid it can't make at all, and items only as any script can,
by `world.drop` and `player:give`, or `set`ting a plain block that's then mined (that's what recipes and a
definition's `emits` are for). Moving items into a recipe machine's
input slots takes only what its recipes use, as a tube or the player's
hand does. Fields are read-only: `m.energy.stored =
1000` is an error. A handle works only in the hooks of its own machine.

What a failing hook moved before it failed stays moved (each move is
whole on its own), but its `data` is left as it was before the hook, and
the machine's script is disabled, as a block's is. Other machines carry
on.

A scripted generator, the test mods' solar panel:

```lua
-- scripts/solar_panel.luau: up to max_generate (60 W) in open sky.
function on_tick(panel, dt)
	local above = panel:neighbour("up")
	local light = above and above.light
	local sky = if light then light.sky else 0
	local energy, data = panel.energy, panel.data
	local owed = energy.max_generate * dt * sky / 15 + data.carry
	local whole = math.floor(owed)
	local made = energy:generate(whole)
	data.carry = owed - whole
	data.made += made
	panel:set_active(made > 0)
end
```

Each read of a handle's field or method that reaches the world
(`m.energy`, `m.data`, `block.light`, `block:neighbour(...)`) asks the
engine, and costs about half a microsecond; read each once into a local,
as above, when a script uses it more than once. A thousand scripted
machines a tick add up.

```json5
// blocks/solar_panel.json5 (in part)
{
  block_entity: { data: { made: 0, carry: 0 } },
  script: "solar_panel",
  machine: {
    ports: [{ faces: ["down", "north", "south", "east", "west"], network: "electric", role: "produce" }],
    energy: { capacity: 2000, max_out: 1000, max_generate: 60 },
  },
}
```

## Mod-wide hooks

A mod's main script (`main` in its `mod.json5`, see
[modding.md](modding.md)) gets hooks for what happens across the world,
on the server. They're what a `server` mod's rules hang on, since no
block or item names its scripts:

| Hook | When |
|---|---|
| `on_ship_launched(here, to, x, y, z)` | A ship left this planet. Planet ids and the seat's old coordinates. |
| `on_ship_landed(here, from, x, y, z)` | A ship landed here. Planet ids and the seat's new coordinates. |
| `on_player_joined(player)` | A player joined. |
| `on_player_left(player)` | A player left. Their table can be read, but they can't be acted on. |
| `on_player_died(player)` | A player's health ran out (not for one who left dead and joins again). |
| `on_player_respawned(player)` | A player who died reached a safe landing with fresh stats. If they needed a refuge on another planet, the hook runs there. Pending or refused attempts do not trigger it. |
| `on_block_mined(block, player, old)` | A player mined a block: `block` is the voxel now, `old` what was there (`{ id, name, state }`). It can change the block and the six next to it, as a block's hook can. Not called for what broke with it. |
| `on_block_placed(block, player, placed)` | A player placed a block: `block` is the voxel now, `placed` the block they put there (`{ id, name, state }`), which is the half they added where the voxel holds two. It can change the block and the six next to it. Not called for what scripts and features place. |
| `on_crafted(player, item, count)` | A player made `count` of `item` (`{ id, name, state }`) by hand, once it's in their inventory: what they asked for, not what was made on the way to it. Called each time a recipe finishes (ten times for ten asked for at once), for each kind of item it gives. |
| `on_tool_broke(player, item)` | The tool in a player's hand wore through: it's still theirs, but broken until it's repaired. |
| `on_item_eaten(player, item)` | A player ate one of a food, after it fed them. |
| `on_block_hit(block, player, hit)` | A player's hit is about to land on a block, any block: return how much hardness it takes off ([Hits](#hits)). |
| `on_tree_fell(tree, player)` | A player is about to fell a tree, any tree: return what comes down, or `false` to keep it up ([Felling trees](#felling-trees)). |
| `on_damage(player, amount, cause)` | A player is about to be hurt: `cause` is `"fall"`, `"command"`, `"stat"` (a mod's stat at none or at its most, such as hunger), `"contact"` (a block or fluid's `contact`, such as lava) or what a script's `player:damage` said. Return how much it should be (nothing leaves it as it is, 0 or less cancels it). |
| `on_chat(player, text)` | A player said something. Return `false` to drop it; anything else lets it through. |
| `on_quest_done(player, quest)` | A player finished a quest (its id, `"defaria:first_light"`; see "Quests" in [modding.md](modding.md)), after its rewards went in their inventory. |
| `on_clue_found(player, clue)` | A player found a clue they hadn't before (its id, `"fixture:plaque"`; see "Clues" in [modding.md](modding.md)), as the frame ends. |

If a player leaves before a waiting hook about them has run, the hook is
skipped (except `on_player_left`), as acting on them would be an error.
The same goes for a block's `on_use`.

They act on players with the [player API](#players-and-items) and keep
what they need in [`storage`](#data). All but `on_damage`, `on_block_hit`, `on_tree_fell` and `on_chat` run with the
block hooks, within as many steps and as much time a tick again (they
wait for the next tick past that, oldest first); `on_damage`,
`on_block_hit`, `on_tree_fell` and `on_chat` run as the damage is taken (only damage that
will be: not to a player in creative, or dead), the hit lands, the tree is felled or the line
is sent, since they decide
what happens, each call within its own step budget. When several mods'
main scripts define a hook, each runs, in the mods' load order; for
`on_damage` and `on_block_hit` each gets what the one before returned, for `on_tree_fell` too but
that the first `false` keeps the tree up, and for `on_chat` the
first `false` drops the line. A main script that fails is disabled until
the scripts reload.

### Commands

A mod's scripts can add server commands, typed by players after `/`, at
a dedicated server's console and by headless scenarios (`command <line>`)
alike. Register them as the script loads, at its top level (its main
script is the natural place):

```lua
-- scripts/rules.luau
commands.register("kit", "<item>", function(player, args)
	if player == nil then
		return false, "the console has no inventory"
	end
	local given = player:give(args[1] or "defaria:torch", 8)
	return "gave " .. given
end)

commands.register("rules", "", function(player, args)
	return "no shouting; falls hurt half as much"
end, { ops = false })
```

| | |
|---|---|
| `commands.register(name, usage, run, options?)` | Adds command `name` (1 to 32 lowercase letters, digits and `-`), described for `help` by `usage`. `run(player, args)` gets who ran it (a [player](#players-and-items), or nil from the console) and the words after the name, a list of strings. It returns the answer: text (or nothing) for success, or `false` and why to refuse. Only operators may run it, unless `options` says `{ ops = false }`. |

A name the engine's commands have, or one a mod that loaded earlier
registered, is an error, logged as the scripts load, naming both; the
later one is left out. Registering in a hook (rather than as the script
loads) is an error. A command that fails is answered with the error, and
is off for whoever ran it (that player, or the console) until the
scripts reload or they leave. On a client, `commands.register` does
nothing. `help` lists the mods' commands after the engine's.

A client's scripts have no main script: on a client, `main` loads like
any other script and gets no hooks (a client's own are [below](#the-client)).

```lua
-- scripts/rules.luau, a server mod's main script.
function on_player_joined(player)
	player:tell("Welcome! Falls hurt half as much here.")
end

function on_damage(player, amount, cause)
	if cause == "fall" then
		return amount / 2
	end
end
```

## The client

A client's scripts get these hooks:

| Hook | When |
|---|---|
| `on_join()` | The client has joined a world: its player is in it. Once a world, and again if the scripts reload (they start afresh). Chunks are still arriving. |
| `on_message(channel, value)` | The same mod's server scripts sent this client a message ([Messages](#messages)). Messages that arrive before `on_join` has run wait for it (up to 256; past that the oldest are dropped). |

They read the client's copy of the world with [block handles](#blocks)
and [`world`](#the-world), as the server's hooks do: `block.id`, `.state`,
`.light`, `.fluid`, `:stat`, `:neighbour` and `world.block_def` and the
like all work, on what the client has loaded (the chunks around its
player). Changing a block (`block:set`, `block:set_state`) is an error:

```text
ERROR mods/mymod/scripts/hud.luau:4: the world is read-only on a client: `block:set` can't change it here (ask the server's scripts with `net.send`) (mod `mymod`, in `on_message` of `mymod:hud`)
```

As with any error, the hook stops there and the script's hooks on the
client are disabled until the scripts reload (a `pcall` around it
catches it, as it would any error). A block's `data` is nil on a
client: it's kept on the server.

A client's scripts reload when it leaves a world, so each world starts
them afresh.

## Messages

A mod's scripts on a client and on its server talk through messages: a
**channel**, a name the mod picks (at most 64 bytes), and a **value**, a
plain value as a block's [data](#data) keeps (a number, string, boolean,
or table of them), or nothing. A message goes to the same mod's scripts
on the other side, and runs every one of them that defines
`on_message`, in order of their ids.

| | |
|---|---|
| `net.send(channel, value?)` | On a client: sends the server's scripts a message. Returns whether it went (see the budget below). |
| `net.send(player, channel, value?)` | On the server: sends one player's client a message. `player` is a `player` a hook was handed, or its `id`. |
| `net.broadcast(channel, value?)` | On the server: sends every player's client a message. |

On the server, `on_message(channel, value, player)` gets the player whose
client sent it, as a [player](#players-and-items) table with `id`, so it
can answer that player:

```lua
-- scripts/greeter.luau, on both sides.
function on_join()
	net.send("hello", { name = "me" })
end

function on_message(channel, value, player)
	if side == "server" and channel == "hello" then
		net.send(player, "welcome", { players = 1 })
	elseif side == "client" and channel == "welcome" then
		log.info("welcomed")
	end
end
```

Messages arrive in the order they were sent, and none is lost while the
client stays connected. They're run once a frame, not on the
simulation's ticks. On the server they wait their turn: each frame's
`on_message`s may use as many steps and as much time between them as
block hooks get in a tick (250,000 steps, 4 ms, `HookSettings`), and
the rest run on the next frame, oldest first. At most 1,024 wait, and
80 from one player; past that new ones are dropped. The server's `on_message` reads the world
but has no block to change: it's about a player, not a block. Any hook
on the server can send (an `on_use` telling the player's client
something).

Limits ([Limits](#limits) has the rest):

- A message is at most 4 KiB, encoded with its mod's id and channel;
  more, or a channel name past 64 bytes, is an error.
- One hook call sends at most 16 messages; the 17th is an error.
- A client's scripts send at most 20 messages a second, in bursts of up
  to 40 after a quiet spell; past that `net.send` returns false and the
  message is dropped. The server holds every client to the same rate,
  with twice the burst (so messages that arrive bunched up aren't lost),
  whatever it runs, and drops what's over it.

A message from a client is a player's say, not the server's: check it as
a server checks anything a player asks for.

`require` loads another script and returns what it returns, so shared code
can live in a module:

```lua
-- scripts/util.luau
local util = {}
function util.double(x: number): number
	return x * 2
end
return util

-- scripts/machines/doubler.luau
local util = require("util")            -- this mod's `util`
local shared = require("library:maths") -- a dependency's script
```

A script can require scripts from its own mod and from the mods its
`mod.json5` lists in `dependencies`, nothing else. Each module runs once
per mod that requires it. A script that requires itself, directly or
through others, is an error.

## Logging

`log.debug`, `log.info`, `log.warn` and `log.error` write to the game's
log, under the mod's id and the file and line they're called from. Their
arguments are turned into text and joined with spaces, as `print` would.
(`print` itself isn't available.) Debug lines only show in dev builds;
shipping builds keep only warnings and errors.
A message is cut to 4 KiB (ending in `…(n bytes)`, the length it had),
and one hook call (or a script's top level) may log 100 lines; past
that, one warning says the rest were dropped, and they are. An error's
message is cut the same way.

```text
INFO script: [mymod mods/mymod/scripts/counter.luau:5] ticked 3 times
```

## The sandbox

Scripts get Luau's standard libraries except those that reach outside
the game: `coroutine`, `table`, `string`, `utf8`, `bit32`, `math`,
`buffer` and `vector`, and the base functions. There's no `os` (so no
clock or date), `io`, `debug`, `loadstring`, `getfenv`/`setfenv`,
`collectgarbage` or `print`. Scripts can't read files, start programs or
use the network beyond their own mod's [messages](#messages).

Each mod's scripts run in a Luau state of their own, and each script has
its own globals within it: a global one script sets, no other script sees,
in its mod or any other. The shared globals (the libraries, `log`,
`require`, `world`, `net`, `side`) are read-only. Each side has its own
states: what a script keeps on the server, its copy on a client doesn't
see.

Scripts change only game state, through what the hooks hand them, never
rendering or the UI.

## Limits

- **Steps.** Each hook call, and each script's top level as it loads, may
  take a budget of steps (100,000 by default, `ScriptSettings::step_budget`).
  A step is about one loop iteration or one function call, so the budget
  is roughly a millisecond of work. A call that runs out is stopped;
  catching the error with `pcall` doesn't get past it.
- **Steps for library calls.** A library function is one call, whatever
  it's given, but for the few that could do far more work than what
  they're given would suggest. Those cost more, and one that would cost
  more than the call has left isn't run, as if it had run out:
  - searches (`string.find`, `match`, `gmatch`, `gsub`, `split`) for text
    longer than 64 bytes, or with a set (`[...]`) that long in the
    pattern: a step for every 512 bytes it might have to compare, or 16
    of a set, whether or not it finds something sooner. Shorter ones cost
    nothing more, however long the text searched;
  - `table.sort`: a step each time two entries are compared, or one for
    about 16 of those in a list of over 64 numbers or short texts with no
    function to compare by;
  - `table.move` of more than 64 entries to where the table has none, past
    the end of its list: a step for each place moved, empty or not;
  - functions given more than 64 arguments that they read numbers from
    (`math.max`, `string.format`): a step for every 16 bytes of text in
    those.
- **Steps a tick.** Block hooks may use 250,000 steps between them in one
  tick (`HookSettings::steps_per_tick`), about 3 ms of work. Once they're
  spent, the hooks still waiting run on the next tick, oldest first, so
  scripted blocks that keep setting each other off slow down rather than
  slowing the game. Machines' `on_tick`s get as many again each network
  tick, split between the frames they're spread over; once a frame's
  share is spent, the rest skip that tick, and the next one starts with
  them. Their `on_recipe_finished`s get as many again each network tick,
  a pool of their own; those that don't fit wait for the next network
  tick, oldest first (and past 65,536 waiting, new ones are dropped).
- **Memory.** Each mod's scripts may use 32 MiB between them by default
  (`ScriptSettings::memory_limit`), on the server and on each client
  alike, so a mod a server sent can't take a client's memory either. An
  allocation past that (`string.rep("x", 2^30)`) fails with an error,
  and the call that made it is a script error.
- **Time.** Steps don't measure the time library functions take inside
  one step: a `table.clone` of a big table, or `string.rep` with a huge
  count, is one step. So each call may also run for only 20 ms of wall
  clock (`ScriptSettings::time_limit`), checked every 16 steps (or
  straight after a call that costs more, such as `world.find`), and is
  stopped the same way when it runs past. The steps are the limit to
  write scripts against, the same on every machine; the time limit is a
  safety net that a slow computer may hit sooner than a fast one.
- **Time a tick.** For the same reason, block hooks may take only 4 ms of
  wall clock between them in one tick (`HookSettings::time_per_tick`);
  once that's passed, the rest wait for the next tick, as when the steps
  run out (the first hook of a tick always runs). Machines' `on_tick`s
  get as much again each network tick, split as their steps are, and
  their `on_recipe_finished`s as much again, waiting oldest first once
  it's passed. A call stopped for
  running out of steps or time counts as its whole step budget against
  the tick's steps, however few it used.

- **Messages.** 4 KiB a message, 64 bytes a channel name, 16 messages a
  hook call, and 20 a second (in bursts of 40) from each client
  ([Messages](#messages)). Fixed, in `script::channel`. The server's
  `on_message`s get a block-hook tick's steps and time each frame,
  waiting their turn past that.

The limits are in the `ScriptSettings` resource (and the per-tick ones
in `HookSettings`); changing `ScriptSettings` reloads the scripts.

## Errors

When a script fails to load (it doesn't parse, or its top level raises
an error or runs out of steps), the error is logged with the mod, the
file and the line, and anything that uses that script is disabled:

```text
ERROR mods/mymod/scripts/broken.luau:3: Expected identifier when parsing expression, got ')' (mod `mymod`, loading `mymod:broken`)
```

When a hook fails (an error, running out of steps, or memory), the error
is logged once, the same way, and whatever called it (one machine, say)
is disabled until the scripts reload. Everything else carries on.
Running out of memory names the script and hook but not the line: Luau
can't say where an allocation failed.

## Reloading

In dev builds, editing a script while the game runs reloads every
script, as editing a texture reloads it: top-level state starts afresh,
and everything a script error disabled is enabled again. Adding or
removing a script file, or editing one that
[shapes trees](#shaping-trees), reloads the mods whole (see "Hot reloading"
in `docs/modding.md`). Shipping builds load scripts once.

## For engine code

The runtime is `ScriptRuntime` (`crates/defaria_core/src/script/`), a
resource on each side, made for its `Side` (`ScriptRuntimePlugin`, which
the server's `ScriptPlugin` and the client's `ClientScriptPlugin` add).
Hooks are
called with `ScriptRuntime::call(caller, script_id, hook, args)`: `args`
gets the call's `mlua::Scope` and wraps engine state as userdata in it
(`scope.create_userdata_ref_mut(&mut tank)`, or `scope.create_userdata`
for a handle that borrows), which stops working when the call returns, so
a script can't keep engine state past the call. `call_with` takes plain
arguments. A `Caller` is what gets disabled when a call fails: an entity,
a block position, or anything else. Call hooks from `FixedUpdate`, with
the rest of the simulation. `ScriptsReloaded` is sent after a reload.

What every side reads is `defaria_core::script::api`: block handles
reach the world through `with_world`, which puts a dispatch function in
reach for the call and answers each `Op`; `read` answers the reads over
any `WorldView`. A client's hooks are called with `call_read_only`
(`crates/defaria_client/src/script.rs`), over the client's chunks
(`ChunkReader`), which answers nothing else.

Messages are `script::channel`: `net.send` puts them in the runtime's
`Outbox`, which each side empties onto its connection once a frame
(`defaria_server::script::message`, `defaria_client::script`) as
`ClientMessage::Script` and `ServerMessage::Script`; each side checks
what it receives with `channel::check`, and the server holds each
connection to a `MessageBudget::server()`; received messages wait in
`PendingMessages` and run within `HookSettings`' per-tick steps and time
each frame. `on_message` is called with `Caller::script(id, player)`, so
a failure disables that script for that player, until it goes
(`ScriptRuntime::forget_player`).

The server's blocks' and items' hooks are called in
`defaria_server::script::hooks`, with `ScriptWorld::call`
(`crates/defaria_server/src/script/api/`): a system parameter with the
voxels, the content, blocks' data, mods' `storage` and players' `data`
(`script::storage`), which puts the world in reach of
the script for the call and saves the `data` it changed after. Its
`origin` is the block the call may change around. Handles are made with
`BlockRef::create(lua, pos)`. To hand a script engine state of your own
as well (a machine's buffers), set the call up with `ScriptWorld::begin`
and make it in `ScriptRuntime::call_scoped`'s scope:

```rust
let call = world.begin(Some(pos));
runtime.call_scoped(caller, script, "on_tick", |lua, scope, hook| {
    let machine = scope.create_userdata_ref_mut(&mut machine)?;
    call.run(lua, scope, hook, |lua, _content| Ok((BlockRef::create(lua, pos)?, machine)))
})
```

The commands scripts register are `ScriptRuntime::commands`, run with
`ScriptRuntime::call_command` (`defaria_server::script::command`, which
`defaria_server::command` runs a `ServerCommand::Mod` through).

`ScriptIndex` says which blocks and items have scripts and which hooks
they define, rebuilt when the scripts reload. Scheduled ticks are in
`script::schedule` (`ScheduledTicks` on each loaded chunk, saved through
`ChunkSaver`). Random ticks are in
`script::random_tick` (`RandomTicks` sets their rate and cap).

Machines' hooks are called in `script::machine` (`MachineScriptPlugin`,
in `MachineScriptSystems`), with a `MachineRef` made by
`MachineRef::create(lua, pos)` for the call's origin. `ScriptWorld` reaches
the machine's `EnergyBuffer`, `Tanks`, `Slots`, `Ports` and
`MachineActive`; `api::handle(lua, pos, machine)` makes a machine handle
or a block handle. `WorldCall::machine_tick(n)` allows one attempt to drill and lets the call's
machine make up to `n` joules (`on_tick` gives it the tick's share of
`max_generate`); without it, `generate` makes nothing.
`RecipeFinished` messages, from the recipe machines, run
`on_recipe_finished`.

Tests use the test mods in `crates/defaria_core/tests/fixtures/script-mods/`,
and the hooks' and machines' tests test mods of their own
(`crates/defaria_server/src/script/hooks/tests.rs`,
`crates/defaria_server/src/script/machine/tests.rs`). Scripts on both
sides, and messages between them, are tested through the whole game in
`src/headless/tests/script_channel.rs`.
