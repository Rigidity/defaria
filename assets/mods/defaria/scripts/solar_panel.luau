-- A solar panel (blocks/solar_panel.json5): makes energy from the sky
-- light on its top, `max_generate` (200 W) in open sky (sky light 15) in
-- full daylight. It makes less as less sky reaches it, as the day is
-- dimmer (at night) and as it rains harder, and none with a solid block on it.
-- Looking at it says which of those holds it back most, and what's left.
--
-- Its data keeps what it's made in all (`made`, in joules) and the
-- fraction of a joule it's owed toward the next tick (`carry`).

-- How much of its power the hardest rain takes.
local RAIN_TAKES = 0.4
-- Daylight under this is night.
local NIGHT = 0.25

-- What it says when `share` of its power is left: nothing while that's
-- near enough all of it.
local function reason(share, sky, daylight, dry)
	local percent = math.round(share * 100)
	if percent >= 98 then
		return nil
	end
	local least = math.min(sky, daylight, dry)
	local why = if sky == 0
		then "Covered"
		elseif least == sky then "Shaded"
		elseif least == dry then "Raining"
		elseif daylight < NIGHT then "Night"
		else "Low sun"
	return `{why}: {percent}%`
end

function on_tick(panel, dt)
	local above = panel:neighbour("up")
	local light = above and above.light
	-- What each lets through, 0 to 1.
	local sky = if light then light.sky / 15 else 0
	local daylight = world.time().daylight
	local dry = 1 - RAIN_TAKES * world.weather().rain
	local share = sky * daylight * dry
	-- Each handle field read asks the engine, so read each once.
	local energy, data = panel.energy, panel.data
	local owed = energy.max_generate * dt * share + data.carry
	local whole = math.floor(owed)
	-- No more than there's room for: a full panel makes nothing.
	local made = energy:generate(whole)
	data.carry = owed - whole
	data.made += made
	panel:set_active(made > 0)
	panel:set_status(reason(share, sky, daylight, dry))
end
