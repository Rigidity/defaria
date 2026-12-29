local messages = {
	mined = "Cutting 3×3 • tube out the top",
	power = "Waiting for power • 500 J per block",
	full = "Clear output or tube to a crate",
	empty = "Shaft clear • move the quarry",
	blocked = "Clear obstructions or move the quarry",
	unloaded = "Keep the shaft loaded",
}

function on_tick(m)
	-- A cut empties the 500 J buffer. At 500 W the network refills
	-- it in one second, even when several ticks share a frame.
	local now = world.time().ticks
	if m.active then
		-- Keep the lamp on while charging. Give the display an extra
		-- frame (up to five ticks) before reporting a power failure.
		if m.energy.room > 0 then
			local last = m.data.last
			if now >= last and now - last < 25 then return end
		end
	elseif (now + m.pos.x + 3 * m.pos.z) % 20 >= 6 then
		-- Spread idle retries across positions without writing idle
		-- timers to disk. Other planets sample time once per frame.
		return
	end
	local result = m:drill()
	if result == "mined" then m.data.last = now end
	m:set_active(result == "mined")
	m:set_status(messages[result])
end
