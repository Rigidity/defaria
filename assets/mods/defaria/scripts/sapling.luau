-- A sapling (blocks/sapling.json5) grows into a tree of its wood: the
-- feature named as its wood is, the tree the terrain grows
-- (features/sailwood.json5 for sailwood). It takes about its `growth_time` stat, in
-- seconds of the world's time. That's saved with the world and passes
-- while nobody's near too: one that came due meanwhile grows when someone
-- comes back.

-- How much sooner or later than that each may be, as a share of it, so
-- saplings planted together don't all grow at once.
local VARIES = 0.25
-- How long one with no room for its tree, or with land around it still
-- loading, waits to try again, in seconds.
local RETRY = 10

local TICKS_PER_SECOND = 20

local function start_growing(block)
	local share = 1 - VARIES + 2 * VARIES * math.random()
	block:schedule(math.max(1, math.floor(block:stat("growth_time") * share * TICKS_PER_SECOND)))
end

function on_placed(block)
	start_growing(block)
end

-- One that isn't growing starts to: its `on_placed` never ran, as when the
-- game stopped just after it was planted.
function on_random_tick(block)
	if block:scheduled() == nil then
		start_growing(block)
	end
end

function on_scheduled(block)
	if world.place_feature(block.state.wood, block.pos) == 0 then
		block:schedule(RETRY * TICKS_PER_SECOND)
	end
end
