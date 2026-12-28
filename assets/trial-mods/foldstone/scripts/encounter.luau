-- Four irregular strata. They lift and turn apart around an empty centre.
-- Each is the base game's stone (Retro Diffusion home-flecked-stone_2).
local v = vector.create
local body = {
    item = "defaria:stone",
    parts = {
        { size = v(.67, .10, .55), rest = v(0, .05, 0), rotation = v(0, -8, 0),
          moving = v(-.12, .36, -.095), turn = v(0, -35, -49) },
        { size = v(.70, .11, .48), rest = v(.03, .155, -.02), rotation = v(0, 6, 0),
          moving = v(.125, .38, .09), turn = v(0, -35, -50) },
        { size = v(.55, .09, .44), rest = v(-.03, .255, .02), rotation = v(0, 13, 0),
          moving = v(-.08, .69, .14), turn = v(34, 55, 0) },
        { size = v(.37, .08, .32), rest = v(-.07, .34, .04), rotation = v(0, 21, 0),
          moving = v(.10, .82, -.18), turn = v(-27, 50, 0) },
    },
    radius = 5, speed = .85, shy = 3, release = 4, transition = .65,
    near = { block = "defaria:stone", materials = "#ore" },
    chance = .33, rest = 1.9, linger = 3.8,
}

commands.register("foldstone", "", function(player)
    if not player then
        return false, "Stand on the ground to try this."
    end
    -- Find a footing ahead, including through a little grass or a small rise.
    local forward = v(player.look.x, 0, player.look.z)
    if vector.magnitude(forward) < .01 then
        return false, "Look ahead across a level patch."
    end
    local ahead = player.pos + vector.normalize(forward) * 5
    for dy = 0, -4, -1 do
        if world.wander(ahead + v(0, dy, 0), body) then
            return "A Foldstone stirs."
        end
    end
    return false, "No room. Try a dry, open patch five blocks ahead."
end)
