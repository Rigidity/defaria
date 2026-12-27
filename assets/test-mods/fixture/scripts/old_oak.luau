-- An old oak groans as it's felled, and its logs lie where they stood.
function on_fell(tree, player)
	world.play_sound("fixture:wood", tree.block)
	return { drops = "world" }
end
