-- Écran principal choisi dans Last1 Panel : les jeux s'y ouvrent, et la session
-- commence dessus (bureau 1, souris, première fenêtre). Hyprland n'en a pas.
-- Vos propres règles passent avant : une fenêtre placée par vous, un bureau donné à
-- un écran, `cursor.default_monitor`. Last1 Panel remet ce fichier.
local dir = @DOSSIER@

local function text(name)
    local file = io.open(dir .. name, "r")
    if not file then return "" end
    local all = file:read("a")
    file:close()
    return all
end

local connector, description
for line in text("last1-panel-ecran-principal.txt"):gmatch("[^\n]+") do
    if line:sub(1, 1) ~= "#" and not connector then connector, description = line:match("^(%S+) =%s*(.-)%s*$") end
end
if not connector then return end

-- ce que le joueur a écrit, sans les commentaires
local lua = (text("hyprland.lua") .. "\n" .. text("last1-panel-perso.lua")):gsub("%-%-[^\n]*", "")
local conf = "\n" .. text("monitors.conf") .. "\n" .. text("workspaces.conf")
local own_place = false
for rule in lua:gmatch("window_rule%s*(%b())") do own_place = own_place or rule:find("%f[%w_]monitor%s*=") ~= nil end
local own_start = lua:find("workspace_rule", 1, true) or lua:find("default_monitor", 1, true) or conf:find("\n%s*workspace%s*=")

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

local shapes = { "^steam_app_", "%.exe$", "^gamescope$", "^osu!$", "^Minecraft%*?$", "^Minecraft%*? [0-9]" }
local function game(class)
    for _, shape in ipairs(shapes) do if class:match(shape) then return true end end
    return false
end
local games = [[^(steam_app_.*|.*\.exe|gamescope|osu!|Minecraft\*?( [0-9].*)?)$]]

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

local rule, on
local function place(screen)
    if on ~= screen.name then
        on = screen.name
        rule = hl.window_rule({ name = "last1-panel-ecran-principal", match = { class = games }, monitor = on })
    end
    -- un jeu que le joueur a mis ailleurs y garde aussi ses autres fenêtres
    local wanted = true
    for _, window in ipairs(hl.get_windows()) do
        if window.monitor and game(window.class or "") and window.monitor.name ~= on then wanted = false end
    end
    if wanted ~= rule:is_enabled() then rule:set_enabled(wanted) end
end

local function look()
    local screen = main()
    if screen then
        begin(screen)
        if not own_place then place(screen) end
    elseif rule then
        rule:set_enabled(false)
        on = nil
    end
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
