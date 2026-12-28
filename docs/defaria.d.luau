--!strict
-- Type definitions for Defaria's script API, for luau-lsp (and editors
-- that use it): completion and type checking in mods' scripts. Point
-- luau-lsp at this file (`luau-lsp.types.definitionFiles`). What every
-- name does is in docs/scripting.md; `cargo quick-test` checks this file
-- names every hook and global the engine has.

-- Plain values: what blocks' `data`, `storage`, `player.data`, item data
-- and messages keep.
export type Plain = nil | boolean | number | string | { [any]: Plain }

-- A table of saved plain values, as scripts read and change it (`data`,
-- `storage`): any, so arithmetic on what's in it type-checks.
export type Data = { [string]: any }

-- A face of a block.
export type Face = "up" | "down" | "north" | "south" | "east" | "west"

-- A matcher, as mod files write them: an id, a `#tag`, a table, a list.
export type Matcher = string | { [any]: any }

export type Light = {
	sky: number,
	red: number,
	green: number,
	blue: number,
}

export type VoxelFluid = {
	id: string,
	amount: number,
}

-- A handle on a block by position, for as long as the hook lasts.
declare class Block
	pos: vector
	id: string
	name: string
	state: { [string]: boolean | string }
	data: Data?
	light: Light?
	fluid: VoxelFluid?
	-- How damaged it is, from 0 to 1.
	damage: number?
	-- The tool it needs, or nil if it breaks by hand.
	tool: { kind: string, level: number }?
	function set_damage(self, share: number): boolean
	function stat(self, name: string): number?
	function neighbour(self, face: Face): Block?
	-- Whether its shape fills that whole side of its voxel.
	function covers(self, face: Face): boolean
	function set_state(self, values: { [string]: boolean | string | number }): boolean
	function set(self, id: string, values: { [string]: boolean | string | number }?): boolean
	-- Breaks it as mining does, what it gives left lying with `drops`.
	function destroy(self, options: { drops: boolean? }?): boolean
	function schedule(self, ticks: number): boolean
	-- Ticks until its `on_scheduled` runs, or nil if none is coming.
	function scheduled(self): number?
	function is(self, matcher: Matcher): boolean
end

declare class Energy
	stored: number
	capacity: number
	room: number
	max_in: number
	max_out: number
	max_generate: number
	function take(self, n: number): number
	function generate(self, n: number): number
end

declare class Tank
	name: string
	fluid: string?
	amount: number
	capacity: number
	room: number
	function move_to(self, other: Tank | string, n: number?): number
	function pour(self, target: Face | Block | vector, n: number?): number
	function draw(self, target: Face | Block | vector, n: number?): number
end

export type SlotItem = {
	id: string,
	name: string,
	state: { [string]: string },
	count: number,
}

declare class Slots
	name: string
	size: number
	function get(self, i: number): SlotItem?
	function count(self, id: string?): number
	function move(self, i: number, to: Slots | string, n: number?): number
	function __len(self): number
end

export type Port = {
	face: Face,
	-- The original face of the declared port.
	source: Face,
	kind: string,
	role: string,
	network: number?,
	frozen: boolean,
}

-- A machine's own handle, in its own hooks: a block handle and more.
declare class Machine extends Block
	energy: Energy?
	tanks: { [string]: Tank }
	slots: { [string]: Slots }
	ports: { Port }
	active: boolean
	status: string?
	-- How many times as fast as usual it runs its recipes and burns its
	-- fuel, or nil for a machine that does neither.
	speed: number?
	function set_active(self, on: boolean): boolean
	function set_status(self, text: string?): boolean
	-- From 0 (stopped) to 10. Only loaded items keep it on pickup.
	function set_speed(self, speed: number): boolean
	function set_port(self, kind: string, face: Face, role: "input" | "output" | "store" | "off", source: Face?): boolean
	function reset_ports(self): boolean
end

export type Item = {
	id: string,
	name: string,
	state: { [string]: string },
	-- A unique item's copy's own data.
	data: Data?,
}

export type CarriedItem = Item & {
	count: number,
	-- True for a tool that's worn through, until it's repaired.
	broken: boolean?,
}

export type Stat = {
	value: number,
	max: number,
}

-- A player's hit on a block, before it lands.
export type Hit = {
	-- How much hardness it takes off: 0 if what's in hand can't.
	damage: number,
	-- What's in hand: nil for a broken tool, too.
	item: Item?,
	-- How hot the item is, 0 to 1: 0 for one that doesn't heat up.
	heat: number,
	-- The block hit: the half, in a voxel of two.
	block: OldState,
}

-- A tree a player is about to fell, before it comes down.
export type FelledTree = {
	-- The feature it grew from: "defaria:oak".
	id: string,
	-- Where it grew: the voxel above the ground.
	root: vector,
	-- The log hit.
	block: Block,
	-- The logs coming down, the one hit first.
	logs: { Block },
	item: Item?,
	-- How many uses of its durability it costs the tool.
	wear: number,
	drops: "player" | "world" | "none",
}

-- A tree a script is shaping, as the land is made. Positions are from its
-- root, vector.zero.
declare class ShapedTree
	-- Its feature: "defaria:oak".
	id: string
	-- Where in the world its root is.
	pos: vector
	function log(self, at: vector, state: { [string]: any }?): ()
	function leaves(self, at: vector, state: { [string]: any }?): ()
end

-- What a hook changes of it: what's left out stays.
export type Felling = {
	-- Which of the tree's `logs` come down.
	logs: { Block | vector }?,
	wear: number?,
	drops: ("player" | "world" | "none")?,
}

-- A player, as hooks are handed them.
declare class Player
	id: string?
	pos: vector
	look: vector
	mode: "creative" | "survival"
	sneaking: boolean
	target: Block?
	face: Face?
	-- What the mod keeps for them (server only).
	data: Data?
	stats: { [string]: Stat }?
	-- What's in their hand, or nil (server only).
	item: CarriedItem?
	function give(self, id: string, count: number, properties: { [string]: any }?, data: { [string]: Plain }?): number
	function take(self, what: Matcher, count: number, when: { [string]: any }?): boolean
	function count(self, what: Matcher, when: { [string]: any }?): number
	function items(self, what: Matcher?, when: { [string]: any }?): { CarriedItem }
	function damage(self, amount: number, cause: string?): ()
	function teleport(self, pos: vector): ()
	function tell(self, text: string): ()
	-- Completes the `script` goal `goal` of quest `quest` (an id).
	function complete(self, quest: string, goal: string): ()
	-- Moves the `script` goal `goal` of quest `quest` (an id) on by `count`.
	function progress(self, quest: string, goal: string, count: number): ()
	-- They find clue `clue` (an id), as the frame ends.
	function find_clue(self, clue: string): ()
	-- Whether they've found clue `clue` (an id).
	function knows_clue(self, clue: string): boolean
	-- Heats the tool in their hand (or cools it, below 0): 1 is all the way.
	function heat_tool(self, amount: number): ()
	-- Changes a stat (`"health"`, or a mod's by its id), in survival.
	function change_stat(self, stat: string, amount: number): ()
	-- They learn a recipe file's recipes, or one recipe (an id).
	function learn(self, recipe: string): ()
	-- Wears the tool in their hand by that many uses, in survival.
	function wear_tool(self, uses: number): ()
	-- Whether they've finished quest `quest` (an id).
	function quest_done(self, quest: string): boolean
	-- Shows them a notice at the top of the screen.
	function notify(self, heading: string, title: string): ()
end

export type OldState = {
	id: string,
	name: string,
	state: { [string]: boolean | string },
	-- The tool it needs, or nil if it breaks by hand.
	tool: { kind: string, level: number }?,
}

export type Recipe = {
	id: string,
	tags: { string },
	ticks: number,
	energy: number,
}

export type BlockDef = {
	id: string,
	name: string,
	properties: { [string]: { string } },
	-- `hardness`, `weight` and its own `stats`, in its default state.
	stats: { [string]: number },
	script: string?,
}

export type ItemDef = {
	id: string,
	name: string,
	block: string?,
	script: string?,
	tags: { string },
}

export type MaterialDef = {
	id: string,
	name: string,
	tags: { string },
	stats: { [string]: number },
}

export type WorldTime = {
	ticks: number,
	day: number,
	time: number,
	daylight: number,
}

export type Weather = {
	raining: boolean,
	-- How hard, 0 to 1.
	rain: number,
}

declare world: {
	block: ((pos: vector) -> Block?) & ((x: number, y: number, z: number) -> Block?),
	block_def: (id: string) -> BlockDef?,
	item_def: (id: string) -> ItemDef?,
	material_def: (id: string) -> MaterialDef?,
	item_is: (item: { id: string, state: { [string]: any }? } | string, matcher: Matcher) -> boolean,
	time: () -> WorldTime,
	players: () -> { Player }?,
	find: (pos: vector, radius: number, matcher: Matcher) -> { Block },
	place_feature: (id: string, pos: vector) -> number,
	-- `place`: a vector, the very place, or a block, for its middle.
	drop: (
		id: string,
		place: vector | Block,
		count: number?,
		properties: { [string]: any }?,
		data: { [string]: Plain }?
	) -> boolean,
	play_sound: (id: string, place: vector | Block) -> (),
	show_particles: (id: string, place: vector | Block) -> (),
	weather: () -> Weather?,
	faces: { Face },
}

declare net: {
	-- On a client: `send(channel, value?)`; on the server:
	-- `send(player, channel, value?)`.
	send: ((channel: string, value: Plain?) -> boolean)
		& ((player: Player | string, channel: string, value: Plain?) -> boolean),
	broadcast: (channel: string, value: Plain?) -> boolean,
}

declare log: {
	debug: (...any) -> (),
	info: (...any) -> (),
	warn: (...any) -> (),
	error: (...any) -> (),
}

declare commands: {
	register: (
		name: string,
		usage: string,
		run: (player: Player?, args: { string }) -> (string | boolean | nil, string?),
		options: { ops: boolean? }?
	) -> (),
}

-- `"server"` or `"client"`.
declare side: "server" | "client"

-- The mod's own saved table, in a hook on the server. Nil as a script
-- loads and on a client: typed as there, for ease in server hooks.
declare storage: Data

-- Ids (`"util"`, `"library:maths"`) aren't file paths, so what a module
-- returns is `any`.
declare function require(name: string): any

-- Hooks: global functions a script defines, which the engine calls.
-- Blocks' (and machines'):
export type on_use = (block: Block | Item, player: Player?) -> boolean?
export type on_placed = (block: Block) -> ()
export type on_broken = (block: Block, old: OldState) -> ()
export type on_neighbour_changed = (block: Block, face: Face) -> ()
-- (An item's gets the item first and the block last.)
export type on_hit = (block: Block | Item, player: Player, hit: Hit, at: Block?) -> (number | boolean)?
export type on_random_tick = (block: Block) -> ()
export type on_scheduled = (block: Block) -> ()
-- A tree's:
export type on_fell = (tree: FelledTree, player: Player) -> (Felling | boolean)?
-- A tree's form's, run apart from the rest (see docs/scripting.md):
export type on_shape = (tree: ShapedTree) -> ()
-- Machines':
export type on_tick = (m: Machine, dt: number) -> ()
export type on_recipe_finished = (m: Machine, recipe: Recipe) -> ()
export type on_catch_up = (m: Machine, seconds: number) -> ()
-- A mod's main script's (server):
export type on_player_joined = (player: Player) -> ()
export type on_player_left = (player: Player) -> ()
export type on_player_died = (player: Player) -> ()
export type on_damage = (player: Player, amount: number, cause: string) -> number?
export type on_player_respawned = (player: Player) -> ()
export type on_block_placed = (block: Block, player: Player, placed: OldState) -> ()
export type on_crafted = (player: Player, item: Item, count: number) -> ()
export type on_tool_broke = (player: Player, item: Item) -> ()
export type on_item_eaten = (player: Player, item: Item) -> ()
export type on_block_mined = (block: Block, player: Player, old: OldState) -> ()
export type on_block_hit = (block: Block, player: Player, hit: Hit) -> (number | boolean)?
export type on_tree_fell = (tree: FelledTree, player: Player) -> (Felling | boolean)?
export type on_chat = (player: Player, text: string) -> boolean?
export type on_quest_done = (player: Player, quest: string) -> ()
export type on_clue_found = (player: Player, clue: string) -> ()
-- A client's:
export type on_join = () -> ()
-- Both sides':
export type on_message = (channel: string, value: Plain, player: Player?) -> ()
