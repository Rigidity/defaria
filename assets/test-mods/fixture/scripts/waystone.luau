-- Where the quests start (blocks/waystone.json5): using it completes the
-- first quest's script goal.
function on_use(block, player)
	player:complete("fixture:waystone", "touched")
end
