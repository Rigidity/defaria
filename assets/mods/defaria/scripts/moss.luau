-- A clump of moss (items/moss.json5), and what moss grows on, for
-- mossy stone too.

local moss = {}

-- Bare stone without ore with air
-- on at least one side: open air, not water.
function moss.can_grow_on(block): boolean
	if block.id ~= "defaria:stone" or block.state.ore ~= "none" then
		return false
	end
	for _, face in world.faces do
		local next = block:neighbour(face)
		if next and (next.id == "air" or next:is("#shore_detail")) and next.fluid == nil then
			return true
		end
	end
	return false
end

-- Match the patch's horizontal "look" placement, even looking steeply down.
local function facing(look)
	if look.x * look.x + look.z * look.z <= 1e-6 then
		return "north"
	elseif math.abs(look.x) >= math.abs(look.z) then
		return if look.x < 0 then "west" else "east"
	end
	return if look.z < 0 then "north" else "south"
end

-- Only plant above dirt (including turf), where Velvet Moss can stand.
function on_use(item, player)
	local target = player.target
	if target and target.id == "defaria:soil" and target.state.soil == "defaria:dirt" and player.face == "up" then
		local above = target:neighbour("up")
		if above and above.id == "air" and above.fluid == nil then
			return above:set("defaria:velvet_moss", { facing = facing(player.look) })
		end
	elseif target and moss.can_grow_on(target) then
		return target:set("defaria:mossy_stone", { rock = target.state.rock })
	end
	return false
end

return moss
