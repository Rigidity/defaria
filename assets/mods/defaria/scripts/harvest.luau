-- The live stage, never a queued snapshot, owns the harvest. Take it
-- before giving anything so simultaneous uses can't claim it twice.
function on_use(plant, player)
	if not player then return end
	local state = plant.state
	local count = if state.stage == "prime" then 4 elseif state.stage == "ripe" then 2 else 0
	if count == 0 then return end
	local bed = plant:neighbour("down")
	if not bed or bed.id ~= "defaria:growing_bed" then return end
	local stock = string.gsub(plant.id, ":crop_", ":")
	if not plant:set_state({ stage = "sprout" }) then return end
	bed.data.growth = 0
	bed.data.vigor = 0
	bed.data.samples = 0
	bed:schedule(1)
	local props = if state.color then { color = state.color } else {}
	local gathered = player:give(stock, count, props)
	if gathered < count then world.drop(stock, plant, count - gathered, props) end
	world.play_sound("defaria:leaves", plant)
end
