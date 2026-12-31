local beds = { ["defaria:dirt"] = "loam", ["defaria:sand"] = "sand", ["defaria:rust_sand"] = "rust" }

function on_use(_, player)
	local ground = player.target
	if not ground or ground.id ~= "defaria:soil" then return end
	local bed = beds[ground.state.soil]
	local above = ground:neighbour("up")
	if not bed or not above or above.id ~= "air" or above.fluid then
		player:tell("Clear the space over dirt or sand first")
		return
	end
	if ground:set("defaria:growing_bed", { kind = bed }) then
		player:wear_tool(1)
		world.play_sound("defaria:soil_hit", ground)
	end
end
