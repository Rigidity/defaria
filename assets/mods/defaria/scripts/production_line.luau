-- Anyone watching can learn from a shared line. This checks the live
-- connections at completion, regardless of who loaded the ingredients.
function on_recipe_finished(press)
	local input, output = false, false
	for _, port in ipairs(press.ports) do
		if port.kind == "defaria:item" and port.network and not port.frozen then
			input = input or port.role == "input"
			output = output or port.role == "output"
		end
	end
	if not (input and output) then return end

	local centre = press.pos + vector.create(0.5, 0.5, 0.5)
	for _, player in ipairs(world.players()) do
		if vector.magnitude(player.pos - centre) <= 8 then
			player:complete("defaria:07_line", "running")
		end
	end
end
