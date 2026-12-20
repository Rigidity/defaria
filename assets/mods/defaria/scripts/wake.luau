function on_player_joined(player)
    if not player:knows_clue("defaria:thaw") and player:count("defaria:record") > 0 then
        player:tell("Thaw complete. Right-click the log in hand. L opens your journal and J shows your tasks.")
    end
end
