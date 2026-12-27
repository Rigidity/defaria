-- Shapes each crooked oak: a trunk that leans as it climbs, a few branches
-- on their sides, and a ragged clump of leaves at the end of each.
local UP = vector.create(0, 1, 0)
local SIDES = {
	{ way = vector.create(1, 0, 0), axis = "x" },
	{ way = vector.create(-1, 0, 0), axis = "x" },
	{ way = vector.create(0, 0, 1), axis = "z" },
	{ way = vector.create(0, 0, -1), axis = "z" },
}

local function clump(tree, middle, size)
	for x = -size, size do
		for y = -1, size - 1 do
			for z = -size, size do
				local far = vector.magnitude(vector.create(x, y * 1.4, z))
				if far < size - 0.2 or (far < size + 0.4 and math.random() < 0.6) then
					tree:leaves(middle + vector.create(x, y, z))
				end
			end
		end
	end
end

function on_shape(tree)
	local height = math.random(7, 10)
	local lean = SIDES[math.random(#SIDES)]
	-- The top of the trunk so far.
	local at = vector.zero
	for y = 0, height - 1 do
		tree:log(at)
		if (y == 2 or y == 5) and math.random() < 0.8 then
			at += lean.way
			tree:log(at, { axis = lean.axis })
		end
		if y >= 3 and y < height - 2 and math.random() < 0.6 then
			local side = SIDES[math.random(#SIDES)]
			local tip = at
			for _ = 1, math.random(2, 3) do
				tip += side.way
				tree:log(tip, { axis = side.axis })
			end
			clump(tree, tip + UP, 2)
		end
		at += UP
	end
	clump(tree, at, math.random(2, 3))
end
