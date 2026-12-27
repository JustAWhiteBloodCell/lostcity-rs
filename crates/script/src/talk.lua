-- Chat, dialogues and interfaces, and what rs-sdk has for its connection.
local native, prelude = ...
local Regex, TICK, chat, sent, til, answer, matches, wait =
    prelude.Regex, prelude.TICK, prelude.chat, prelude.sent, prelude.til, prelude.answer, prelude.matches, prelude.wait

local TALK = { 1, 2, 3, 6, 7 }

local function filter(options)
    local kinds, from = {}, options.from and options.from:lower()
    for _, kind in ipairs(options.types or TALK) do kinds[kind] = true end
    return function(m)
        return kinds[m.type] and (options.includeSelf or not m.fromSelf) and (not from or m.sender:lower():find(from, 1, true))
            and (not options.matching or matches(options.matching, m.text))
    end
end
local function newest() return #chat > 0 and chat[#chat].observationId or 0 end
local function since(id, wanted)
    local found = {}
    for _, m in ipairs(chat) do if m.observationId > id and wanted(m) then found[#found + 1] = m end end
    return found
end

local seen = 0
-- What others said since the last call.
function sdk.getNewChat(options)
    local found = since(seen, filter(options or {}))
    seen = newest()
    return found
end
function sdk.getChatFrom(name, options)
    local found, limit = since(0, filter({ from = name, includeSelf = true })), options and options.limit or 50
    return table.move(found, math.max(1, #found - limit + 1), #found, 1, {})
end
-- The next message, or nil when time is up. `from` is part of a name, `matching` a pattern for the text.
function sdk.waitForChat(options)
    options = options or {}
    local start, wanted = newest(), filter(options)
    return til(options.timeout or 30000, function() return since(start, wanted)[1] end)
end

-- Splits a text into pieces that fit, between words if there are any.
local function pieces(text, most)
    local list, piece = {}, ""
    for word in text:gmatch("%S+") do
        if #piece + #word + 1 > most and piece ~= "" then list[#list + 1] = piece piece = "" end
        while #word > most do list[#list + 1] = word:sub(1, most) word = word:sub(most + 1) end
        piece = piece == "" and word or piece .. " " .. word
    end
    if piece ~= "" then list[#list + 1] = piece end
    return list
end
local function spoken(text, options, send)
    local results = {}
    for i, piece in ipairs(pieces(text, math.max(1, math.min(options and options.maxLen or native.longest(), native.longest())))) do
        if i > 1 then sdk.waitForTicks(options and options.delayTicks or 1) end
        results[i] = send(piece)
    end
    return results
end
-- Texts of any length, in pieces with a tick between them. Returns the results of all.
function sdk.say(text, options) return spoken(text, options, sdk.sendSay) end
function sdk.dm(name, text, options) return spoken(text, options, function(piece) return sdk.sendPrivateMessage(name, piece) end) end

---------------------------------------------------------------------------------------- Dialogues

-- "Click here to continue" counts as an option too, so a question has at least two.
local function asks() return #native.dialog().options > 1 end

-- Reads away what wants to be read, such as that a level was gained. Leaves choices, and all else.
function bot.dismissBlockingUI()
    for _ = 1, 10 do
        if not native.isTalking() or asks() then return end
        -- What is no dialogue one can go on with is closed.
        if not native.dialog().isWaiting and not sdk.sendClickDialog(0).success then native.close() end
        wait()
    end
end
function bot.waitForDialogClose(timeout)
    if not til(timeout, function() return not native.isTalking() end) then error("waited too long for the dialogue to close", 3) end
end
-- Goes through a dialogue: 0 to continue, or an option by number or text. Waits for each page. Without
-- choices it continues until there is nothing more to read.
function bot.navigateDialog(choices)
    local function page() return native.isTalking() and not native.dialog().isWaiting end
    if not choices then
        while til(3 * TICK, page) and not asks() do
            sdk.sendClickDialog(0)
            wait()
        end
        if native.isTalking() then return sent(false, "It wants an answer", "needs_choice") end
        return sent(true, "The dialogue is over")
    end
    for _, choice in ipairs(choices) do
        if not til(10 * TICK, page) then return sent(false, "The dialogue is over", "no_dialog") end
        local result
        if type(choice) == "number" then result = sdk.sendClickDialog(choice)
        else
            -- What is said before the question is skipped.
            for _ = 1, 20 do
                result = sdk.clickDialogByText(choice)
                if result.success or asks() or not sdk.sendClickDialog(0).success then break end
                wait()
                til(3 * TICK, page)
            end
        end
        if not result.success then return result end
        wait()
    end
    return sent(true, "Answered")
end
function sdk.getRecentDialogs()
    local list = {}
    local function note()
        local id = native.chatModal()
        if not id then return end
        local text = native.dialog().text
        if text == "" or list[#list] and list[#list].interfaceId == id and table.concat(list[#list].text, "\n") == text then return end
        local lines = {}
        for line in text:gmatch("[^\n]+") do lines[#lines + 1] = line end
        list[#list + 1] = { text = lines, tick = sdk.getTick(), interfaceId = id }
        if #list > 20 then table.remove(list, 1) end
    end
    note()
    -- Its text comes after it opens. Only kept from the first time someone asks.
    on("interfaces", function() wait() note() end)
    sdk.getRecentDialogs = function() return list end
    return list
end

--------------------------------------------------------------------------------------- Interfaces

function sdk.getInterface()
    local id, options = native.modal(), {}
    local flat = id and { native.buttons(id) } or {}
    for i = 1, #flat, 2 do options[#options + 1] = { index = #options + 1, componentId = flat[i], text = flat[i + 1] } end
    return { isOpen = id ~= nil, interfaceId = id or -1, options = options }
end
-- One of the options of what is open: as found there, or by its text if only one has that.
function sdk.clickInterfaceOption(it)
    if type(it) == "table" and it.componentId then return sdk.sendClickComponent(it.componentId) end
    local found
    for _, option in ipairs(sdk.getInterface().options) do
        if matches(it, option.text) then
            if found then return sent(false, "Several options are like that", "ambiguous") end
            found = option
        end
    end
    return found and sdk.sendClickComponent(found.componentId) or sent(false, "No such option", "no_match")
end
-- By its place from 0, as in rs-sdk.
function sdk.sendClickInterfaceOption(place)
    local option = sdk.getInterface().options[place + 1]
    return option and sdk.sendClickComponent(option.componentId) or sent(false, "No such option", "no_match")
end
function bot.closeInterface(timeout)
    if not native.modal() and not native.isTalking() then return sent(true, "Nothing is open") end
    native.close()
    return sent(til(timeout or 5000, function() return not native.modal() and not native.isTalking() end), "Closed", "timeout")
end

------------------------------------------------------------------------------------------- Doors

function sdk.isDoorTemporarilyBlocked(level, x, z) return level == sdk.getPlayer().level and native.avoided(x, z, sdk.getTick()) end
-- Makes walkTo and findPath look for another way for a while, 30 seconds if not told.
function sdk.blockDoorTemporarily(level, x, z, time)
    if level ~= sdk.getPlayer().level then return false end
    native.avoid(x, z, sdk.getTick() + math.ceil((time or 30000) / TICK))
    return true
end

------------------------------------------------------------------------------------------- Looking

local function near(all)
    return function(radius)
        local found = {}
        for _, it in ipairs(all()) do if it.distance <= (radius or 15) then found[#found + 1] = it end end
        return found
    end
end
sdk.scanNearbyLocs, sdk.scanGroundItems = near(sdk.getNearbyLocs), near(sdk.getGroundItems)
local function nearest(find)
    return function(pattern, radius)
        local it = find(pattern)
        return it and it.distance <= (radius or 15) and it or nil
    end
end
sdk.scanFindNearbyLoc, sdk.scanFindGroundItem = nearest(sdk.findNearbyLoc), nearest(sdk.findGroundItem)

-- Has the screen drawn. Returns the file with the picture, or nil and why there is none.
function sdk.sendScreenshot(timeout)
    native.askPicture()
    local at = til(timeout or 10000, native.picture)
    if not at then return nil, "timeout" end
    local why = at:match("^error: (.*)")
    if why then return nil, why end
    return at
end

-- Calls a function with the state after every tick. Returns how to stop that.
function sdk.onStateUpdate(listener)
    local task = spawn(function() while true do wait() listener(sdk.getState()) end end)
    return task.cancel
end
function sdk.waitForStateChange() return sdk.waitForTicks(1) end
function sdk.waitForReady() return sdk.getState() end

-------------------------------------------------------------------------------------- Connection

-- A script runs in the client and only while it is in the game, so all of this holds at any time. It is
-- here for scripts from rs-sdk.
local function nothing() end
sdk.connect, sdk.disconnect, sdk.launchBrowser, sdk.waitForBotConnection, sdk.waitForConnection = nothing, nothing, nothing, nothing, nothing
local function yes() return true end
sdk.isConnected, sdk.isAuthenticated, sdk.isBotConnected = yes, yes, yes
function sdk.getConnectionState() return "connected" end
function sdk.getConnectionMode() return "control" end
function sdk.getReconnectAttempt() return 0 end
function sdk.onConnectionStateChange() return nothing end
function sdk.getStateReceivedAt() return sdk.getTick() * TICK end
function sdk.getStateAge() return 0 end
function sdk.checkBotStatus()
    local me = sdk.getPlayer()
    return { status = "active", inGame = true, stateAge = 0, controllers = { bots.name }, observers = {}, player = { name = me.name, worldX = me.x, worldZ = me.z } }
end
