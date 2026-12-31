local plots = {}
for x = -1, 1 do
	for z = -1, 1 do
		if x ~= 0 or z ~= 0 then table.insert(plots, vector.create(x, 0, z)) end
	end
end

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
	elseif tank:sprinkle(58, plots) > 0 then
		m:set_status("Watering nearby soil")
		world.show_particles("defaria:spray", m.pos + vector.create(0.5, 1, 0.5))
	else
		m:set_status("Waiting for thirsty soil")
	end
	m:schedule(80)
end
