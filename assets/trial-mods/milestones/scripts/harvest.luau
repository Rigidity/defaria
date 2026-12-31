-- The mined voxel is already empty, so we can't call block:is("#bed_crop").
local crops = {
	["defaria:honeybell"] = true,
	["defaria:duskbell"] = true,
	["defaria:cinderbloom"] = true,
	["defaria:stillbloom"] = true,
	["defaria:ribbon_grass"] = true,
	["defaria:silverreed"] = true,
}

function on_block_mined(block, player, old)
	if not crops[old.id] then return end
	local bed = block:neighbour("down")
	if bed and bed.id == "defaria:growing_bed" then
		player:complete("milestones:harvest", "picked")
	end
end
