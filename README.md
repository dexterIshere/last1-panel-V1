# Last1 Panel

The **NVIDIA Control Panel** (and AMD Adrenalin) settings for Linux gaming on a
Wayland desktop: screen colors, display, graphics card and per-game 3D settings.
Free software (GPL-3.0), free of charge, installed out of the box by
[go-to-linux](https://last1.fun) on CachyOS.

## What's in there

| NVIDIA panel | Last1 Panel | Tool behind it |
|---|---|---|
| Desktop colors: brightness, contrast, gamma (per channel) | **Colors** | ICC profile (VCGT curve) applied by KWin or Hyprland |
| Digital vibrance | **Colors** (NVIDIA cards) | [nvibrant](https://github.com/Tremeschin/nvibrant) (MIT, bundled) |
| Resolution, refresh rate, G-SYNC, HDR, color depth, rotation, scale | **Hardware › Screen** | `kscreen-doctor` (Plasma), `hyprctl` (Hyprland) |
| Pointer accel and speed; DPI and polling rate of a gaming mouse (G HUB) | **Hardware › Mouse** | KWin (D-Bus), `hyprctl`; [libratbag](https://github.com/libratbag/libratbag) (what Piper runs on) |
| Power limit, clocks, fans (MSI Afterburner) | **Graphics card** | [LACT](https://github.com/ilya-zlobintsev/LACT) |
| Per-game 3D settings: max FPS, V-Sync, low latency, filtering, DLSS | **Games** | Proton, DXVK, VKD3D-Proton, dxvk-nvapi, MangoHud |
| Clips (ShadowPlay, Medal): F8 keeps the last minute, F9 records a video | **Clips** | [gpu-screen-recorder](https://git.dec05eba.com/gpu-screen-recorder/about/) |
| Per-game colors (NVIDIA Profile Inspector profiles, ReShade) | **Colors** (profiles) and **Games** | [vkBasalt](https://github.com/DadSchoorse/vkBasalt) (zlib, bundled), in the game window only |

Every setting goes through an existing, maintained tool. Last1 Panel just puts
them in one window, French and English, and doesn't rewrite what they already
do. Why each choice was made: [docs/DESIGN.md](docs/DESIGN.md).

**Not possible on Wayland with an NVIDIA card today**, whatever the tool: RGB vs
YCbCr, full vs limited range, overscan.

## Desktops

- **Hyprland** (go-to-linux's "Signal" desktop)
- **KDE Plasma 6**, Wayland session

## Install

go-to-linux installs it on CachyOS and keeps it up to date. Otherwise, grab the
AppImage from [last1.fun/last1-panel](https://last1.fun/last1-panel) (free, no
account) and open it. It installs itself in your home:
`~/.local/bin/last1-panel`, app menu entry, the game tool, nvibrant and vkBasalt
in `~/.local/lib/last1-panel`, and a session service that puts your settings
back at each login and holds the tray icon.

Where go-to-linux set up the PC, it installs Last1 Panel's updates by itself,
outside games. Elsewhere, the service hears about a new version as soon as it's
on last1.fun's signed list and a notification offers "Update"; a critical fix
(a desktop or games that don't start) installs without waiting for the click,
never during a game. You can also hit "Update" at the bottom of the sidebar, or
run `~/.local/bin/last1-panel-cli update`. For the graphics card, a button installs
LACT (system service, asks your password). If the Arch package is installed
(`/usr/bin/last1-panel`), the AppImage steps aside.

## Per-game 3D settings

Every Steam game set up in Last1 Panel launches through
`$(last1-panel-cli run) %command%` (launch option written by Last1 Panel, Steam
closed). Steam hands it to `/bin/sh`, so if Last1 Panel gets uninstalled, or
broken by an update cut halfway, only `%command%` is left and the game starts as
usual. On go-to-linux, `last1-panel-cli fix wrap-games` puts it on every
installed game, Steam closed (exit code 3 if Steam's running: nothing gets
written). The exact variables are listed in
[docs/DESIGN.md](docs/DESIGN.md#3d-settings-what-the-launcher-sets).

"DLSS: latest version" makes the game use another DLSS than its own. Some online
games (anti-cheat, terms of service) can punish that. Last1 Panel says so and
asks you to accept the risk first; you turn it on at your own risk (see also the
no-warranty part of the GPL).

## Color profiles

In **Colors**, "Save these settings" keeps brightness, contrast, gamma and
vibrance under a name, for the screen or for a Steam game picked from the list.
A profile goes back on the screen in one click, or gets linked to one or more
games ("Link to a game", or "In-game colors" in **Games**). Then it turns on as
soon as the game starts and only colors that game's window, the desktop keeps
its colors. The Steam launch option is set automatically; if Steam's open, a
button closes it, sets the option and reopens it. Works with Proton and Vulkan
games, and Scroll Lock toggles the profile in game. No game file is touched,
but some online games forbid image filters, so there's a warning to accept
before linking a profile to a game, at your own risk.

Like the NVIDIA panel, "All", red, green and blue each have their own sliders
and none of them moves the others. A channel slider left at its default (50%,
gamma 1.00) follows "All"; otherwise it overrides "All" for that channel (the
blue from a guide, say).

The tray icon (Plasma, Waybar on Hyprland) puts a profile on the screen on
right click and opens the window on left click. You can hide it from its menu
and bring it back from **Colors**. "Quit Last1 Panel" (tray menu, or "Quit" at
the bottom of the window) closes the window and the icon; both come back
when you open Last1 Panel again, and the icon at next login too.

## In-game performance

The **Performance** page tells you what's costing you FPS compared to Windows:
CPU in power-saving mode, Ryzen X3D not using its 3D V-Cache, GPU in the wrong
slot (x4 instead of x16), Resizable BAR off, old driver, no NTSync, shader cache
too small, forced low latency, RAM full, Steam compiling shaders mid-game.
Everything software can fix has its own button, and "Fix everything" does them
all with one password (one that fails doesn't stop the others, and you're told
which one and why): performance mode, NTSync, 12 GB shader cache (then
"Restart the PC"), split locks, 3D V-Cache, kernel scheduler, compressed memory
(zram) when background apps get swapped to disk. Those are the same tweaks
go-to-linux applies when it installs CachyOS; Last1 Panel writes them in its own
files (`/etc/…/last1-panel…`). The rest (BIOS, which slot the card is in) is
explained. "Copy the report" gives you all of it as text, same as
`last1-panel-cli diagnostic`.

Games launched through Last1 Panel are measured by MangoHud, hidden: FPS
(average and 1% lows), CPU and GPU load, and what's holding the game back. One
in five where measuring would slow the game (NVIDIA, MangoHud before 0.8.5).
The page shows the latest ones and what to change. It all stays on the PC, in
`~/.local/share/last1-panel/parties`: a summary per game, the last 30. The log
of every frame is emptied once summed up (testers' PCs keep it). If MangoHud is missing, or some games don't go through
Last1 Panel, the page offers to fix it in one click.

## Nothing leaves your PC

Last1 Panel sends nothing about you or your PC and never asks you to share
anything: the **Performance** report stays on your PC (copy it yourself if you
want help). Earlier versions asked whether to share it with last1.fun; if you
had said yes, Last1 Panel asks last1.fun once to erase what was sent, then
forgets your answer (`core/src/system/sharing.rs`). Only testers the author
picked in person send reports, through go-to-linux, on PCs it marks itself
(`/var/lib/gtl/testeur`).

## Build

You need Rust (1.90 or newer), [Bun](https://bun.sh), the Tauri libs
(`webkit2gtk-4.1`, `gtk3`) and `lcms2`. vkBasalt ships in the packages but
builds on its own (meson, glslang: see `packaging/arch/PKGBUILD`).

```sh
bun install
bun run tauri build --no-bundle   # target/release/last1-panel and last1-panel-cli
cargo test --workspace            # tests
bun run dev                       # UI in a browser, fake PC
```

`bun run dev` outside Tauri fakes a PC (Hyprland, RTX 4070, two screens). URL
params: `?bureau=plasma`, `?carte=amd`, `?lact=arrete`, `?steam=ouvert`,
`?page=display|gpu|games`.

Arch package: `packaging/arch/build.sh <version> <dir>` (PKGBUILD in
`packaging/arch/`). AppImage: `packaging/appimage/make.sh <version> <dir>`
(Docker; built on Debian 12, then opened there). On every commit to `main`, CI
builds both and publishes them together on last1.fun
(`tools/publish-release.sh`, with a publish token limited to Last1 Panel;
last1.fun signs the version). Without the token, that step fails and nothing is
published.

The core (`core/`) doesn't depend on GTK or WebKit, so `cargo test -p
last1-panel-core` is enough when working on the settings.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). Archivo (heading font, embedded): SIL
Open Font License ([static/Archivo-OFL.txt](static/Archivo-OFL.txt)). Photos: Poly Haven
(Neurathen Rock Castle, Gamrig, Reinforced Concrete 01, Wooden Motel), CC0.

## Look

Last1's "Signal" v2 art direction (`docs/DA.md` in the go-to-linux repo): color
tokens live in `:root` of `src/app.css`, same names and values as last1.fun and
go-to-linux, no hardcoded color anywhere else (`src-tauri/tests/design.rs`). The
icon comes from a single drawing, `src-tauri/icons/source/icon.svg`:
`tools/make-app-icons.sh` makes every size from it, tray icon included
(`--check` tells you if they're up to date).
