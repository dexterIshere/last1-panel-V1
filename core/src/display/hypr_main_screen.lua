-- Écran principal choisi dans Last1 Panel : les jeux s'y ouvrent, et la session
-- commence dessus (bureau 1, souris, première fenêtre). Hyprland n'en a pas.
-- Vos propres règles passent avant : une fenêtre de jeu rangée par vous, un bureau
-- donné à un écran, `cursor.default_monitor`. Last1 Panel remet ce fichier.
local dir, program = @DOSSIER@, @PROGRAMME@

local function read(path, size)
    local file = io.open(path, "r")
    if not file then return "" end
    local all = file:read(size or "a")
    file:close()
    return all or ""
end
local function text(name) return read(dir .. name) end

-- Last1 Panel is gone: so is this file
local installed = io.open(program, "r")
if not installed then return end
installed:close()

local connector, description
for line in text("last1-panel-ecran-principal.txt"):gmatch("[^\n]+") do
    if line:sub(1, 1) ~= "#" and not connector then connector, description = line:match("^(%S+) =%s*(.-)%s*$") end
end
if not connector then return end

-- What the player wrote, comments stripped, plus the files they `require`: their
-- rules that put a window on a screen or a workspace (and what they target), and
-- whether they pick where the session starts themselves.
local theirs, own_start
local function learn()
    local lua, files, known = "", { "hyprland.lua", "last1-panel-perso.lua" }, {}
    local function add(module)
        if known[module] or module:find("last1-panel", 1, true) then return end
        known[module] = true
        module = module:gsub("^~/", (os.getenv("HOME") or "~") .. "/")
        local path = module:find("^%.?%.?/") and module or module:gsub("%.", "/")
        for _, ending in ipairs({ "", ".lua", "/init.lua" }) do files[#files + 1] = path .. ending end
    end
    for module in pairs(package.loaded) do add(tostring(module)) end
    for _, file in ipairs(files) do
        local its = read(file:sub(1, 1) == "/" and file or dir .. file):gsub("%-%-[^\n]*", "")
        lua = lua .. "\n" .. its
        for module in its:gmatch("%f[%w_]require[%s,(]*[\"']([^\"'\n]+)[\"']") do add(module) end
    end
    local conf = "\n" .. text("monitors.conf") .. "\n" .. text("workspaces.conf")
    own_start = lua:find("workspace_rule", 1, true) or lua:find("default_monitor", 1, true) or conf:find("\n%s*workspace%s*=")

    theirs = {}
    for rule in lua:gmatch("window_rule%s*(%b())") do
        local target = rule:match("%f[%w_]match%s*=%s*(%b{})") or ""
        local from, to = rule:find(target, 1, true)
        local what = target == "" and rule or rule:sub(1, from - 1) .. rule:sub(to + 1)
        if what:find("%f[%w_]monitor%s*=") or what:find("%f[%w_]workspace%s*=") then theirs[#theirs + 1] = target end
    end
end

-- can this pattern match the whole name? When in doubt, yes
local any, digits = "\1", "\2"
local function may(shape, name)
    shape = shape:gsub("%(%?i%)", ""):gsub("%(%?i?:", "(")
    if shape:find("^negative:") or shape:find("(?", 1, true) or shape:find("%)[%?%*%+{]") then return true end
    -- "steam_app_[0-9]+" doesn't hit "steam_app_default"
    shape = shape:gsub("\\+d", digits):gsub("%[0%-9%]", digits):gsub("%[%[:digit:%]%]", digits)
    shape = shape:gsub(digits .. "[%?%*%+]", digits):gsub(digits .. "%b{}", digits)
    shape = shape:gsub("\\+.", any):gsub("%[:%a+:%]", ""):gsub("%[.-%]", any)
    shape = shape:gsub(".%b{}", any):gsub(".[%?%*]", any):gsub("%+", any):gsub("%.", any):gsub("[%^%$]", "")
    shape = shape:match("^%((.*)%)$") or shape
    -- "a(b|c)": each piece anywhere
    local loose = shape:find("[%(%)]") and any or ""
    for choice in (shape:gsub("[%(%)]", any) .. "|"):gmatch("([^|]*)|") do
        -- never two "anything" in a row: Lua would try every way to split a long
        -- title, and the desktop would freeze
        local exact = (loose .. choice:lower() .. loose):gsub(any .. "+", any)
        exact = exact:gsub("%p", "%%%0"):gsub(any, ".*"):gsub(digits, "%%d*")
        if name:lower():find("^" .. exact .. "$") then return true end
    end
    return false
end

-- can one of their rules move this window?
local function placed_by_player(window)
    for _, target in ipairs(theirs) do
        local can = true
        for key, name in pairs({
            class = window.class, initial_class = window.initial_class or window.class,
            title = window.title, initial_title = window.initial_title or window.title,
        }) do
            local value = target:match("%f[%w_]" .. key .. "%s*=%s*(.*)") or ""
            local shape = value:match('^"(.-)"') or value:match("^'(.-)'") or value:match("^%[%[(.-)%]%]")
            can = can and (not shape or may(shape, name))
        end
        if can then return true end
    end
    return false
end

-- same screen on any port, otherwise the one on its port
local function main()
    local same, there
    for _, screen in ipairs(hl.get_monitors()) do
        if screen.name == connector then there = screen end
        if description ~= "" and screen.description == description and (not same or screen.name == connector) then
            same = screen
        end
    end
    return same or there
end

-- Which game this window belongs to, same as last1-panel-cli (game_of,
-- core/src/games/screen.rs): by its name, or because Steam launched it. Never a
-- launcher, even when Proton gives its window the game's name, and never a system
-- program (a browser opened by a game).
local shapes = { "%.exe$", "^gamescope$", "^osu!$", "^org%.vinegarhq%.sober$", "^minecraft%*?$", "^minecraft%*? [0-9]" }
local launchers = {
    ["battle.net"] = true, eadesktop = true, galaxyclient = true, heroic = true, hyp = true, itch = true, lutris = true,
    origin = true, riotclientservices = true, riotclientux = true, socialclubhelper = true, steam = true,
    steamwebhelper = true, ubisoftconnect = true, upc = true, uplaywebcore = true, wgc = true,
}
local function launcher(name) return launchers[name] or name:find("launcher", 1, true) ~= nil end
local function windows_program(pid)
    local left = 3
    for argument in read("/proc/" .. pid .. "/cmdline"):lower():gmatch("[^\0]+") do
        local name = argument:match("([^/\\]*)%.exe$")
        if name then return name end
        left = left - 1
        if left == 0 then break end
    end
    return ""
end
local function from_steam(pid)
    -- its program: the first file listed (a browser reserves memory before it)
    local program_file = read("/proc/" .. pid .. "/maps", 65536):match("%s(/[^\n]*)") or ""
    for _, system in ipairs({ "/usr/", "/opt/", "/app/", "/snap/" }) do
        if program_file:sub(1, #system) == system then return false end
    end
    for _ = 1, 64 do
        local app = read("/proc/" .. pid .. "/cmdline"):match("\0SteamLaunch\0AppId=([1-9][^\0]*)")
        if app then return "appid=" .. app end
        pid = tonumber(read("/proc/" .. pid .. "/status"):match("\nPPid:%s*(%d+)")) or 0
        if pid <= 1 then break end
    end
    return false
end
local function game(window)
    local class, pid = (window.class or ""):lower(), math.tointeger(window.pid) or 0
    local app = class:match("^steam_app_(.*)")
    if app then
        local name = windows_program(pid)
        if launcher(name) then return false end
        -- a game added to Steam or launched without it: its launcher and other games
        -- can carry the same number
        return app:find("^[1-9]%d*$") and #app < 8 and class or class .. " " .. name
    end
    if launcher(class:match("^(.*)%.exe$") or class) then return false end
    for _, shape in ipairs(shapes) do if class:find(shape) then return class end end
    return from_steam(pid)
end

-- the session starts on the main screen as soon as it shows up (a slow screen can
-- come after the others), never once the player is using it
local since, begun
local function begin(screen)
    if own_start or begun == screen.name or not since or os.time() - since > 10 then return end
    begun = screen.name
    local first = hl.get_workspace("1")
    if first and first.monitor and first.monitor.name ~= screen.name then
        hl.dispatch(hl.dsp.workspace.swap_monitors({ monitor1 = first.monitor.name, monitor2 = screen.name }))
    end
    hl.dispatch(hl.dsp.focus({ monitor = screen.name }))
end

-- The player doesn't sort anything themselves: games we know by name open in the
-- right spot right away. A game they moved elsewhere keeps its other windows there.
local rule, on
local function lead(screen, elsewhere)
    if #theirs > 0 then return end
    if on ~= screen.name then
        on = screen.name
        local named = [[^(steam_app_[1-9][0-9]{0,6}|gamescope|osu!|org\.vinegarhq\.Sober|[Mm]inecraft\*?( [0-9].*)?)$]]
        rule = hl.window_rule({ name = "last1-panel-ecran-principal", match = { class = named }, monitor = on })
    end
    if elsewhere == rule:is_enabled() then rule:set_enabled(not elsewhere) end
end

-- windows already seen, and which game they belong to
local seen
local function look()
    if not theirs then learn() end
    local screen = main()
    if screen then begin(screen) end
    local now, new, elsewhere = {}, {}, {}
    for _, window in ipairs(hl.get_windows()) do
        local id = window.stable_id
        local known = seen and seen[id]
        if known == nil then now[id] = game(window) else now[id] = known end
        -- on load, windows are already where the player wants them
        if now[id] and seen and known == nil then
            new[#new + 1] = window
        elseif now[id] and screen and window.monitor and window.monitor.name ~= screen.name then
            elsewhere[now[id]] = true
        end
    end
    seen = now
    if not screen then
        if on then rule:set_enabled(false) end
        on = nil
        return
    end
    for _, window in ipairs(new) do
        local its = elsewhere[now[window.stable_id]]
        if not its and window.monitor and window.monitor.name ~= screen.name and not placed_by_player(window) then
            hl.dispatch(hl.dsp.window.move({ monitor = screen.name, window = window, follow = true }))
        end
    end
    lead(screen, next(elsewhere) ~= nil)
end

-- Right after the event, never during it: Hyprland still sends some while closing,
-- and reading its windows then would crash it. On load too: whatever the player
-- loads after this file counts just as much.
local asked = false
local function soon()
    if asked then return end
    asked = true
    hl.timer(function() asked = false look() end, { timeout = 1, type = "oneshot" })
end

soon()
hl.on("hyprland.start", function() since = os.time() soon() end)
for _, event in ipairs({
    "monitor.added", "monitor.removed", "window.open", "window.destroy", "window.move_to_workspace", "workspace.move_to_monitor",
}) do
    hl.on(event, soon)
end
