local messages = {
	mined = "Cutting 3×3 • tube out the top",
	power = "Waiting for power • 500 J per block",
	full = "Clear output or tube to a crate",
	empty = "Shaft clear • move the quarry",
	blocked = "Clear obstructions or move the quarry",
	unloaded = "Keep the shaft loaded",
}

function on_tick(m)
	-- A successful cut gets a full second of cooldown. When stalled,
	-- retry on a clock phase by position, without writing a new timer
	-- to the chunk every second. Timers can go backwards between worlds.
	local now = world.time().ticks
	local data = m.data
	if now >= data.last and now - data.last < 20 then return end
	if m.status and m.status ~= messages.mined then
		if (now + m.pos.x + 3 * m.pos.z) % 20 ~= 0 then return end
	end
	local result = m:drill()
	if result == "mined" then data.last = now end
	m:set_active(result == "mined")
	m:set_status(messages[result])
end
