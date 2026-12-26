-- Hyprland 0.57 vu par last1-panel-ecran-principal.lua, dit ce qu'on lui demande
windows = {}
local handlers, timers = {}, {}
local rule = { on = true }
function rule:is_enabled() return self.on end
function rule:set_enabled(on) self.on = on print("rule " .. tostring(on)) end
hl = {
    dsp = {
        focus = function(to) return "focus " .. to.monitor end,
        workspace = { swap_monitors = function(both) return "swap " .. both.monitor1 .. " " .. both.monitor2 end },
    },
    dispatch = function(what) print(what) end,
    get_monitors = function() return screens end,
    get_windows = function() return windows end,
    get_workspace = function(name) return name == "1" and { monitor = screens[1] } or nil end,
    window_rule = function(asked)
        assert(asked.name and asked.match.class:find("steam_app_", 1, true))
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
function fire(event) for _, handler in ipairs(handlers[event] or {}) do handler() end end
function run()
    local due = timers
    timers = {}
    for _, what in ipairs(due) do what() end
end
