# Last1 Panel frame generation

An **explicit** Vulkan layer, `VK_LAYER_LAST1_framegen`. It's only on when
Last1 Panel launches a game with `VK_LOADER_LAYERS_ENABLE=VK_LAYER_LAST1_framegen`.
The loader then puts it under the implicit layers (MangoHud, vkBasalt, Steam
overlay), so they see the real frames. An unknown name doesn't stop the game
from starting.

## Where it comes from

- **afmf-linux** 1.3.1, commit `bc56e5bd0e3a6c328aedef664d0d36363fb58b36`
  (signed tag `v1.3.1` + 2 doc commits), © 2026 Lain, MIT license
  (`LICENSE`). <https://github.com/serialexperimentslainnnn/afmf-linux>
- **AMD FidelityFX SDK** (optical flow, SPD), © 2024 Advanced Micro Devices,
  MIT license (`shaders/fidelityfx/LICENSE.txt`). Six of those files are
  **modified** by afmf-linux (list in `shaders/fidelityfx/NOTICE.md`), the rest
  are the same as upstream.

Taken: `src/`, `layer/`, `shaders/`, `cmake/`, `CMakeLists.txt`, `LICENSE`.
Not taken: tests, packaging, docs, CI.

## What Last1 Panel changed

Went through a code review (security, robustness, NVIDIA) on 2026-11-04.

- Own layer name, variables and library (`VK_LAYER_LAST1_framegen`,
  `LAST1_FG_*`, `libVkLayer_last1_framegen.so`), explicit layer: no clash with
  an afmf-linux the player installed, and its `AFMF_*` variables are ignored.
- Dumping frames to disk (`AFMF_DUMP_DIR`) is gone.
- Log to a file only through `LAST1_FG_LOG_FILE` (append, no symlink, 0600).
- The game's present mode is kept (vsync isn't forced off anymore).
- Under 40 real fps, no generation. When the added frames are what brings the
  game there (vsync on a slow screen, GPU full), they stay away longer each time
  instead of coming and going all game long.
- Can't interpolate: real passthrough (no more repeated frame).
- Swapchain refused with our extras: the game gets its own, no generation.
- Layer error: generation stops, nothing goes back to the game (except device
  lost).
- `oldSwapchain`: generation stops on the old one before it's recreated.
- 8 images max.
- ×3 and ×4 (`LAST1_FG_MULTIPLIER`): two or three generated frames per game
  frame, at thirds or quarters of the motion (interpolation `phase`), each in a
  swapchain image acquired ahead and presented in turn. No room for the extra
  images, the swapchain stays at ×2.
- Known screen refresh rate (`LAST1_FG_REFRESH_HZ`): never more frames than the
  screen shows, the layer goes from ×2 to ×3 and back on its own, and to nothing
  added when the game fills the screen by itself.
- `tests/cadence.c`: the pacing against a simulated game and screen, no GPU
  needed (`-DLAST1_FG_TESTS=ON`, then `ctest`).
- Packed 16-bit SAD turned off on NVIDIA.
- Hardening compile flags.
