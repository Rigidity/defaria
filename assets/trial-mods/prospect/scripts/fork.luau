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

-- The click supplies both its target and its own eye position. Check
-- the nearest point of the block against the server's player instead.
local function inReach(player, pos)
    for _, current in world.players() do
        if current.id == player.id then
            local nearest = vector.clamp(current.pos, pos, pos + vector.create(1, 1, 1))
            return vector.magnitude(nearest - current.pos) <= 8
        end
    end
    return false
end

function on_use(item, player)
    if not player.target then
        player:tell("Aim the fork at the ground.")
        return
    end
    local pos = player.target.pos
    if not inReach(player, pos) then
        player:tell("Move closer to sample that spot.")
        return
    end
    local upper = "Fork  |  0-10 down: " .. sound(pos - vector.create(0, 5, 0))
    local lower = "11-21 down: " .. sound(pos - vector.create(0, 16, 0))
    local line = upper .. "  |  " .. lower
    if #line <= 256 then
        player:tell(line)
    else
        player:tell(upper)
        player:tell("Fork  |  " .. lower)
    end
end
