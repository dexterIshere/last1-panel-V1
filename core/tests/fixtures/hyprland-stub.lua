-- Hyprland 0.57 vu par last1-panel-ecran-principal.lua, dit ce qu'on lui demande.
-- `proc` : dossier lu à la place de /proc ; `installed` : Last1 Panel est là
windows, installed = {}, true
local open, stub = io.open, debug.getinfo(1, "S").source:sub(2)
function io.open(path, how)
    if path:find("last1%-panel%-cli$") then return installed and open(stub, how) or nil end
    return open((path:gsub("^/proc", proc or "/nonexistent")), how)
end
local handlers, timers = {}, {}
local rule = { on = true }
function rule:is_enabled() return self.on end
function rule:set_enabled(on) self.on = on print("rule " .. tostring(on)) end
hl = {
    dsp = {
        focus = function(to) return "focus " .. to.monitor end,
        window = { move = function(what)
            assert(what.follow and what.window.monitor.name ~= what.monitor)
            for _, screen in ipairs(screens) do if screen.name == what.monitor then what.window.monitor = screen end end
            return "move " .. what.window.class .. " to " .. what.monitor
        end },
        workspace = { swap_monitors = function(both) return "swap " .. both.monitor1 .. " " .. both.monitor2 end },
    },
    dispatch = function(what) print(what) end,
    get_monitors = function() return screens end,
    get_windows = function() return windows end,
    get_workspace = function(name) return name == "1" and { monitor = screens[1] } or nil end,
    window_rule = function(asked)
        assert(asked.name and asked.match.class:find("steam_app_", 1, true) and not asked.match.class:find("exe", 1, true))
        rule.on = true
        print("rule to " .. asked.monitor .. " true")
        return rule
    end,
    on = function(event, handler)
        handlers[event] = handlers[event] or {}
        table.insert(handlers[event], handler)
    end,
    timer = function(what, options)
        assert(options.timeout > 0 and options.type == "oneshot")
        table.insert(timers, what)
    end,
}
-- une fenêtre s'ouvre, comme Hyprland la donne
local opened = 0
function window(class, pid, screen, title)
    opened = opened + 1
    return {
        class = class, initial_class = class, title = title or class, initial_title = title or class,
        pid = pid or 900, monitor = screens[screen or 1], stable_id = "w" .. opened,
    }
end
function open_window(...)
    windows[#windows + 1] = window(...)
    fire("window.open")
    run()
end
function fire(event) for _, handler in ipairs(handlers[event] or {}) do handler() end end
function run()
    local due = timers
    timers = {}
    for _, what in ipairs(due) do what() end
end
