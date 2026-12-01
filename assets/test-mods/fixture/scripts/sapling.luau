-- A sapling grows into an oak on a random tick, if there's room.
function on_random_tick(block)
	world.place_feature("fixture:oak", block.pos)
end
