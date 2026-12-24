-- A machine that runs hot (blocks/electric_furnace.json5,
-- blocks/combustion_generator.json5): how well its sides are cooled is
-- how fast it works.
--
-- Each side sheds some of its heat, and what they shed in all is its
-- speed as a percentage: `AIR` for a side open to the air, a fluid's own
-- `cooling` stat for one a fluid at least half fills, and nothing for one
-- a block covers (a wall, the ground, another machine). A wire or a tube
-- covers no side, so it's open. Air takes a machine to its usual speed
-- at most; fluid takes it on to its block's `top_speed` stat. It never
-- goes under `SLOWEST`: heat slows a machine, and never stops or harms it.
--
-- It's worked out when it's placed, when a neighbour changes (that side
-- only) and every couple of seconds, since fluid flowing up to a machine
-- doesn't count as a neighbour changing. A machine from a world saved
-- before this starts at its first random tick, within a few minutes.
--
-- Its data keeps what each side shed when last looked at: `air` and
-- `fluid`, by face.

local AIR = 25
local USUAL = 100
local SLOWEST = 25
-- Thousandths of a block: a fluid cools once it half fills its space.
local HALF = 500
-- World ticks, 20 a second, between looks at every side.
local RECHECK = 40

local OPPOSITE = {
	up = "down",
	down = "up",
	north = "south",
	south = "north",
	east = "west",
	west = "east",
}

-- Each fluid's `cooling` by id, kept as it's the same until the mods
-- load again, which loads this again too. One without it cools as air.
local cooling = {}

local function cooling_of(fluid)
	if cooling[fluid] == nil then
		cooling[fluid] = world.block_def(fluid).stats.cooling or AIR
	end
	return cooling[fluid]
end

-- Looks at one side. One whose neighbour isn't loaded stays as it was.
local function look(m, data, face)
	local beside = m:neighbour(face)
	if beside == nil then
		data.air[face] = data.air[face] or (if data.fluid[face] then 0 else AIR)
		return
	end
	local fluid = beside.fluid
	data.air[face], data.fluid[face] = 0, 0
	if beside:covers(OPPOSITE[face]) then
		return
	elseif fluid and fluid.amount >= HALF then
		data.fluid[face] = cooling_of(fluid.id)
	else
		data.air[face] = AIR
	end
end

-- Sets its speed by what its sides shed, and says why if it's not the
-- usual one.
local function settle(m, data)
	local air, fluid = 0, 0
	for _, face in world.faces do
		air += data.air[face] or 0
		fluid += data.fluid[face] or 0
	end
	local most = m:stat("top_speed") or USUAL
	local percent = math.clamp(math.min(air, USUAL) + fluid, SLOWEST, most)
	m:set_speed(percent / 100)
	if percent < USUAL then
		m:set_status(`Too hot: {percent}%. Open a side or add water`)
	elseif percent > USUAL then
		m:set_status(`Well cooled: {percent}%`)
	else
		m:set_status(nil)
	end
end

local function look_all_round(m)
	local data = m.data
	data.air, data.fluid = data.air or {}, data.fluid or {}
	for _, face in world.faces do
		look(m, data, face)
	end
	settle(m, data)
end

function on_placed(m)
	look_all_round(m)
	-- Not all on one tick, however many are placed at once.
	m:schedule(math.random(RECHECK))
end

function on_scheduled(m)
	look_all_round(m)
	m:schedule(RECHECK)
end

-- Starts the looks on one placed before it had this script.
function on_random_tick(m)
	on_scheduled(m)
end

function on_neighbour_changed(m, face)
	local data = m.data
	if data.air then
		look(m, data, face)
		settle(m, data)
	else
		on_scheduled(m)
	end
end
