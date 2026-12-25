-- A sapling (blocks/sapling.json5) grows into a tree of its wood: the
-- feature named as its wood is, the tree the terrain grows
-- (features/oak.json5 for oak). It takes about its `growth_time` stat, in
-- seconds of the world's time, which passes for it while nobody's near
-- too: it's saved with the world, and one that came due meanwhile grows
-- once it loads.

-- How much sooner or later than that each may be, as a share of it, so
-- saplings planted together don't all grow at once.
local VARIES = 0.25
-- How long one with no room for its tree waits to try again, in seconds.
local RETRY = 60

local TICKS_PER_SECOND = 20

function on_placed(block)
	local share = 1 - VARIES + 2 * VARIES * math.random()
	block:schedule(math.max(1, math.floor(block:stat("growth_time") * share * TICKS_PER_SECOND)))
end

function on_scheduled(block)
	if world.place_feature(block.state.wood, block.pos) == 0 then
		block:schedule(RETRY * TICKS_PER_SECOND)
	end
end
