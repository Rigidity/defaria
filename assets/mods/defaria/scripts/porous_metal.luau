-- Sky light above the seam measures cover even at midnight. The rock's
-- own light is always zero. A raised roof doesn't touch its neighbours,
-- so keep checking open faces after their first random tick.
local function sweat(block)
	if block.id ~= "defaria:porous_metal" then return end
	local above = block:neighbour("up")
	local light = above and above.light
	if not light then return end

	if light.sky == 15 then
		-- Scheduling marks a chunk for saving. Poll only while someone
		-- is working nearby. Distant seams still get random ticks.
		if not block:scheduled() then
			for _, player in ipairs(world.players()) do
				if vector.magnitude(player.pos - block.pos) <= 24 then
					block:schedule(40)
					break
				end
			end
		end
		return false
	end

	-- Leave buried veins alone until a face opens. A panel or a quarry
	-- directly on top still shades an open side.
	for _, face in ipairs(world.faces) do
		local side = block:neighbour(face)
		if side and side.id == "air" and not side.fluid then
			return block:set("defaria:damp_porous_metal")
		end
	end
end

function on_placed(block)
	block:schedule(10)
end

function on_neighbour_changed(block)
	-- Give sky light time to settle after excavation.
	block:schedule(10)
end

function on_scheduled(block)
	sweat(block)
end

function on_random_tick(block)
	if not block:scheduled() then sweat(block) end
end

function on_use(block, player)
	local damp = sweat(block)
	if player and damp ~= nil then
		if damp then
			player:tell("Amber beads on the surface. Mine the damp rock and squeeze it for binder.")
		else
			player:tell("Still dry. Build a solid roof overhead. Night alone won't open the pores.")
		end
	end
end
