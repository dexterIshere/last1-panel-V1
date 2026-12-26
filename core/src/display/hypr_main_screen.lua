-- Écran principal choisi dans Last1 Panel : les jeux s'y ouvrent, et la session
-- commence dessus (bureau 1, souris, première fenêtre). Hyprland n'en a pas.
-- Vos propres règles passent avant : une fenêtre de jeu rangée par vous, un bureau
-- donné à un écran, `cursor.default_monitor`. Last1 Panel remet ce fichier.
local dir, program = @DOSSIER@, @PROGRAMME@

local function read(path)
    local file = io.open(path, "r")
    if not file then return "" end
    local all = file:read("a")
    file:close()
    return all or ""
end
local function text(name) return read(dir .. name) end

-- Last1 Panel n'est plus là : ce fichier non plus
local installed = io.open(program, "r")
if not installed then return end
installed:close()

local connector, description
for line in text("last1-panel-ecran-principal.txt"):gmatch("[^\n]+") do
    if line:sub(1, 1) ~= "#" and not connector then connector, description = line:match("^(%S+) =%s*(.-)%s*$") end
end
if not connector then return end

-- ce que le joueur a écrit, sans les commentaires
local lua = (text("hyprland.lua") .. "\n" .. text("last1-panel-perso.lua")):gsub("%-%-[^\n]*", "")
local conf = "\n" .. text("monitors.conf") .. "\n" .. text("workspaces.conf")
local own_start = lua:find("workspace_rule", 1, true) or lua:find("default_monitor", 1, true) or conf:find("\n%s*workspace%s*=")

-- ses règles qui rangent une fenêtre sur un écran ou un bureau : ce qu'elles visent
local theirs = {}
for rule in lua:gmatch("window_rule%s*(%b())") do
    local target = rule:match("%f[%w_]match%s*=%s*(%b{})") or ""
    local from, to = rule:find(target, 1, true)
    local what = target == "" and rule or rule:sub(1, from - 1) .. rule:sub(to + 1)
    if what:find("%f[%w_]monitor%s*=") or what:find("%f[%w_]workspace%s*=") then theirs[#theirs + 1] = target end
end

-- cette expression peut-elle désigner ce nom, en entier ? Dans le doute, oui
local any, dot = "\1", "\2"
local function may(shape, name)
    shape = shape:gsub("%(%?i%)", ""):gsub("%(%?i?:", "(")
    if shape:find("^negative:") or shape:find("(?", 1, true) or shape:find("%)[%?%*%+{]") then return true end
    shape = shape:gsub("\\+%.", dot):gsub("\\+%a", any):gsub("\\+", ""):gsub("%[.-%]", any)
    shape = shape:gsub(".%b{}", any):gsub(".[%?%*]", any):gsub("%+", any):gsub("%.", any):gsub("[%^%$]", "")
    shape = shape:match("^%((.*)%)$") or shape
    -- « a(b|c) » : chaque morceau n'importe où
    local loose = shape:find("[%(%)]") and any or ""
    for choice in (shape:gsub("[%(%)]", any) .. "|"):gmatch("([^|]*)|") do
        local exact = choice:lower():gsub("%p", "%%%0"):gsub(any, ".*"):gsub(dot, "%%.")
        if name:lower():find("^" .. loose:gsub(any, ".*") .. exact .. loose:gsub(any, ".*") .. "$") then return true end
    end
    return false
end

-- une de ses règles peut-elle ranger cette fenêtre ?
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

-- le même écran sur n'importe quelle prise, sinon celui de sa prise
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

-- Un jeu, comme pour last1-panel-cli (core/src/games/screen.rs) : à son nom, ou parce
-- que Steam l'a lancé. Jamais un lanceur, ni un programme du système (navigateur
-- ouvert par un jeu).
local shapes = { "^steam_app_", "^gamescope$", "^osu!$", "^minecraft%*?$", "^minecraft%*? [0-9]" }
local launchers = {
    ["battle.net"] = true, eadesktop = true, galaxyclient = true, riotclientservices = true, riotclientux = true,
    steam = true, steamwebhelper = true, ubisoftconnect = true, upc = true, uplaywebcore = true,
}
local function from_steam(pid)
    local program_file = read("/proc/" .. pid .. "/maps"):match("^[^\n]-%s(/[^\n]*)") or ""
    for _, system in ipairs({ "/usr/", "/opt/", "/app/", "/snap/" }) do
        if program_file:sub(1, #system) == system then return false end
    end
    for _ = 1, 64 do
        if read("/proc/" .. pid .. "/cmdline"):find("%cSteamLaunch%cAppId=[1-9]") then return true end
        pid = tonumber(read("/proc/" .. pid .. "/status"):match("\nPPid:%s*(%d+)")) or 0
        if pid <= 1 then break end
    end
    return false
end
local function game(window)
    local class = (window.class or ""):lower()
    for _, shape in ipairs(shapes) do if class:match(shape) then return true end end
    local windows = class:match("^(.*)%.exe$")
    if launchers[windows or ""] or class:find("launcher", 1, true) then return false end
    return windows ~= nil or from_steam(math.tointeger(window.pid) or 0)
end

-- la session commence sur l'écran principal, dès qu'il est là (un écran lent peut
-- arriver après les autres), jamais une fois que le joueur s'en sert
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

-- Le joueur ne range rien lui-même : les jeux reconnus à leur nom s'ouvrent tout de
-- suite au bon endroit. Un jeu qu'il a mis ailleurs y garde ses autres fenêtres.
local rule, on
local function lead(screen, elsewhere)
    if #theirs > 0 then return end
    if on ~= screen.name then
        on = screen.name
        local named = [[^(steam_app_.*|gamescope|osu!|[Mm]inecraft\*?( [0-9].*)?)$]]
        rule = hl.window_rule({ name = "last1-panel-ecran-principal", match = { class = named }, monitor = on })
    end
    if elsewhere == rule:is_enabled() then rule:set_enabled(not elsewhere) end
end

-- les fenêtres déjà vues, et si ce sont des jeux
local seen
local function look()
    local screen = main()
    if screen then begin(screen) end
    local now, new, elsewhere = {}, {}, false
    for _, window in ipairs(hl.get_windows()) do
        local id = window.stable_id
        local known = seen and seen[id]
        if known == nil then now[id] = game(window) else now[id] = known end
        -- au chargement, les fenêtres sont déjà là où le joueur les veut
        if now[id] and seen and known == nil then
            new[#new + 1] = window
        elseif now[id] and screen and window.monitor and window.monitor.name ~= screen.name then
            elsewhere = true
        end
    end
    seen = now
    if not screen then
        if on then rule:set_enabled(false) end
        on = nil
        return
    end
    for _, window in ipairs(new) do
        if not elsewhere and window.monitor and window.monitor.name ~= screen.name and not placed_by_player(window) then
            hl.dispatch(hl.dsp.window.move({ monitor = screen.name, window = window, follow = true }))
        end
    end
    lead(screen, elsewhere)
end

-- Juste après l'événement, jamais pendant : Hyprland en envoie encore en se fermant,
-- et lire ses fenêtres à ce moment-là le ferait planter.
local asked = false
local function soon()
    if asked then return end
    asked = true
    hl.timer(function() asked = false look() end, { timeout = 1, type = "oneshot" })
end

look()
hl.on("hyprland.start", function() since = os.time() soon() end)
for _, event in ipairs({
    "monitor.added", "monitor.removed", "window.open", "window.destroy", "window.move_to_workspace", "workspace.move_to_monitor",
}) do
    hl.on(event, soon)
end
