-- Checks that random events are seen to, on the private world (harness/world.sh), whose commands bring
-- them about: lc run scripts/random.lua NAME... Each character does one part again and again; the
-- names decide which: they end in the number of a part.
local part = tonumber(bots.name:match("(%d+)$")) or 1
local ROUNDS = 3
-- Where it happens.
local X, Z = 3222, 3230

local function command(text) sdk.sendCommand(text) sdk.waitForTicks(1) end
local function go(x, z)
    for _ = 1, 8 do
        command(("tele 0,%d,%d,%d,%d"):format(x // 64, z // 64, x % 64, z % 64))
        sdk.waitForTicks(2)
        local me = sdk.getPlayer()
        if math.max(math.abs(me.x - x), math.abs(me.z - z)) < 5 then return end
    end
end
local function near(x, z)
    local me = sdk.getPlayer()
    return math.max(math.abs(me.x - x), math.abs(me.z - z)) <= 8
end

local seen = {}
on("random", function(r)
    seen[#seen + 1] = r
    if not r.success then print("  ", r.event, r.message) end
end)
-- Brings an event about, and waits until everything is over that comes of it. `busy` gets the player to
-- do what the event is about.
local good, all = 0, 0
local function try(what, text, expect, over, limit, busy)
    seen = {}
    command("~random")
    local since = sdk.getTick()
    for _ = 1, 20 do
        if busy then
            local task = spawn(busy)
            pcall(sdk.waitForCondition, function(s) return s.player.animId ~= -1 or task.isDone() end, 15000)
        end
        since = sdk.getTick()
        sdk.sendCommand(type(text) == "function" and text() or text)
        sdk.waitForTicks(2)
        local none = false
        for _, m in ipairs(sdk.getChat({ types = { 0 }, limit = 5 })) do if m.tick > since and m.text:find("Nothing to spoil") then none = true end end
        if not none then break end
    end
    local ok = pcall(sdk.waitForCondition, function()
        for _, r in ipairs(seen) do if expect[r.event] and r.success and not sdk.getRandomEvent() and (not over or over()) then return true end end
    end, (limit or 150) * 600)
    local fine = ok
    for _, r in ipairs(seen) do if not r.success then fine = false end end
    all = all + 1
    if fine then good = good + 1 end
    local told = {}
    for i, r in ipairs(seen) do told[i] = ("%s: %s (%d)"):format(r.event, r.message, r.ticks) end
    local me = sdk.getPlayer()
    if me.respawnCount > 0 then print("DIED") end
    print(fine and "ok" or "FAILED", what, ("at %d,%d:"):format(X, Z), table.concat(told, ", "), sdk.getTick() - since .. " ticks", me.hp .. " hp", fine and "" or show(sdk.getDialog().text))
    sdk.waitForTicks(3)
end
local function has(name) return function() return sdk.findInventoryItem(name) ~= nil end end
local function give(...) for _, it in ipairs({ ... }) do command("give " .. it) end end
local function clear()
    for i, it in ipairs(sdk.getInventory()) do sdk.sendDropItem(it.slot) if i % 4 == 0 then sdk.waitForTicks(1) end end
    sdk.waitForTicks(2)
end

bot.skipTutorial()
bot.dismissBlockingUI()
-- In the open, in banks and shops, in a mine and in a dungeon.
local PLACES = { { 3222, 3230 }, { 3185, 3436 }, { 3093, 3243 }, { 3211, 3246 }, { 2946, 3369 }, { 3285, 3365 }, { 3097, 9868 }, { 3019, 9812 }, { 3253, 3266 } }
local function back() return near(X, Z) end
local function anywhere()
    X, Z = table.unpack(PLACES[math.random(#PLACES)])
    go(X, Z)
end
local parts = {
    function() anywhere() try("swarm", "~macro_event 1", { guardian = true }, back) end,
    function() anywhere() try("genie", "~macro_event 2", { lamp = true }, back) end,
    function() anywhere() try("dwarf", "~macro_event 3", { dwarf = true }, back) end,
    function() anywhere() try("old man", "~macro_event 4", { ["old man"] = true }, back) end,
    function() anywhere() try("plant", "~macro_event 5", { plant = true }, back) end,
    function() anywhere() clear() try("box", "~macro_event 6", { box = true }, back) end,
    function() anywhere() try("mime", "~macro_event 7", { mime = true }, back, 500) end,
    function() anywhere() try("maze", "~macro_event 8", { maze = true }, back, 500) end,
    function() for i = 1, 6 do anywhere() command("setstat hitpoints 10") try("guardian " .. i, "~skill_event " .. i, { guardian = true }, back) end end,
    function()
        anywhere() clear() give("rune_axe 1") command("setstat woodcutting 60") command("setstat attack 60")
        try("axe head", "~skill_event 7", { ["lost head"] = true }, has("^rune axe$"))
        bot.equipItem("^rune axe$") give("logs 28")
        try("worn axe head", "~skill_event 7", { ["lost head"] = true }, function() return sdk.findEquipmentItem("^rune axe$") ~= nil end)
    end,
    function()
        anywhere() clear() give("rune_pickaxe 1") command("setstat mining 60") command("setstat attack 60")
        try("pickaxe head", "~skill_event 8", { ["lost head"] = true }, has("^rune pickaxe$"))
        bot.equipItem("^rune pickaxe$")
        try("worn pickaxe head", "~skill_event 8", { ["lost head"] = true }, function() return sdk.findEquipmentItem("^rune pickaxe$") ~= nil end)
    end,
    function()
        X, Z = 3222, 3230 go(X, Z) clear() give("bronze_axe 1")
        try("ent", "~skill_event 9", { ent = true }, has("^bronze axe$"), nil, function() bot.chopTree() end)
    end,
    function()
        X, Z = 3285, 3365 go(X, Z) clear() give("bronze_pickaxe 1")
        try("gas rock", "~skill_event 10", { ["gas rock"] = true }, has("^bronze pickaxe$"), nil, function() bot.mineRock("copper|tin") end)
    end,
    function()
        -- For three characters, as each needs a spot of its own that stays where it is.
        local spots = { { 3088, 3229 }, { 2633, 3690 }, { 2875, 3342 } }
        for i, spot in ipairs(spots) do
            if bots.get("spot" .. i) == bots.name or bots.claim("spot" .. i, bots.name) then X, Z = table.unpack(spot) break end
        end
        for i = 11, 12 do
            go(X, Z) clear() give("net 1")
            local what = i == 11 and "big fish" or "whirlpool"
            -- Of several spots side by side it is the one that is fished at.
            local function text()
                local me = sdk.getPlayer()
                local at = sdk.getNearbyNpc(me.combat.targetIndex) or me
                return ("~skill_event %d %d %d"):format(i, at.x - me.x, at.z - me.z)
            end
            try(what, text, { [what] = true }, has("^small fishing net$"), nil, function() bot.interactNpc("^fishing spot$", "^net$") end)
        end
    end,
    function() go(3213, 3424) try("gas chest", "~skill_event 13", { ["gas chest"] = true }) end,
}
local now = (part - 1) % #parts + 1
for _ = 1, ROUNDS do parts[now]() end
print(("part %d: %d of %d"):format(now, good, all))
sdk.logout()
