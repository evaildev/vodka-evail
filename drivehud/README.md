# drivehud.dll

Evail's DriveHUD as a mod for vodka's `mods` folder (GPL-3.0-or-later). vodka loads it at start;
it does not change `vodka.exe`.

- `src/game*`: waits for the game's image, checks the build in memory (and what vodka's loader and
  other mods rewrite there, as they do), writes the mod it carries (`zrox_speedometer.dll`, built from
  `../evail/mods/examples/speedometer`) to `mods\drivehud\`, links it to the game and hooks it in.
- `src/host.rs`, `src/input.rs`, `src/bindings.rs`: the menu, the keys and what the mod is told.
- `src/screen`, `src/draw*`: the HUD drawn on the game's own Direct3D 12 frames, under the game's
  interface where it can, and aside for what the game shows in that corner.
- `minhook`: MinHook (BSD-2-Clause, `minhook/LICENSE.txt`), the hooks. Changed here: a hook goes in without
  halting the other threads (`EnableHookLive` in `hook.c`), since two mods that halt them at the same
  moment halt each other and the game never starts; and it can be written again where another program
  took it out (`MH_WriteHookAgain`).
- `examples/testapp.rs`: a window that draws the HUD without the game (`DRIVEHUD_DEMO=1`).

Build it with `build.ps1` one folder up.
