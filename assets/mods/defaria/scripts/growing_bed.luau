-- A furrow shared by two rows can water both. Ignore thin films of rain.
local SIDES = { "north", "east", "south", "west" }

local function watered(bed)
	for _, side in ipairs(SIDES) do
		local beside = bed:neighbour(side)
		local fluid = beside and beside.fluid
		if fluid and fluid.id == "defaria:water" and fluid.amount >= 250 then
			return true
		end
	end
	return false
end

-- About once a minute. Leave the parent in place so the next harvest
-- needs no replanting. Copy the colour too (a pink Cinderbloom stays pink).
function on_random_tick(bed)
	local above = bed:neighbour("up")
	if not above or above.id ~= "air" or above.fluid or not watered(bed) then
		return
	end
	for _, side in ipairs(SIDES) do
		local plant = above:neighbour(side)
		if plant and plant:is("#bed_crop") then
			above:set(plant.id, plant.state)
			return
		end
	end
end
