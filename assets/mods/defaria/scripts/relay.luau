function on_use(relay, player)
    if not player then return end
    if relay.active then
        player:find_clue("defaria:bearing")
        player:complete("defaria:uplink", "read")
        player:tell("Relay Nine online. Open the journal (L) for the return signal.")
    else
        player:tell("Relay Nine offline. Wire any side to the back of a fuelled generator. Shift-click to attach wire.")
    end
end
