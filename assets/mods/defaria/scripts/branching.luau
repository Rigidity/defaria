-- Each fork starts in the trunk, crosses to one side and turns up before
-- the crown. The shape runner seeds these choices separately for every tree.
local up = vector.create(0, 1, 0)
local sides = {
	{ step = vector.create(1, 0, 0), arm = "arm_x", fork = "fork_east", elbow = "elbow_east" },
	{ step = vector.create(0, 0, 1), arm = "arm_z", fork = "fork_south", elbow = "elbow_south" },
	{ step = vector.create(-1, 0, 0), arm = "arm_x", fork = "fork_west", elbow = "elbow_west" },
	{ step = vector.create(0, 0, -1), arm = "arm_z", fork = "fork_north", elbow = "elbow_north" },
}

-- Keep the core continuous and break up the outline. A willow trails
-- only from leaves that really grew along the rim.
local function layer(tree, center, radius, trail)
	for x = -radius, radius do
		for z = -radius, radius do
			local d = x*x + z*z
			if d <= radius*radius or (d == radius*radius + 1 and math.random() < 0.38) then
				local leaf = center + vector.create(x, 0, z)
				tree:leaves(leaf)
				if trail and d >= radius*radius and math.random() < 0.42 then
					for i = 1, math.random(1, 3) do
						tree:leaves(leaf - up*i)
					end
				end
			end
		end
	end
end

local function crown(tree, center, width, willow)
	if width > 1 then
		layer(tree, center - up, width - 1, false)
	end
	layer(tree, center, width, willow)
	layer(tree, center + up, math.max(1, width - 1), false)
	if width > 2 and math.random() < 0.55 then
		layer(tree, center + up*2 + sides[math.random(4)].step, 1, false)
	end
end

function on_shape(tree)
	local tall = tree.id == "defaria:sailwood"
	local willow = tree.id == "defaria:driftwillow"
	local thorn = tree.id == "defaria:paperthorn"
	local small = tree.id == "defaria:wickwood"
	local height = if tall then math.random(6, 9) elseif small then math.random(3, 4)
		elseif willow or thorn then math.random(5, 6) else math.random(5, 7)
	local count = if small then math.random(0, 1) elseif thorn then 2 else math.random(2, 3)
	local lowest = math.max(2, height - count - math.random(1, 2))
	local first = math.random(4)
	local turn = if math.random() < 0.5 then 1 else -1

	for y = 0, height - 1 do
		local section = if y == 0 and not small then "foot"
			elseif y < lowest and not small then "bole"
			elseif y >= height - 1 then "leader" else "stem"
		tree:log(up*y, { branch = section })
	end

	-- Spiral around the stem. Stagger both height and span to leave sky
	-- between the lower crown and the leader on tall trees.
	for i = 1, count do
		local offset = if i == 1 then 0 elseif i == 2 then turn else 2
		local side = sides[(first - 1 + offset) % 4 + 1]
		local y = lowest + i - 1
		local at = up*y
		tree:log(at, { branch = side.fork })
		local span = if small then 1 elseif thorn then math.random(2, 3)
			elseif willow then 2 elseif tall then math.random(1, 3) else math.random(1, 2)
		for _ = 1, span - 1 do
			at += side.step
			tree:log(at, { branch = side.arm })
		end
		at += side.step
		tree:log(at, { branch = side.elbow })
		local rise = if small or willow then 0 else math.random(0, 1)
		for _ = 1, rise do
			at += up
			tree:log(at, { branch = "shoot" })
		end
		local spread = if thorn or small then 1 else 2
		crown(tree, at + up, spread, willow)
		if not small and not willow then
			-- Let uneven lower leaves wrap around the end of the limb.
			layer(tree, at + side.step, 1, false)
		end
	end

	local width = if small or thorn then 2 elseif tall then 3 else math.random(2, 3)
	crown(tree, up*height, width, willow)
end
