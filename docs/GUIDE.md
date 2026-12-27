# HookEcho user guide

*HookEcho was called MiniScope until version 1.16. Settings, saved places, your location and
"start at login" carry over by themselves the first time HookEcho starts. If you added
MiniScope to your applications menu, remove the old entry with:*
`rm -f ~/.local/bin/miniscope ~/.local/share/applications/miniscope.desktop`

A free NEXRAD Level II radar viewer in Rust. No account, no subscription. Press H in the program for help.

## Recommended specs

| | Minimum | Recommended |
|---|---|---|
| Processor | 2 cores | 4 or more cores |
| Memory | 4 GB | 8 GB |
| Screen | 1366x768 | 1920x1080 |
| Graphics | anything that runs OpenGL 2 | same |
| Internet | needed for live radar and warnings | broadband |
| Disk | about 3 GB free to build | same |
| System | 64-bit Linux (Ubuntu 22.04, Mint 21 or newer) or Windows 10/11 | same |

The 3D storm view is drawn by the processor, not the graphics card, so more cores make it
smoother. With 4 GB of memory, use 6 or 10 scan loops instead of 20. In the menu, `h` compares
your computer with this table.

## Windows

Double-click `windows\hookecho.exe` in the download. Nothing else to install. It is not signed,
so Windows may show "Windows protected your PC": press **More info**, then **Run anyway**.
Put it in a folder where it will stay before you turn on start at login.

To build it yourself instead: install Rust from https://rustup.rs, then `cargo build --release`.

## Install (Ubuntu, Debian, Mint)

    bash menu.sh        # 1 full install, a test the alarm, s start at login, h specs

`check-deps.sh` only reports what is missing.

    cargo run --release                      # finds you and loads the nearest radar
    cargo run --release -- file [file...]    # open saved files (several make a loop)
    cargo test --release

* Products: REF, VEL, SRV, SW, ZDR, CC, PHI on all tilts; computed composite (COMP),
  echo tops (TOPS), VIL and gate-to-gate SHEAR
* Smoothing (on by default; turn it off to see raw gates)
* Three 3D styles: **Classic** (colour values), **Surfaces** (nested see-through shells) and
  **Cloud** (white for weak echo, dark for strong). Drag to rotate, look from below.
* Rotation funnel under the storm in 3D, drawn where the radar measured rotation
* Lightning from NOAA's GOES satellites (press L), shown on the map and as bolts in 3D
* Desktop notifications for National Weather Service warnings at your location and saved places
* Warning alarm: attention tone, spoken warning, other windows minimised, with a test button
* Optional start at login, watching quietly with no window
* Velocity unfolding (on by default), storm tracks, two side-by-side panes, saved places
* Keyboard shortcuts and a help window
* Look inside: cut from any side or from the top; the cut face is a true slice
* Storm box: drag around a storm (or click it) to see it in 3D with the map underneath
* Rotation markers, storm motion and a 60 minute path cone with towns and times
* Town names, your location, playback step buttons, zoom buttons
* OpenStreetMap background, range rings, built-in state, county and highway lines
* Warnings and watches: outlines plus a list with the full text (click an outline or a list entry)
* SPC storm reports and day 1 outlook
* Loops of 6, 10 or 20 frames, auto-refresh every 2 minutes
* 160+ built-in radar sites: searchable list, or click a dot on the map
* Drag to pan, scroll to zoom, hover for value, beam height and position
* Right-drag to measure, Shift-drag for a vertical cross section

Map data © OpenStreetMap contributors. If you share the program, put your contact
address in `USER_AGENT` (src/tiles.rs), and read the
[tile usage policy](https://operations.osmfoundation.org/policies/tiles/).
Tiles are cached in your user cache folder under `hookecho/tiles`.

Town names: Natural Earth. County and state lines: US Census Bureau via us-atlas. Highways: Natural Earth.
`tools/build_lines.py` rebuilds them.

## Your location

Type your city under "My location" (for example "moore ok" or "Joplin, MO") and pick it from
the list. About 34,000 US places are built in and work offline; press Search to look online for
anything missing. Place data: GeoNames (CC BY 4.0) and kelvins/US-Cities-Database (MIT); see
assets/PLACES-CREDITS.txt.

"Find me" asks the operating system. Nothing is sent anywhere by HookEcho.

* Windows: turn on Location under Settings, Privacy.
* Linux: needs GeoClue's demo program (`sudo apt install geoclue-2-demo`, or your
  distribution's GeoClue package).
* If that fails, centre the map on your town and press "Use map centre". It is remembered.

## Warning notifications and alarm: read this

HookEcho asks api.weather.gov once a minute about your location and saved places. For tornado,
severe thunderstorm and flash flood warnings (watches too if you tick them) it shows a desktop
notification and a red bar, and sounds the alarm: your other windows are minimised, a black full-screen alert page
opens (the menu icon at top right gives full screen or windowed, a details view, mute, replay and close; Esc closes it), the opening sound plays (three beeps and a 10-second steady tone), the warning is read out twice, then three short closing beeps play (the test skips the steady tone and reads once), and the warning is read out twice.
Watches never sound the alarm. It never raises a warning from its own radar analysis.

* **Set your location first** (Find me, or Use map centre).
* **Press "Test the whole alarm"** (or `hookecho --test-alarm`) to check your speakers and volume.
  The test says it is a test. HookEcho cannot turn up a muted computer.
* **Start at login:** tick "Start watching when I log in" (or `hookecho --startup on`). It then
  runs with no window until you untick it (`--startup off`).
* The computer must be on, awake, logged in and online. A sleeping computer warns nobody.
* Do not rely on it alone: keep Wireless Emergency Alerts on your phone on, or use a NOAA Weather Radio.

**The sounds** are `assets/alarm-first.wav` and `assets/alarm-end.wav`, recordings supplied by the project owner; replace them
and rebuild to change them. Do not play alarm sounds on a stream, radio, TV or video. US rules forbid
transmitting the EAS attention signal, or a copy of it, outside real alerts and authorised tests;
HookEcho never produces the data bursts that trigger broadcast equipment.

**The voice:** NOAA's old "Tom" voice is a commercial product, so it is not included. On Windows,
HookEcho uses a voice with "Tom" in its name if you have one installed, otherwise "David", and
you can pick any installed voice. On Linux it uses espeak-ng (`sudo apt install espeak-ng`),
which sounds robotic.

**Minimising:** works on Windows and on Linux desktops running X11. Wayland does not let one
program minimise another's windows; the warning window still opens, but may open behind them.

## Lightning, cloud view and funnel: read this

* Lightning comes from the Geostationary Lightning Mapper, public data on
  [AWS](https://registry.opendata.aws/noaa-goes/). It counts flashes in cloud and to ground,
  places them to about 10 km and arrives late. No flashes on screen does not mean it is safe.
  It uses roughly 1 to 2 MB a minute while on. You can also open a saved `.nc` file.
* The cloud view is an illustration. Radar sees rain and hail, not cloud. The lumpy texture,
  lighting and flat base (drawn at about 1.1 km) are made up to look like a real storm.
* 3D lightning bolts are drawn at the reported spot; their shape is invented and many flashes
  never reach the ground.
* The funnel is a drawing. Its position and height follow the measured rotation; its width
  and spin are invented. The dashed part is below the lowest beam, where nothing was measured.
* Storm tracks link heavy-rain cores (45 dBZ and up) from scan to scan. Cores split and merge,
  so a track can jump. They need a loop.

## Rotation and storm path: read this

Radar cannot see a tornado. HookEcho looks for wind turning sharply over a short
distance inside rain, on the two lowest scans. "Possible debris" means unusual echoes
next to it. It was tuned on one tornado case (Des Moines, 5 March 2022), where it flags
one spot with debris. On a windy nor'easter with no such storm (KLWX, 2 March 2018) it
flags several false ones, two with debris. It can also miss real tornadoes, especially
weak or distant ones. The path cone assumes the storm keeps moving as it did; storms
turn, grow and die. Use National Weather Service warnings for safety decisions.

To follow a storm: Load loop, then double-click it.

## Limits of the 3D view

The radar scans at a limited set of angles. Values between them are interpolated, so
shapes are approximate, and nothing below the lowest beam is filled in.

The math is explained in MATH.md. Velocity unfolding can get noisy patches wrong; turn it off to
see what the radar reported. Alerts are not drawn over saved files. Hail estimates and KDP are not included. Don't rely on this for safety decisions.

## Notifications do not show (Linux Mint and others)

The alarm window and sound do not depend on the desktop's notification service, so they still work.
For the pop-up: turn off Do Not Disturb (bell in the panel), check System Settings > Notifications,
and try `notify-send hello` in a terminal. If that shows nothing, restart Cinnamon (Ctrl+Alt+Esc, or
`cinnamon --replace`); a stuck notification can hide all later ones. If the command is missing:
`sudo apt install libnotify-bin`. Notifications are hidden while a program is full screen.
The same steps are in the program under "Notification not showing?".

## Hail products

* **VILD** (VIL density, g/m3): VIL divided by echo-top depth. Above about 3.5, large hail is likely.
* **POSH** (probability of severe hail, %): chance of hail 1 inch or larger.
* **HAIL** (maximum expected hail size, inches).

POSH and HAIL use the National Severe Storms Laboratory hail method (Witt et al. 1998), which needs
the melting-level and -20 C heights. HookEcho assumes 4 km and 7 km above sea level, typical for
spring and summer storms; in cold seasons the hail values will be too low or too high.

## Map styles

Layers > Map style:

* **OpenStreetMap** (default), **OpenTopoMap** (terrain), **USGS satellite** and **USGS topo**
  (United States only): no key needed.
* **CARTO dark / light**: need a free key from https://carto.com/basemaps/apikey/ (free for
  personal use up to their monthly limit). CARTO dark makes radar colours stand out.
* **Google roadmap / satellite**: need your own Google Maps Platform key with billing turned on;
  Google may charge you past its free allowance. Google tiles are not saved to disk.
* **Custom address**: any tile address with {z}, {x} and {y}. Only use maps whose rules allow it.

Each map keeps its own tile cache, and the credit line in the corner changes to match.

## Live updates

The "Updates" box sets how often HookEcho checks for new radar data: Live (every 10 s),
every 15 s, every 30 s (default), every 1 min, or Off.

While checking, HookEcho shows the scan in progress, piece by piece as the radar sends it,
so the lowest tilt appears within a minute or so instead of after the whole 4-6 minute scan.
A green "LIVE" mark shows how many seconds ago it last changed; hover it to see how much
has been downloaded this session.

To keep your internet light: each check only lists the current scan's pieces (a few KB),
each piece is downloaded once, the finished file is not downloaded again, and checks slow
to every 2 minutes while the window is minimised. A full scan is typically a few MB either way.
Saved files never check for updates.

## Losing the internet

HookEcho reconnects by itself. If three checks in a row cannot reach the server, the live mark
turns orange and shows "OFFLINE" with how long it has been down and when it will try next: after 5 s, then 10, 20, 40,
and then every minute (every 2 minutes while minimised). "Retry now" tries straight away.
When it is back, the scans missed while offline are downloaded so the loop has no gap.
If HookEcho starts with no internet, it keeps trying to download the radar until it works.
Warnings keep being checked every minute throughout and resume on their own.
The live feed keeps a log of what it did in the config folder (on Linux
~/.config/hookecho/live-log.txt); hover the LIVE mark to see where. Send it along with a
problem report.

## Cleaning up radar noise

Turn it on or off with the switch in the Layers menu; choose the strength under Display:

* **Off**: the raw data.
* **Light** (default): removes thin streaks spiking out from the radar, lone specks, and echo
  weaker than 5 dBZ. Rain, snow and storms are left alone.
* **Strong**: also removes birds, bugs and ground clutter, found with the dual-pol correlation
  coefficient (CC): weak echo with CC below 0.80, and very low CC (below 0.65) up to 35 dBZ.

Stronger echo is never removed for low CC, so a tornado debris signature (low CC inside a strong
storm) stays visible. The CC product itself is never cleaned. Strong can still remove some very
light snow or drizzle; switch to Light or Off if light precipitation seems to be missing.
