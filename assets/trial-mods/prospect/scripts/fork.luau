local ore = { block = "defaria:stone", when = { ore = { ["not"] = "none" } } }

-- One cube is narrower than a chunk. Every chunk touched contains a
-- corner, even across negative coordinates. world.find skips unloaded land.
local function sound(center)
    for _, x in { -5, 5 } do
        for _, y in { -5, 5 } do
            for _, z in { -5, 5 } do
                if not world.block(center + vector.create(x, y, z)) then
                    return "incomplete (try closer or deeper)"
                end
            end
        end
    end

    local hits = world.find(center, 5, ore)
    if #hits == 0 then
        return "no signal"
    elseif #hits == 64 then
        -- At the result limit the nearest to the cube's middle may
        -- exclude those closest to the vertical line.
        return "dense ore (try nearby)"
    end

    local nearest = {}
    for _, hit in hits do
        local offset = hit.pos - center
        local distance = math.max(math.abs(offset.x), math.abs(offset.z))
        local id = hit.state.ore
        nearest[id] = math.min(nearest[id] or 5, distance)
    end
    local clues = {}
    for id, distance in nearest do
        local strength = if distance <= 1 then "strong" elseif distance <= 3 then "steady" else "faint"
        table.insert(clues, world.material_def(id).name .. " " .. strength)
    end
    table.sort(clues)
    return table.concat(clues, ", ")
end

function on_use(item, player)
    if not player.target then
        player:tell("Aim the fork at the ground.")
        return
    end
    local pos = player.target.pos
    local upper = sound(pos - vector.create(0, 5, 0))
    local lower = sound(pos - vector.create(0, 16, 0))
    player:tell("Fork  |  0-10 down: " .. upper .. "  |  11-21 down: " .. lower)
end
