-- go-to-linux "Signal" desktop, for Hyprland 0.57 and up.
-- go-to-linux settings (shortcuts, bar, keyboard, screens) load first and get
-- updated with it. Add yours below, they win.
-- This file is yours, it never gets replaced.
local ok, err = pcall(dofile, "/usr/local/share/gtl/desktop/hypr/signal.lua")
if not ok then print("go-to-linux : " .. tostring(err)) end
