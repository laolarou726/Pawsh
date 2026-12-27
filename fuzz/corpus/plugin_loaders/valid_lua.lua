local x = 0
for i = 1, 5 do x = x + i end
pawsh.register_command({ id = "seed.cmd", title = "Seed " .. x })
