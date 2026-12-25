-- Écrans réglés avec Last1 Panel : relit monitors.conf à chaque chargement, là où
-- nwg-displays (Windows + P) écrit aussi, le dernier réglage l'emporte toujours.
-- Last1 Panel remet ce fichier : changez plutôt monitors.conf.
local dir = @DOSSIER@

-- arguments d'une règle « monitor = … » et leur sorte en Lua
local kinds = {
    transform = "number", bitdepth = "number", vrr = "number", sdrbrightness = "number", sdrsaturation = "number",
    supports_wide_color = "number", supports_hdr = "number", sdr_min_luminance = "number", sdr_max_luminance = "number",
    min_luminance = "number", max_luminance = "number", max_avg_luminance = "number",
    cm = "text", sdr_eotf = "text", icc = "text", mirror = "text",
}

local function trim(s) return (s:gsub("^%s+", ""):gsub("%s+$", "")) end

local function lines(name)
    local all = {}
    local file = io.open(dir .. name, "r")
    if file then
        for line in file:lines() do all[#all + 1] = line end
        file:close()
    end
    return all
end

local rules = {}
local function add(rule)
    for i, other in ipairs(rules) do
        if other.output == rule.output then table.remove(rules, i) break end
    end
    rules[#rules + 1] = rule
end

-- `mine` : règles d'un fichier réglé à la main ou dans une fenêtre (un écran qui y
-- est allumé l'est, même éteint plus haut)
local function read(all, mine)
    for _, raw in ipairs(all) do
        local value = trim((raw:gsub("#.*$", ""))):match("^monitor%s*=%s*(.*)$")
        local args = {}
        for arg in ((value or "") .. ","):gmatch("([^,]*),") do args[#args + 1] = trim(arg) end
        if value and (args[2] == "disable" or args[2] == "disabled") then
            add({ output = args[1], disabled = true })
        elseif value and #args >= 4 and args[2] ~= "addreserved" and args[2] ~= "transform" then
            local rule = { output = args[1], mode = args[2], position = args[3], scale = args[4] }
            if mine then rule.disabled = false end
            for i = 5, #args - 1, 2 do
                local kind = kinds[args[i]]
                if kind == "number" then rule[args[i]] = tonumber(args[i + 1])
                elseif kind == "text" then rule[args[i]] = args[i + 1] end
            end
            add(rule)
        end
    end
end

local conf = lines("monitors.conf")
read(conf, trim(conf[1] or "") ~= "# gtl:auto")

-- réglage à l'essai : ne compte que le temps d'y répondre
local try = lines("last1-panel-essai.txt")
if os.time() < (tonumber((try[1] or ""):match("(%d+)")) or 0) then read(try, true) end

local function rule_of(name)
    local any
    for _, rule in ipairs(rules) do
        if rule.output == name then return rule end
        if rule.output == "" then any = rule end
    end
    -- jamais réglé : la règle de tous les écrans, à son nom
    local rule = { output = name, mode = "preferred", position = "auto", scale = "auto" }
    for key, value in pairs(any or {}) do
        if key ~= "output" then rule[key] = value end
    end
    rules[#rules + 1] = rule
    return rule
end

for _, line in ipairs(lines("last1-panel-couleurs.txt")) do
    local name, icc = line:match("^([^#=][^=]-)%s*=%s*(.-)%s*$")
    if name then rule_of(name).icc = icc end
end

-- Écran coupé ici, et l'autre débranché, en panne ou sur une nouvelle carte (les
-- noms changent) : plus aucune image. Ceux qui restent branchés sont rallumés.
local function blind()
    local off = {}
    for _, rule in ipairs(rules) do if rule.disabled then off[rule.output] = true end end
    if next(off) == nil then return false end
    local sys = os.getenv("LAST1_PANEL_SYS") or "/sys"
    local answer = io.popen("grep -lx connected '" .. sys .. "'/class/drm/card*-*/status 2>/dev/null")
    if not answer then return false end
    local some, all = false, true
    for path in answer:lines() do
        some, all = true, all and off[path:match("/card%d+%-([^/]+)/status$") or ""] == true
    end
    answer:close()
    return some and all
end

if blind() then
    for _, rule in ipairs(rules) do
        if rule.disabled then
            rule.disabled = false
            rule.mode, rule.position, rule.scale = rule.mode or "preferred", rule.position or "auto", rule.scale or "auto"
        end
    end
end

for _, rule in ipairs(rules) do
    -- un profil ferait perdre le HDR ; effacé, il ferait une erreur à l'écran
    local file = rule.icc and rule.cm ~= "hdr" and rule.cm ~= "hdredid" and io.open(rule.icc, "r")
    if file then file:close() else rule.icc = nil end
    hl.monitor(rule)
end
