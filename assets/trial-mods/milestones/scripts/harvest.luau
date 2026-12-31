function on_block_mined(block, player, old)
	local bed = block:neighbour("down")
	if not bed or bed.id ~= "defaria:growing_bed" then return end
	-- The voxel is empty now. Its block item inherits the crop tag.
	local item = world.item_def(old.id)
	if item and item.block == old.id and table.find(item.tags, "bed_crop") then
		player:complete("milestones:harvest", "picked")
	end
end
