-- A mined crop has no item of its own. Its original stock has the tag.
function on_block_mined(block, player, old)
	if old.state.stage ~= "ripe" and old.state.stage ~= "prime" then return end
	local stock, matches = string.gsub(old.id, "^defaria:crop_", "defaria:")
	if matches == 0 then return end
	local item = world.item_def(stock)
	if item and table.find(item.tags, "bed_crop") then
		player:complete("milestones:harvest", "picked")
	end
end
