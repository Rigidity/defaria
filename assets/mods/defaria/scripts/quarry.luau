local messages = {
	mined = "Cutting 3×3 • tube out the top",
	power = "Waiting for power • 500 J per block",
	full = "Clear output or tube to a crate",
	empty = "Shaft clear • move the quarry",
	blocked = "Clear obstructions or move the quarry",
	unloaded = "Keep the shaft loaded",
}

function on_tick(m)
	-- One cut a second. A stalled machine checks the shaft just as
	-- often, even if its buffer stays full. Timers can go backwards
	-- when the machine moves between worlds.
	local now = world.time().ticks
	local data = m.data
	if now >= data.last and now - data.last < 20 then return end
	local result = m:drill()
	if result ~= "power" then data.last = now end
	m:set_active(result == "mined")
	m:set_status(messages[result])
end
