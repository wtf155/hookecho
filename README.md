# HookEcho

**Free weather radar for everyone.** HookEcho is an open-source NEXRAD weather radar viewer for Linux (Mac and Android coming soon), written in Rust. It exists because basic radar features shouldn't cost a monthly subscription.

![HookEcho showing the 5 March 2022 Iowa tornado outbreak](docs/screenshot.png)

> ⚠️ **Not an official warning service.** HookEcho can fail or be late. Keep Wireless Emergency Alerts on your phone, or use a NOAA Weather Radio. Some parts have only been tested on saved radar files, not live storms. Bug reports from real storms are very welcome.

## Made with AI

HookEcho was built with Claude, an AI assistant made by Anthropic. Claude wrote most of the code under my direction; I chose the features, tested it and decided what went in. The radar math follows published meteorology methods, but please open an issue if anything looks wrong.

## See it in action

![Demo: switching radar products and opening the 3D storm view](docs/demo.gif)

*Switching between reflectivity, velocity, storm-relative velocity, correlation coefficient, differential reflectivity and echo tops, then opening the storm in 3D. Real radar data from the 5 March 2022 Iowa tornado outbreak (KDMX, 11:23 PM UTC).*

### Radar products

![Reflectivity, storm-relative velocity, correlation coefficient and echo tops](docs/products.png)

*Clockwise from top left: reflectivity, storm-relative velocity, echo tops and correlation coefficient for the same scan.*

### Look inside the storm in 3D

| Shells | Cloud | Standing under the storm |
|---|---|---|
| ![3D surfaces view](docs/3d-surfaces.png) | ![3D cloud view](docs/3d-cloud.png) | ![View from under the storm](docs/under-the-storm.png) |

*Draw a box around a storm and press 3D view. The funnel marks where the radar found rotation; it is not a picture of a tornado. Currently its doing the 3d graphics on the CPU, i am working to add GPU rendering instead*

### Hurricanes too

![Hurricane Harvey making landfall near Corpus Christi](docs/hurricane-harvey.png)

*Hurricane Harvey's eye near Corpus Christi, Texas, 26 August 2017 (KCRP).*

### Warning alarm

![The full-screen alarm in test mode](docs/alarm-test.png)

*The alarm in test mode. In a real warning it shows the warning issued for your city, plays an alert sound and reads the warning aloud.*

### Noise clean-up

![Raw radar, Light clean-up and Strong clean-up side by side](docs/noise-cleanup.png)

*Each row: raw data, Light clean-up, Strong clean-up. Top: a 2018 nor'easter, where snow and rain are kept. Middle: a summer morning full of birds and bugs. Bottom: the 2022 tornado outbreak, where storms are kept.*

### Type your city

![Typing "moore ok" finds Moore, Oklahoma](docs/city-search.png)

*About 34,000 US places built in, working offline.*

## Features

**Radar**
- Live NEXRAD Level II data, shown piece by piece as the radar scans (every 10 s to 1 min, or off)
- Reflectivity, velocity, storm-relative velocity, spectrum width
- Dual-pol: differential reflectivity (ZDR), correlation coefficient (CC), differential phase (PHI)
- Computed products: composite, echo tops, VIL, shear, VIL density, hail chance (POSH) and hail size
- Every tilt, loops of up to 20 scans, smoothing, velocity unfolding
- Noise clean-up that removes spikes, specks, birds, bugs and ground clutter while keeping tornado debris signatures
- Cross sections, distance measuring and a value readout under the mouse

**Storms**
- Automatic rotation detection with possible-debris flags
- Storm motion: where a storm is heading, how fast, and which towns are in its path
- 3D storm view with shell, classic and cloud looks, plus a view from under the storm
- Lightning from GOES satellites

**Warnings**
- National Weather Service warnings, watches, storm reports and outlooks on the map
- Checks your location and saved places every minute
- Desktop notifications and a full-screen alarm with sound and a spoken warning
- Optional start at login, watching quietly in the background
- Reconnects by itself when your internet comes back

**Easy to use**
- Type any of about 34,000 US cities to set your location
- Several map styles: OpenStreetMap, terrain, USGS satellite and more
- Plain-English descriptions on every product

## Coming soon

HookEcho runs on Linux today. These are planned next:

- 🍎 **macOS:** a native Mac version. Most of HookEcho already works on any system; the Mac work is the alarm, notifications and start at login.
- 📱 **Android app:** HookEcho on your phone, with the same radar products and warning alarms. The aim is a free alternative to paid mobile radar apps.
- 🪟 **Windows:** a Windows version has been built and tested in an emulator; an official release will follow.

Dates aren't set yet. Watch or star this repository to hear when they're ready, and open an issue if you'd like to help test. Along with that 1.19 is coming soon!

## Install (Linux)

Tested on Ubuntu and Linux Mint.

```bash
unzip hookecho-*.zip
cd hookecho
bash menu.sh        # choose 1 for a full install
```

The menu checks for Rust and missing packages, installs them, builds HookEcho and adds it to your applications. Other options: `a` tests the alarm, `s` turns on start at login, `h` compares your computer with the recommended specs.

### Build by hand

```bash
sudo apt install build-essential cmake pkg-config curl unzip \
    libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev
sudo apt install espeak-ng pulseaudio-utils   # optional: spoken warning and alarm sound
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo build --release
./target/release/hookecho
```

## Recommended specs

| | Minimum | Recommended |
|---|---|---|
| Processor | 2 cores | 4 or more cores |
| Memory | 4 GB | 8 GB |
| Screen | 1366×768 | 1920×1080 |
| Internet | needed for live radar and warnings | broadband |
| Disk | about 3 GB free to build | same |

The 3D view is drawn by the processor, so more cores make it smoother.

## Getting started

1. Type your city under **My location** and pick it from the list.
2. HookEcho jumps to the nearest radar and loads the latest scan.
3. Press **Loop** to animate recent scans.
4. Open **Warning alarm** in the side panel and press **Test the whole alarm** to check your speakers.
5. Press **H** in the program for keyboard shortcuts.

The full guide, with every setting explained, is in [docs/GUIDE.md](docs/GUIDE.md).

## Data and credits

- Radar: NOAA NEXRAD Level II, via the NOAA Open Data Dissemination program on Amazon Web Services
- Warnings: National Weather Service (api.weather.gov)
- Lightning: NOAA GOES Geostationary Lightning Mapper
- Maps: © OpenStreetMap contributors, and other providers credited in the app
- City list: GeoNames (CC BY 4.0) and kelvins/US-Cities-Database (MIT); see `assets/PLACES-CREDITS.txt`

The screenshots show real archived radar data. The map underneath is plain because the computer that took them had no internet access; with internet, the street map shows there.

HookEcho is not affiliated with NOAA, the National Weather Service, RadarScope or GRLevelX.

## Contributing

Bug reports, especially from real storms, are the most helpful thing you can send. Please include the radar site, the time, and the live log from `~/.config/hookecho/live-log.txt` if the problem was with live data.

## Privacy, terms and license

- **Privacy:** HookEcho has no accounts, ads or analytics and collects no personal data. See [PRIVACY.md](PRIVACY.md) for what is stored on your computer and what is sent to weather and map services.
- **Terms:** HookEcho is provided as-is, with no warranty, and is not an official warning service. See [DISCLAIMER.md](DISCLAIMER.md).
- **License:** MIT, see [LICENSE](LICENSE).
- **Credits:** data sources, fonts and the open-source libraries HookEcho uses are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
