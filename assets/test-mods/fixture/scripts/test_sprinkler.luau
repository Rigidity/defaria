function on_use(m)
	m.data.moved = m.tanks.supply:sprinkle(60, {
		vector.create(-1, 0, 0), vector.create(1, 0, 0), vector.create(1, 0, 1),
	})
end
