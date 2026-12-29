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
	-- spread retries by position without writing idle timers to disk.
	-- Other planets sample the clock once per frame, so allow a full
	-- frame (up to five ticks) to pass without missing the window.
	local now = world.time().ticks
	local data = m.data
	if now >= data.last and now - data.last < 20 then return end
	if not m.active and (now + m.pos.x + 3 * m.pos.z) % 20 >= 6 then return end
	local result = m:drill()
	if result == "mined" then data.last = now end
	m:set_active(result == "mined")
	m:set_status(messages[result])
end
