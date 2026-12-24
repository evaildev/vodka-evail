# Evail's DriveHUD

![Evail's DriveHUD](images/banner-speedometer.jpg)

**Evail's DriveHUD** is a speedometer and GPS HUD mod for GTA VI on PC:
a speedometer in four styles, your GPS route next to it and out in the world, a key panel for the
vehicle's functions and a small settings menu of its own (F3). It is a mod for
[vodka](https://git.gtahub.st/skuza/vodka) and [larp-more-better](https://github.com/larp-more-better/larp-more-better): one file, `drivehud.dll`, in the `mods` folder.
It replaces none of their files, so it works beside other mods and goes on working after an update.

It is not a mod menu: no spawning and no cheats, only what you see while driving and the vehicle's own functions.

![Four styles](images/gallery-7-styles.jpg)

![Petrol, nitrous and engine meters](images/gallery-8-meters.jpg)

![Looks like the minimap, by day and by night](images/gallery-1-speedometer.jpg)

![Your GPS route, out in the world](images/gallery-6-route.jpg)

![A dial for every vehicle](images/gallery-4-vehicles.jpg)

![Steps aside for the game's choices](images/gallery-5-choices.jpg)

![A small menu of its own](images/gallery-2-speedometer-menu.jpg)

![Your own keys](images/gallery-3-own-keys.jpg)

## What it does

- **Speedometer** while you're in a vehicle: a dial for each kind of vehicle
  (car, motorcycle, bicycle, boat, plane, helicopter ...), with gear and RPM in cars.
- **Four styles**: *Standard* (a dial), *Minimal* (the numbers and the lamps that are on),
  *Dashboard* (two round dials, speed and RPM, with the lamps between them) and *Windshield* (no box,
  only light on the glass).
- **Petrol, engine and nitrous** in the *Dashboard* style: how much is left in the tank, how whole the
  engine is, and the nitrous when the car has it. A meter turns amber and then red when it runs low, and
  the nitrous lights up while you use it.
- **Your GPS route**, in the colour it has on the map:
  - *Route in HUD* (on from the start): the next turn, how far it is, and how far is left to the goal.
  - *Route in world* (off from the start): a row of big arrows at every turn, as in the game's
    own races: it starts at the edge of the road you come in on and sweeps round the corner.
    Motorway exits and forks get arrows too, and a roundabout gets one row, at the way out.
    A pin stands up in the air at the goal. The faster you drive, the earlier the arrows come up.
- **Looks like the game's own minimap**: the same frosted glass, corners and light frame, with the
  map's light colours by day and its dark ones by night.
- **Never in the way of the game's own choices**: when the game shows something in that corner
  (Drink, Throw, Put away, phone buttons), the speedometer fades toward its right side
  and the choices are drawn on top of it. When a whole card or message covers the corner, it goes
  away until that is gone.
- **Readable in races and phone calls**: while a race shows its lap, place and time in the lower right
  corner, or a call shows its card there, the speedometer stands whole right above them, and goes back
  down after it.
- **Hidden in cutscenes**, in the pause menu, on the full map and while the screen is black, with the key panel.
- **Hidden in first person**, where the vehicle has a dashboard of its own. You can turn this off.
- **Clean screen**: hides everything the mod draws, for pictures and video. Give it your own key with Tab.
- **km/h or mph**.
- **Where and how big**: lower right (the default), lower middle, beside the minimap, lower left (for playing
  with the minimap off) or right middle, at 80, 100, 125 or 150 %. It scales with the screen height, so it fits 1080p, 1440p, 4K and ultrawide alike.
- **Key panel** above the speedometer: an icon and a keycap for each vehicle function that has a
  key (high beams, hazard lights, windows, trunk, hood, lock, engine), lit while it is on, plus the
  game's own headlight key.
- **A small menu (F3)** in the speedometer's own look, just above it (or beside it, where there is
  no room above). On a controller: hold the **right stick** in first, then press **d-pad down**.
  - Speedometer on or off
  - Key panel on or off
  - Style: Standard, Minimal, Dashboard or Windshield
  - Units: km/h or mph
  - Position: lower right, lower middle, beside the minimap, lower left or right middle
  - Size: small, normal, large or extra large
  - Hide in first person
  - Route in HUD, Route in world
  - Clean screen
  - Menu key: pick the key that opens the menu
  - The seven vehicle functions: Enter switches one, **Tab** gives it your own key
  - Your choices are kept for the next time you start the game, in `mods\evail-speedometer\store.txt` next to `game_scarlett_master.exe`, with a copy in `mods\drivehud\settings.txt` in case that folder is write-protected
- **Your own keys**: go to a function's row, press **Tab**, then the key. The keys are kept in
  `evail-keys.ini`, next to vodka's `bindings.ini`. You can move that file into the `mods` folder, to
  have it with your other mods' settings.
  - **Another key for the menu**: go to the *Menu key* row, press **Enter** and then the key you want.
    It works at once. **Backspace** instead of a key puts F3 back. (It was F4 up to v1.3.0. If you
    update from v1.3.0, your key stays as it was until you change it here.)
  - On the first start, the functions get the keys **1 to 7**, but only the ones your
    `bindings.ini` leaves free.
  - If a key is already used in your `bindings.ini`, the menu says what it does in the game and
    asks you to press it again before taking it.

## Before you start

- **vodka** or **larp-more-better**, with the game's **build 1.0.2.1**. Tested with vodka v0.8.1, v0.9.0 and v0.9.1 and larp-more-better v0.8.1. Other forks that load mods from a `mods` folder should work too, but are not tested.
- **Single player only.**
- You need **your own game files** (build 1.0.2.1), dumped from your own console. Nothing from the game is in this repository or the download: DriveHUD reads the game in memory while it runs. If the game is another build, DriveHUD stays out and says so in `mods\DriveHUD.log`.

## Mods it is tested with

DriveHUD works beside the other mods in the `mods` folder. These have been run together with it, all at the same time, in vodka v0.9.0 and larp-more-better v0.8.1:

| Mod | Version | Good to know |
|---|---|---|
| [ViceHook](https://github.com/0x000NULL/vicehook) | 0.28.1 | |
| [Kerosene](https://github.com/ACDevkit/Kerosene) | 0.14.2 | Its *Clean Recording Mode* is on F3 from the start, as DriveHUD's menu is: change one of the two keys. |
| [x3GPS](https://github.com/Alexr03/x3GPS) | 0.3.1 | The two share the work, see below. |
| [VI-CopBlips](https://github.com/IkBrian/VI-CopBlips) | 1.1.0 | |
| [Real Car Logos](https://github.com/robin00795/gta6-real-car-logos) | 1.6 | |

Another mod that is not here will most likely work too, it has just not been tried. Does one of them not get along with DriveHUD? [Tell me](https://github.com/evaildev/vodka-evail/issues/new/choose).

**With x3GPS**: DriveHUD's *Route in HUD* follows the route x3GPS finds. When x3GPS shows its own arrows on the road (`arrows = 1` in `x3gps.ini`), they lead to the mark you set on the map, and DriveHUD's *Route in world* adds the pin at the goal and the arrows for the game's own routes, such as missions. There is never a double set of arrows.

**Overlays**: ReShade 6.9.1 has been run in the game together with DriveHUD, and the overlays of Steam, the NVIDIA App, Discord and RivaTuner in a test window. If another program takes over the game's picture, DriveHUD notices and takes its place back after a few seconds.

## Download (no building)

1. Install [vodka](https://git.gtahub.st/skuza/vodka/releases) or [larp-more-better](https://github.com/larp-more-better/larp-more-better/releases) the normal way, and check that the game runs.
2. Download the zip from this repository's [Releases](https://github.com/evaildev/vodka-evail/releases) and unzip it to a folder.
3. Double-click **`install.cmd`**. It finds vodka and larp-more-better, or asks for the folder, and puts `drivehud.dll` in the `mods` folder there. Nothing else is changed.
4. Start the game as usual and get in a vehicle. **F3** opens the menu (on a controller: hold the right stick in, then press d-pad down).

**By hand**: copy `files\drivehud.dll` into the `mods` folder (make it if it is not there). For **vodka** that is beside `vodka.exe`, for **larp-more-better** beside `larp-launcher.exe`. That is all.

**To turn it off**, use the launcher's **Mods** tab. **To remove it**, double-click **`uninstall.cmd`**, or delete `drivehud.dll`, the `drivehud` folder and `DriveHUD.log` from the `mods` folder.

`install.cmd` and `uninstall.cmd` need no administrator rights and change only the folder of vodka or larp-more-better. They start [`setup.ps1`](install/setup.ps1), which you can read first. The download's `drivehud.dll` is built from this repository with `.\build.ps1 -Release`, and `SHA256SUMS.txt` lists the checksums.

## Updating

- **From DriveHUD 1.x or Evail Speedometer** (which replaced `vodka.exe`): run `install.cmd` from the new download. It puts vodka's own `vodka.exe` back (from `vodka.exe.original`) and deletes `evail.bin`, which is not needed any more. Your settings and keys are kept.
- **A new DriveHUD**: run `install.cmd` again, or replace `drivehud.dll` in the `mods` folder.
- **A new vodka or larp-more-better**: nothing to do. DriveHUD stays in the `mods` folder and goes on working, as long as the game is the same build.
- **A new build of the game** needs a new DriveHUD. Until then DriveHUD stays out, the game runs as if it were not there, and a short note on the screen says so.

## If something does not work

DriveHUD writes what it does in **`DriveHUD.log`**, in the `mods` folder. [Open an issue](https://github.com/evaildev/vodka-evail/issues/new/choose) and drag that file into the form: it answers most questions by itself. Take the file before you start the game again, since every start makes a new one.

## Build it yourself

1. Install [Rust](https://rustup.rs) and the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (the C++ workload).
2. In PowerShell, in this folder:
   ```powershell
   .\build.ps1
   ```
   It builds the DriveHUD mod (`evail\`) and `drivehud.dll` (`drivehud\`), which carries it. It takes a few minutes.
3. Copy `out\drivehud.dll` into the `mods` folder.
4. Start the game as usual and get in a vehicle. **F3** opens the menu (on a controller: hold the right stick in, then press d-pad down).

## How it works

When vodka or larp-more-better starts, it loads `drivehud.dll` with its other mods. DriveHUD waits for the game, checks that it is build 1.0.2.1 by looking at the game's code in memory (it knows what the port's own loader and other mods change there, and stays out if anything else is different), and links its mod (`zrox_speedometer.dll`, written to `mods\drivehud\`) into the game. The HUD is drawn on the game's own Direct3D 12 frames, under the game's interface where it can be.

## Keys in the menu

| Key | Controller | Does |
|---|---|---|
| F3 (or your own key) | Hold the right stick in, then d-pad down | Open and close the menu |
| Up, Down | D-pad or left stick up, down | Move |
| Page Up, Page Down | LB, RB | Move a page |
| Enter | A | Switch the row |
| Esc | B | Close |
| Enter on *Menu key*, then a key | | Pick the key that opens the menu |
| Tab, then a key | | Give the highlighted function a key |
| Tab, then Backspace | | Take the function's key away |

Keys are set from the keyboard. On a controller, the right stick must be held in before d-pad down
is pressed: the other way round is the game's own shortcut for setting a destination. While the menu
is open, the game gets neither the keyboard nor the controller.

## Known limits

- In a **4K (2160p) picture** the game draws its interface together with the picture, so the speedometer
  cannot see what the game shows in that corner. There it stands a little higher from the start, moves up
  above a message on the phone and while you hold d-pad up (to talk to someone), and hides while you hold
  the vehicle menu open. The other places on the screen do not need this. It does the same in a smaller picture
  if it cannot see the interface there either. A race in 4K is not tried yet: its lap and time may end up behind it.
- **Not tried yet**: AMD and Intel graphics cards, HDR, and controllers. They should work. If you have one
  of them, please tell how it goes.

## Credits

- **Z-ROX 0.2.7** (GPL-3.0-or-later): the mod runtime DriveHUD runs on (`evail/`), and the way a mod is linked into the game.
- **vodka** by skuza (GPL-3.0), a fork of **larp**: the port DriveHUD is made for.
- **[MinHook](https://github.com/TsudaKageyu/minhook)** by Tsuda Kageyu (BSD-2-Clause): the hooks, built into `drivehud.dll` (`drivehud/minhook`).
- **[CptnTrainer](https://github.com/CptnMathh/CptnTrainer)** by CptnMathh (GPL-3.0-or-later): the vehicle list and the way the game's commands are called.
- **[GPS Heads-Up Display](https://github.com/garuspl/gta6-gps-hud)** by garuspl, a mod for VISE that had the route as arrows on the road first: which of the game's own markers they are, and where the route lies in memory, were learned from it. No code from it is used here.
- **[MKTrainerVI](https://github.com/mikakod/MKTrainerVI)** by mikakod (GPL-3.0): how the game is asked whether the player is in first person.
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak, which Z-ROX was built with.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Not affiliated with, endorsed by or sponsored by Rockstar Games or Take-Two Interactive. Grand Theft Auto and GTA are their trademarks.
