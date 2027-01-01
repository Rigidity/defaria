-- Taking a point leaves the root in the rock. Mining removes it entirely.
function on_use(block, player)
	if not player or block.id ~= "defaria:crystal_cluster" then return end
	if not block:set("defaria:crystal_bud") then return end
	if player:give("defaria:crystal_shard", 1) == 0 then
		world.drop("defaria:crystal_shard", block)
	end
	world.play_sound("defaria:crystal", block)
end

function on_random_tick(block)
	if block.id == "defaria:crystal_bud" then
		if not block.fluid and math.random(5) == 1 then
			block:set("defaria:crystal_cluster")
		end
		return
	end
	local core = block.id == "defaria:crystal_core"
	if not core and math.random(3) ~= 1 then return end
	for _, player in world.players() do
		local d = player.pos - block.pos
		if d.x*d.x + d.y*d.y + d.z*d.z < 144 then
			world.play_sound(if core then "defaria:crystal_core" else "defaria:crystal", block)
			return
		end
	end
end
