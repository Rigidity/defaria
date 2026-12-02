-- Where the quests start (blocks/waystone.json5): using it completes the
-- first quest's script goal, and finds a clue (clues/waystone.json5).
function on_use(block, player)
	player:complete("fixture:waystone", "touched")
	player:find_clue("fixture:waystone")
end
