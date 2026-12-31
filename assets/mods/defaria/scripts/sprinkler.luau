function on_placed(m)
	m:schedule(1)
end

function on_random_tick(m)
	if not m:scheduled() then m:schedule(1) end
end

function on_scheduled(m)
	local tank = m.tanks.water
	if tank.amount == 0 then
		m:set_status("Add water by pipe or by hand")
	elseif tank:sprinkle(58) > 0 then
		m:set_status("Watering nearby soil")
		world.show_particles("defaria:spray", m.pos + vector.create(0.5, 1, 0.5))
	else
		m:set_status("Waiting for thirsty soil")
	end
	m:schedule(80)
end
