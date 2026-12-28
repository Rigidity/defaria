-- A whistle (items/whistle.json5), which has a use for Shift.

function on_use(item, player)
	player:tell(if player.sneaking then "Fweeeeeet!" else "Fweet!")
end
