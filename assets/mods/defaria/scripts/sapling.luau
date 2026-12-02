-- A sapling (blocks/sapling.json5) grows into a tree of its wood on a
-- random tick, if there's room: the feature named as its wood is, the
-- tree the terrain grows (features/oak.json5 for oak).
function on_random_tick(block)
	world.place_feature(block.state.wood, block.pos)
end
