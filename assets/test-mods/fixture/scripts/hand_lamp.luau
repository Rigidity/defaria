-- A lamp to carry (items/hand_lamp.json5).

-- Each use spends 15 of its charge; one with none is charged full.
function on_use(item, player)
	local charge = item.data.charge
	item.data.charge = if charge > 0 then math.max(charge - 15, 0) else 100
end
