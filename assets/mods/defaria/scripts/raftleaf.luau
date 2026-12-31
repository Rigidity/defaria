-- Only the reed seeds pads, so a patch stays close to its bank.
local function afloat(block)
	local below = block:neighbour("down")
	if not below then
		return nil
	end
	local water = below.fluid
	return block.fluid == nil and water ~= nil and water.id == "defaria:water" and water.amount >= 800
end

local directions = { "north", "south", "east", "west" }

local function supported(block)
	local below = block:neighbour("down")
	return not below
		or (below.id ~= "air" and not below:is("#shore_detail"))
		or (below.fluid and below.fluid.id == "defaria:water")
end

function on_placed(block)
	if block.id == "defaria:raftleaf" and not supported(block) then
		block:destroy({ drops = true })
	end
end

function on_random_tick(block)
	if block.id == "defaria:raftleaf" then
		if not supported(block) then
			block:destroy()
		end
		return
	end
	for _, face in directions do
		local pad = block:neighbour(face)
		if pad and pad.id == "air" and afloat(pad) then
			pad:set("defaria:raftleaf", { facing = directions[math.random(1, 4)] })
			return
		end
	end
end
