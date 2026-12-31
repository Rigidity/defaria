-- A plot stores its water as actual fluid. Rich loam produces a quick
-- first meal. Mulch stretches one can further. Sandy soils drain fast,
-- but suit shore plants and flowers from the warm valleys.
local soils = {
	loam  = { dry = 0.18, fertility = 1.12, hint = "Rich • try Honeybell" },
	mulch = { dry = 0.08, fertility = 0.94, hint = "Retains water • try Silverreed" },
	sand  = { dry = 0.32, fertility = 0.83, hint = "Drains fast • try Duskbell" },
	rust  = { dry = 0.24, fertility = 0.91, hint = "Warm • try Cinderbloom" },
}

-- Seconds to maturity at normal vigor, favourite soil, season,
-- moisture range, light range and preferred temperature in degrees C.
local crops = {
	honeybell    = { seconds = 56, home = "loam",  season = "Spring", wet = {25, 82}, light = {8, 15}, temp = 18 },
	ribbon_grass = { seconds = 72, home = "loam",  season = "Summer", wet = {16, 72}, light = {6, 15}, temp = 23 },
	duskbell     = { seconds = 82, home = "sand",  season = "Autumn", wet = {18, 64}, light = {1, 9},  temp = 12 },
	cinderbloom  = { seconds = 90, home = "rust",  season = "Summer", wet = {8, 50},  light = {9, 15}, temp = 26 },
	stillbloom   = { seconds = 70, home = "mulch", season = "Winter", wet = {40, 95}, light = {2, 11}, temp = 4 },
	silverreed   = { seconds = 84, home = "mulch", season = "Spring", wet = {55, 100}, light = {6, 15}, temp = 15 },
}

local step = 2
local function reset(data)
	data.growth = 0
	data.vigor = 0
	data.samples = 0
end

local function water(bed, soil, sun, temperature, rain)
	local data, tank = bed.data, bed.tanks.moisture
	-- An adjacent furrow feeds both banks, paying for each top-up.
	if tank.amount < 60 then
		for _, side in { "north", "east", "south", "west" } do
			local beside = bed:neighbour(side)
			local fluid = beside and beside.fluid
			if fluid and fluid.id == "defaria:water" then
				tank:draw(side, 60 - tank.amount)
				if tank.amount >= 60 then break end
			end
		end
	end
	local loss = soil.dry * (0.5 + sun) * math.clamp(temperature / 18, 0.35, 2) * (1 - rain)
	if tank.amount > 80 then loss += soil.dry * 2 end
	if tank.amount > 0 then
		local owed = (data.fraction or 0) + loss * step
		tank:evaporate(math.floor(owed))
		data.fraction = owed % 1
	end
	local damp = if tank.amount > 0 then "wet" else "dry"
	if bed.state.damp ~= damp then bed:set_state({ damp = damp }) end
	return tank.amount
end

local function conditions(crop, soil, kind, moisture, brightness, temperature, season, tired, lamp)
	if moisture == 0 then return 0, "Dry • water the roots" end
	if brightness < 2 then return 0, "Dark • add a lamp" end
	local rate = soil.fertility
	local worst, hint = 1, "Healthy"
	local function factor(value, advice)
		rate *= value
		if value < worst then worst, hint = value, advice end
	end
	if kind == crop.home then rate *= if kind == "loam" then 1.32 else 1.52 end
	if season == crop.season then rate *= 1.15 end
	if tired then factor(0.8, "Rotate after harvest") end
	if moisture < crop.wet[1] then factor(0.62, "Thirsty • add water") end
	if moisture > crop.wet[2] then factor(0.65, "Wet • let it drain") end
	if brightness < crop.light[1] then factor(0.55, "Dim • add a lamp") end
	if brightness > crop.light[2] then factor(0.7, if brightness == lamp then "Bright • move lamp back" else "Bright • give shade") end
	local delta = temperature - crop.temp
	if math.abs(delta) > 6 then
		factor(math.max(0.45, 1 - (math.abs(delta) - 6) / 22),
			if delta < 0 then "Cold • add a lamp" elseif lamp > 8 then "Hot • move lamp back" else "Hot • give shade")
	end
	if hint == "Healthy" and rate >= 1.2 then hint = "Thriving" end
	return rate, hint
end

-- Planting a gathered specimen always starts at zero. A wild specimen
-- elsewhere (including one touching this bed) never gains extra drops.
local function plant_stock(bed, plant)
	if not plant:is("#bed_crop") then return end
	local name = string.match(plant.id, "^defaria:(.+)$")
	if not crops[name] then return end
	if plant:set("defaria:crop_" .. name, plant.state) then
		reset(bed.data)
		bed:set_status("Rooting • keep soil moist")
	end
end

function on_neighbour_changed(bed, face)
	if face ~= "up" then return end
	local plant = bed:neighbour("up")
	if plant then plant_stock(bed, plant) end
	if not bed:scheduled() then bed:schedule(1) end
end

function on_use(bed, player)
	if not player then return end
	local soil = soils[bed.state.kind]
	player:tell(string.format("%s • %d%% fertility • %d%% wet. Sneak to plant.",
		soil.hint, math.round(soil.fertility * 100), bed.tanks.moisture.amount))
end

-- Show the pour on the next hook. Leave the next growth sample and
-- evaporation unchanged even if the player keeps clicking.
function on_watered(bed)
	if bed.tanks.moisture.amount == 0 then return end
	if bed.state.damp ~= "wet" then bed:set_state({ damp = "wet" }) end
	local plant = bed:neighbour("up")
	if plant and plant.id ~= "air" and (plant.state.stage == "ripe" or plant.state.stage == "prime") then return end
	bed:set_status(string.format("Watered • %d%% wet", bed.tanks.moisture.amount))
	world.show_particles("defaria:spray", bed.pos + vector.create(0.5, 1, 0.5))
end

function on_placed(bed)
	bed:schedule(1)
end

function on_random_tick(bed)
	-- Also starts old plots saved before they had a timer.
	if not bed:scheduled() then bed:schedule(1) end
end

function on_scheduled(bed)
	bed:schedule(step * 20)
	local plant = bed:neighbour("up")
	if not plant or not plant.light then return end
	plant_stock(bed, plant)
	local data, kind = bed.data, bed.state.kind
	local soil, now = soils[kind], world.time()
	local light = plant.light
	local weather = world.weather(bed.pos)
	local rain = if weather then weather.rain else 0
	local sun = now.daylight * light.sky / 15
	local lamp = math.max(light.red, light.green, light.blue)
	local brightness = math.max(sun * 15 * (1 - 0.4 * rain), lamp)
	local temperature = (now.temperature or 16) + (sun - 0.5) * 6 + math.max(0, lamp - 8) * 2 - rain * 3
	if kind == "rust" then temperature += 4 end
	local moisture = water(bed, soil, sun, temperature, rain)
	local name = string.match(plant.id, "^defaria:crop_(.+)$")
	local crop = crops[name]
	if not crop then
		-- A never-planted plot should still stack when dug up.
		if data.growth then reset(data) end
		bed:set_status(if plant.id == "air" then "Sneak + use to plant • " .. kind else "Clear the plot to plant")
		return
	end
	local stage = plant.state.stage
	if stage == "ripe" or stage == "prime" then
		bed:set_status(if stage == "prime" then "Ready • empty hand to pick 4" else "Ready • empty hand to pick 2")
		return
	end
	local rate, hint = conditions(crop, soil, kind, moisture, brightness, temperature, now.season, data.last == name, lamp)
	if not data.growth then reset(data) end
	data.growth += step * rate / crop.seconds
	if rate > 0 then
		data.vigor += rate
		data.samples += 1
	end
	if data.growth >= 1 then
		local prime = data.vigor / data.samples >= 1.12
		plant:set_state({ stage = if prime then "prime" else "ripe" })
		data.last = name
		bed:set_status(if prime then "Ready • empty hand to pick 4" else "Ready • empty hand to pick 2")
	else
		if data.growth >= 0.38 and stage == "sprout" then plant:set_state({ stage = "young" }) end
		bed:set_status(string.format("%d%% • %d%% wet • %s", math.floor(data.growth * 100), moisture, hint))
	end
end
