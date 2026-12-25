# Last1 Panel: design choices

Goal: give players coming from Windows the settings they had in the NVIDIA
Control Panel (or AMD Adrenalin), on go-to-linux's two desktops: Hyprland
("Signal", the default) and KDE Plasma, both on Wayland.

## Principles

1. **Don't reinvent.** Every setting goes through an existing, maintained tool
   that Last1 Panel drives (CLI, socket, config file). I only write what's
   missing: the UI, translating Windows settings, and gluing the tools together.
2. **Windows values.** Brightness and contrast at 50%, gamma at 1.00, vibrance
   at 50%: same scales as the NVIDIA panel, so people find their numbers again.
3. **When in doubt, break nothing.** A new display mode has to be confirmed (it
   reverts otherwise), a game always launches even if our settings can't be
   read, and the original color profile comes back when you reset to defaults.
4. **Say what can't be done**: what's impossible on Wayland shows up as such,
   with the reason.

## Decisions

| Topic | Choice | Why |
|---|---|---|
| License | **GPL-3.0-or-later**, free | Free software from the Last1 suite, installed out of the box by go-to-linux. A modified version that gets redistributed stays free. |
| UI | **Tauri 2 + SvelteKit**, last1.fun's "Signal" look | Same as the go-to-linux app: same color tokens and components. |
| Core | **`core` crate without GTK or WebKit** | Testable anywhere. The game tool (`last1-panel-cli`) doesn't depend on it, so a game launches even if the window won't open. |
| Brightness, contrast, gamma | **Per-screen ICC profile with a calibration curve (VCGT)**, set through `kscreen-doctor` (Plasma) or the `monitor` rule (Hyprland) | Neither desktop has these settings, but both apply the VCGT of an ICC profile, on the GPU gamma table when they can. Same trick calibration tools use. |
| Curves | **Windows gamma ramp math** from the NVIDIA tools (WindowsDisplayAPI, `DisplayGammaRamp`, LGPL-3.0, rewritten): contrast clips or lifts black by at most 10% / 12.5%, brightness shifts by at most a fifth, then gamma as a power | Settings copied from the NVIDIA panel on Windows give the same picture. nvidia-settings' (X11) math is way stronger and crushed shadows: 72% contrast on blue alone turned the picture yellow. |
| ICC profile | **sRGB primaries, D65 white; TRC is a 2.2 power on Plasma, sRGB on Hyprland** (lcms2, VCGT as a 3 × 256 × 16-bit table) | Each compositor assumes its own transfer function for an SDR screen (KWin: 2.2; Hyprland with an ICC profile: sRGB), so the profile alone changes nothing and only our curve does. Hyprland only takes a table VCGT. |
| "All" and channels | **"All" and per-channel sliders are stored with the setting** (`all`, `own`), screen curves computed from them: any channel slider off its default overrides "All" for that channel | Like the NVIDIA panel: a guide sets "All" then blue, in any order, and no slider moves the others. "Follow “All”" resets a channel's sliders. |
| Applying colors | **Plasma: live**, on every slider move. **Hyprland: on "Apply"**, via `hyprctl keyword monitor` then `hyprctl dispatch forcerendererreload` | KWin applies a new profile right away. Hyprland only reloads the curve into the GPU gamma table by reapplying the whole monitor (`applyMonitorRule`), which can flicker, so not on every move. |
| Digital vibrance | **nvibrant** (NVIDIA, MIT), in the display hardware; **its binaries ship in our package** | Only tool that sets vibrance on Wayland (the driver's NVKMS interface), zero in-game cost. One binary per driver version (the ones its author publishes on PyPI, hash checked). Last1 Panel picks the newest one not above the installed driver, like nvibrant's Python launcher, but without Python or AUR. Lost on reboot, so reapplied at login. |
| Displays | **`kscreen-doctor`** (Plasma), **`hyprctl` + `monitors.conf`** (Hyprland) | The desktops' own tools. KWin keeps its settings, Hyprland rereads `monitors.conf`. |
| Mouse | **Pointer set by the desktop** (KWin: D-Bus properties of `org.kde.KWin.InputDevice`, kept by KWin; Hyprland: one `device` block per mouse in `~/.config/hypr/last1-panel-mouse.conf`, sourced from `hyprland.conf`, plus `hyprctl keyword device[…]` right away); **DPI and polling rate through libratbag** (`ratbagd`, system D-Bus, installed by a button: pkexec, pacman) | Accel (flat or adaptive libinput profile) and libinput speed apply to every mouse, touchpads excluded. Stored in our settings, reapplied at login and on every mouse plug (`input` event from `udevadm monitor`, which the service already reads). DPI steps, default step and polling rate go into the mouse's own memory (Logitech G, SteelSeries, Roccat, ASUS ROG, Glorious…), like G HUB, so they hold on any PC. |
| Graphics card | **LACT service** (`lactd`, JSON socket) | Maintained, NVIDIA (NVML), AMD and Intel. Fan curves run in the service, and changes must be confirmed within 5 s or get rolled back. |
| PC's GPUs | **One description for any PC** (`core/src/system/gpu.rs`): each GPU is integrated (Intel on the CPU bus, AMD that KFD describes as CPU and GPU) or discrete. **The games GPU** (`choose_games`): discrete over integrated, then the one with the most screens, then NVIDIA, AMD, Intel, then the primary one. | Everything uses it: the launcher (games GPU vendor; if it doesn't draw the desktop the game gets sent to it: NVIDIA PRIME or `DRI_PRIME=pci-…`; MangoHud `pci_dev` with several GPUs), the diagnostic (checks on discrete GPUs only, each line named when there are several, games GPU driver), the UI (Reflex, G-SYNC/FreeSync, which card gets tuned). Tested for: single NVIDIA/AMD/Intel card, Intel or Ryzen laptops + NVIDIA or Radeon, MUX, two and three GPUs, Intel Arc, VM. |
| Per-game 3D settings | **Steam launch option `$(last1-panel-cli run) %command%`**, written by Last1 Panel (Steam closed); `last1-panel-cli fix wrap-games` puts it on every game for go-to-linux | Steam hands the option to `/bin/sh`: the tool answers its own name and `run`, and with Last1 Panel uninstalled or broken (update cut halfway, missing library) nothing answers, only `%command%` is left, so no game ever stops starting. The launcher reads our settings at launch and sets the Proton, DXVK, VKD3D-Proton, dxvk-nvapi, driver and MangoHud variables. CachyOS's `dlss-swapper` is used as is. Performance mode is held like `game-performance` (`powerprofilesctl launch`), but with a screen-idle lock only: a game never blocks PC shutdown. **Nothing in front of a game can stop it from starting**: each launch aid first starts `true` and is left out if it can't (no "performance" profile on older CPUs, tool half updated), and if getting the game ready crashes or takes over 10 s, it starts the way Steam asked (`core/tests/launch.rs`). |
| Per-game color profiles | **3D color LUT (.cube, 33³) applied by vkBasalt** (zlib, built from its release and shipped in our packages), under its own Vulkan layer name (`VK_LAYER_LAST1_color`, manifest `last1-panel-color.json`), only active when the launcher sets `LAST1_PANEL_COLOR=1` | Screen curves (VCGT) hit the whole desktop, and Windows can't do better without ReShade. vkBasalt colors each game frame before display: Proton (DXVK, VKD3D-Proton) and Vulkan games, 64-bit. The LUT (`core/src/color/lut.rs`) applies the profile's vibrance (saturation), then its curves, then the inverse of the screen's curves and vibrance, which the driver and compositor still apply on top: the game shows exactly its profile. Rebuilt at each launch in `~/.cache/last1-panel/color`. Compare key: Scroll Lock (Home, vkBasalt's default, is used by some games). |
| In-game performance | **Diagnostic** (`core/src/system/diagnostic.rs`, Performance page, `last1-panel-cli diagnostic`) **plus one button per fixable item** (`core/src/system/repair.rs`) | go-to-linux sets the system tweaks (performance mode, X3D, split locks, NTSync, shader cache, scheduler) at install. Elsewhere (Arch, AppImage), or if one's missing, the button sets the same thing, no command to type. Admin fixes go through a single pkexec script ("Fix everything": one password), in our own files: `/etc/modules-load.d/last1-panel-ntsync.conf`, `/etc/udev/rules.d/99-last1-panel-{ntsync,x3d}.rules`, `/etc/sysctl.d/99-last1-panel-split-lock.conf`, `/etc/tmpfiles.d/last1-panel-performance.conf` (without power-profiles-daemon, never on a laptop), `/etc/environment` lines. CPU power limits (RAPL) are handed to the player's account (`/etc/tmpfiles.d/last1-panel-power-limit.conf`): the session service raises the long-term limit to the short-term one while gaming on AC, and puts it back after (`core/src/system/power_limit.rs`). Razer Blade laptops: EC opened to the player's account (`/etc/udev/rules.d/70-last1-panel-razer.rules`, hidraw of the models razer-laptop-control knows); while gaming on AC, the service switches it to Gaming mode with fans maxed, like Synapse on Windows, and restores the previous mode after (`core/src/system/razer.rs`, openrazer's HID feature reports). Panel Self Refresh off for a laptop screen on an Intel or AMD iGPU (`/etc/modprobe.d/99-last1-panel-psr.conf`, initramfs rebuilt: fixes a fine grid or a frozen picture when nothing moves, and lag on wake). zram like CachyOS (`zram-generator`, `/etc/systemd/zram-generator.conf` if missing, `/etc/sysctl.d/99-last1-panel-zram.conf`). `scx_loader`/`scx` turned off. Swap is read from `/proc/swaps`: zram (in RAM) is never a problem, disk swap is just a tip. "Restart the PC": `systemctl reboot` (logind), after confirming. The game launcher adds nothing by default. |
| Steam shader compiling | **Banner with a progress bar on every page** (`ShaderBanner.svelte`, `core/src/games/shaders.rs`) and service notifications (start after 30 s, then done or interrupted) | Progress is read the way Steam reads it: Fossilize's shared control block (`/proc/<pid>/fd/<--shmem-fd>` of the master `fossilize_replay`, same layout checks, same math as `compute_condensed_progress`); the game comes from `shadercache/<appid>`. Time left: speed over the last two minutes. Steam only gives compiling a few cores, so the service gives it all of them (`unShaderBackgroundProcessingThreads` in `steam_dev.cfg`, read when Steam starts; it stops compiling when a game launches). If Steam was already running, the banner offers "Speed up" (Steam closed and reopened, never mid-game). |
| Game clips | **gpu-screen-recorder** (GPL-3.0, installed from the Clips page), started by the session service for each game: last minute kept in memory (`-r 60`, screen capture without a prompt, PC audio, GPU encoder), of the screen the game is on when there are several (`core/src/games/screen.rs` asks Hyprland or KWin, `core/src/clip_recorder.rs` moves the recorder, never during a video). **F8** saves it (SIGUSR1), **F9** starts or stops a video (SIGRTMIN, `-ro`), announced once its file is there | Like Medal or ShadowPlay. F8 and F9 are desktop shortcuts that run `last1-panel-cli clip save` / `clip toggle`, which hand the key to the session service over a socket in the session's runtime dir (`core/src/clip_keys.rs`): Hyprland binds that let the game keep the key (`last1-panel-clips.lua` loaded by hyprland.lua on 0.57+, `hyprctl keyword bindn` before), KDE Plasma global shortcuts (`last1-panel-clips.desktop`, `X-KDE-Shortcuts`). Plasma keeps a shortcut's key from every program, so the file goes when clips are turned off, and F9 alone stays when Vice does the clips (`last1-panel-vice.desktop`). The desktop hands them over even when the game has the keyboard. Nothing reads the keyboards: older versions did (`/dev/input/event*` with a `uaccess` udev rule, so every program of the session could read and type keys), the package update and any root script we run take that rule off. Each video is renamed after the game (`last1-panel-cli clip-saved`, called by `-sc`) into `Vidéos/Last1 Panel` (xdg-user-dirs), with a notification. Nothing gets recorded outside games. |
| Tray icon | **StatusNotifierItem held by the session service** (`core/src/tray.rs`, ksni crate, no GTK) | The service runs all the time anyway, so the icon doesn't cost an open WebKit window. Menu: color profiles per screen (checked from saved settings), "All screens", open the window (`systemd-run`, out of the service's cgroup). Settings reread every 2 s if they changed; can be hidden (`tray` setting). "Quit" (menu, or bottom of the window) closes the windows (`pkill -x last1-panel`, this account) and stops the service without restarting it: clean exit with `Restart=on-failure`, or `systemctl --user stop` from the window. It comes back at next login. |
| Settings restored at login | **User service `last1-panel-apply.service`** (`last1-panel-cli watch`), on for every account | Vibrance is lost on reboot and when a screen gets replugged, so it's reapplied at login, then on every DRM event (`udevadm monitor`), retried until the desktop has turned the screen on. A plugged mouse (`input` event) gets the saved accel and sensitivity. ICC profiles are kept by KWin and by monitors.conf. The service doesn't depend on the desktop (Hyprland doesn't start graphical-session.target). |
| Distribution | **AppImage and Arch package published together on last1.fun** on every commit to `main` (CI, OIDC token); **free, no account**; **no AUR package** | Like SoundFence: the player downloads the AppImage (built on Debian 12, runs anywhere) and opens it. It installs into the home folder without a password (`src-tauri/src/install.rs`): copy to `~/.local/bin`, menu entry, game tool and nvibrant in `~/.local/lib/last1-panel`, session service. The Steam launch option then calls the tool by its full path. Auto update (`core/src/update.rs`): once a day the session service reads the public list, checks its signature with the embedded last1.fun key, and if the published version is newer than its own (set at build time) it downloads the AppImage, checks size and hash, swaps it in one go, runs it with `--integrate` (game tool and nvibrant put back, no window), then gets restarted by systemd on the new tool. LACT, a system service, installs from a button (pkexec, pacman). On CachyOS go-to-linux installs the Arch package and keeps it updated (signed list, hash, `pacman -U`); the AppImage then hands over to `/usr/bin/last1-panel` and removes what it had set up. Tools started from the AppImage get an environment without the AppImage's (`exec::appimage_env`). |

## 3D settings: what the launcher sets

Checked in each project's source (October 2026). A variable the player already
set in the launch option is never overwritten.

| Setting | Proton game | Native game | Notes |
|---|---|---|---|
| Max FPS | `DXVK_CONFIG`: `dxgi.maxFrameRate`, `d3d9.maxFrameRate`; `VKD3D_FRAME_RATE` | Hidden MangoHud (`fps_limit`, `no_display`) | `DXVK_FRAME_RATE` is gone since DXVK 3.0. DXVK's DXGI caps D3D12 too. |
| Forced V-Sync | `dxgi.syncInterval`, `d3d9.presentInterval`; `VKD3D_SWAPCHAIN_PRESENT_MODE` | NVIDIA: `__GL_SYNC_TO_VBLANK`; Mesa: `vblank_mode`, `MESA_VK_WSI_PRESENT_MODE` | |
| Low latency | `dxgi.maxFrameLatency=1`, `d3d9.maxFrameLatency=1`, `VKD3D_SWAPCHAIN_LATENCY_FRAMES=1` | - | `__GL_MaxFramesAllowed` isn't documented anywhere, so not used. |
| Ultra (Reflex) | + `DXVK_NVAPI_VKREFLEX=1` (Vulkan games) | same | D3D11 games with Reflex get it through dxvk-nvapi, on by default in Proton. |
| Anisotropic filtering | `d3d11.samplerAnisotropy`, `d3d9.samplerAnisotropy` | NVIDIA: `__GL_LOG_MAX_ANISO`; AMD: `RADV_TEX_ANISO` | No equivalent in VKD3D-Proton (except RADV). |
| DLSS latest version | CachyOS's `dlss-swapper` (otherwise its variables: `PROTON_ENABLE_NGX_UPDATER`, `DXVK_NVAPI_DRS_NGX_DLSS_*`) | - | |
| DLSS indicator | `PROTON_DLSS_INDICATOR=1` | - | Proton CachyOS. |
| Smooth Motion | `NVPRESENT_ENABLE_SMOOTH_MOTION=1`, `NVPRESENT_QUEUE_FAMILY=1`, `LAST1_FRAMEGEN` (check) | same (Vulkan) | Only where it actually works (`games/smooth_motion.rs`): RTX 40 (driver 580.82.07+) or RTX 50 and newer (575.51.02+), `VK_LAYER_NV_present` layer installed, 64-bit game, Vulkan (DXVK, VKD3D-Proton; not wined3d), outside gamescope, no MangoHud limiter (native game), no lsfg-vk targeting the game. DXVK/VKD3D frame cap is halved (the driver doubles after it). Graphics queue: MangoHud, chained for measuring, and the Steam overlay get in the way of its async queue (driver README). The service reads the variable and the layer's library inside the game process, so the log says whether it kicked in. If it didn't load, it's skipped for that game until the driver changes, and Last1 Panel's own frame gen takes over on a tester's PC. Not offered on a PC that can't run it. MangoHud doesn't count its frames. |
| Frame generation (testers) | `VK_LOADER_LAYERS_ENABLE` + `VK_LAYER_LAST1_framegen`, `LAST1_FG_*` (log per session) | same (Vulkan) | Off by default, even for testers (it froze on a tester's AMD PC when it was on by default): the tester turns it on in Games, for one game or all, layer installed. When off: no variables, and our layer is stripped from the player's `VK_LOADER_LAYERS_ENABLE`. Never with another frame generator: Smooth Motion (ours or the player's), lsfg-vk installed. Smooth Motion wanted but doing nothing in a game: ours takes its place for a tester (unless turned off). Each game's last session is shown in Games (`framegen::last_games`). |
| HDR | `PROTON_ENABLE_WAYLAND=1`, `DXVK_HDR=1`; off: `DXVK_NO_HDR=1` | - | Proton CachyOS turns HDR on by itself when it can. |
| On-screen performance | `mangohud` (player's config kept: `read_cfg`) | same | |
| Performance mode | Automatic in every game, no setting: `systemd-inhibit --what=idle powerprofilesctl launch -p performance` (like CachyOS's `game-performance`, without blocking shutdown), otherwise `gamemoderun`. Never on battery, like go-to-linux (the screen still stays on) | same | GameMode only changes the governor for members of the `gamemode` group (its polkit rule, `allow_active` set to `no`): the diagnostic checks `/etc/group`, and the GameMode button installs it if missing and adds the account (`PKEXEC_UID`). |

The last launch is written to `~/.cache/last1-panel/last-launch.txt` (variables
set, command), to check what a game actually got.

## go-to-linux integration

1. **last1.fun**: Last1 Panel is a free product in the catalog (`"free": true`).
   Its signed list (`/api/public/last1-panel/manifest`), AppImage and package
   are public, and its page offers the AppImage.
2. **CachyOS install**: on first boot, after updates and drivers, go-to-linux
   downloads the package from last1.fun, checks the list signature and the
   package hash, installs it with pacman and enables the LACT service (`lactd`).
3. **Updates**: go-to-linux's daily update does the same when last1.fun
   publishes a newer version, so already installed PCs get it on their next
   update.
4. `gtl-ecrans` stops touching screens as soon as monitors.conf no longer
   starts with "# gtl:auto". Last1 Panel replaces that header on its first
   change, so the player's choice wins.

## Known limits (Wayland, October 2026)

| NVIDIA panel setting | Status |
|---|---|
| RGB / YCbCr, full / limited range | Impossible: neither KWin nor Hyprland expose it for NVIDIA. |
| Overscan | Impossible on NVIDIA (the driver has no such property). |
| Vibrance on a laptop whose screen goes through the iGPU | Impossible (nvibrant only handles NVIDIA card outputs). |
| DLSS on GTX 10xx and older; Smooth Motion before RTX 40 | Hardware. |
| Screen colors in HDR | The ICC profile only works in SDR (Plasma and Hyprland). |
| Razer mice, mice without onboard memory | libratbag can't set them: change their DPI with their buttons (accel and sensitivity work for every mouse). Hyprland with a Lua config (`hyprland.lua`): pointer can't be set from here. |
| Game color profile on OpenGL or 32-bit games | vkBasalt only sees 64-bit Vulkan games (Proton puts nearly all of them there); elsewhere the game gets the screen's colors. |

## Open questions

1. Mapping nvibrant's connectors (numbered by the driver) to DRM outputs (DP-1,
   HDMI-A-1): ordering by type is assumed. Needs checking on more cards, and on
   DisplayPort MST screens.
2. Hyprland with a Lua config (`hyprland.lua`, default since 0.55):
   `hyprctl keyword` is refused there. go-to-linux's Signal desktop is on
   hyprlang, so screen settings are off on Lua for now, with the reason shown.
3. Hyprland: hyprsunset and other gamma tools (wlr-gamma-control) get refused
   while a VCGT curve is set. Should be reported upstream.
