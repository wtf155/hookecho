# Privacy Policy

**Last updated:** [date of release]

HookEcho is a free, open-source program that runs on your own computer. This policy explains what information it handles. In short: **HookEcho has no accounts, no analytics, no ads and no servers of its own. The developer never receives your data.**

## What HookEcho does not do

- It does not collect, sell, rent or share personal information.
- It does not track you, show ads, or include analytics or crash-reporting services.
- It has no user accounts and no server of its own that your data could be sent to.

## Information stored on your computer

HookEcho saves a few small files so it remembers your settings. They stay on your computer and are never uploaded by HookEcho:

| File (Linux: `~/.config/hookecho/`) | What it holds |
|---|---|
| `location.txt` | Your saved location (latitude and longitude) |
| `places.txt` | Places you saved |
| `alerts.txt` | Your warning and alarm choices |
| `map.txt` | Your map style, and any map keys you typed (CARTO or Google) |
| `updates.txt`, `cleanup.txt` | Update speed and noise clean-up setting |
| `live-log.txt` | A log of live radar downloads, for fixing problems (no personal data except the radar site) |
| `~/.config/autostart/hookecho.desktop` | Only if you turn on "start at login" |

Map tiles and radar data are also saved in a cache folder (Linux: `~/.cache/hookecho/`) to avoid downloading them again.

You can delete any of these files at any time. Deleting the `hookecho` folders removes everything HookEcho has stored. On Windows the same files are in `%APPDATA%\hookecho`, and "start at login" is a registry entry under `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`.

## Your location

- If you press **Find me**, HookEcho asks your computer's own location service (GeoClue on Linux, Windows Location on Windows). Your operating system may use Wi-Fi or other signals to work out the location, under its own privacy policy.
- You can instead type a city or use the map centre; no location service is used then.
- Your location is saved only in `location.txt` on your computer.

## Information sent to other services

To show radar, maps and warnings, HookEcho downloads data from public services. Like any internet request, each service can see your **IP address** and the request itself. HookEcho identifies itself to them as "HookEcho" with its version number. HookEcho has no control over these services; their own privacy policies apply.

| Service | Why | What the request reveals |
|---|---|---|
| NOAA radar and GOES lightning data on Amazon Web Services | Radar scans and lightning | Which radar site you are viewing |
| National Weather Service (api.weather.gov) | Warnings for your location and saved places | **The latitude and longitude of your location and saved places** (needed to find warnings there) |
| NOAA Storm Prediction Center (spc.noaa.gov) | Storm reports and outlooks | Nothing beyond the request |
| Map tile provider you choose (OpenStreetMap, OpenTopoMap, USGS, CARTO or Google) | The map under the radar | The map area you are looking at. For CARTO or Google, your own key |
| Open-Meteo geocoding | Only when you press **Search** for a city not in the built-in list | The place name you typed |

The built-in list of about 34,000 US places works without internet; typing a city sends nothing unless you press **Search**.

If you use a Google map style, your use of Google tiles is also governed by Google's terms and privacy policy, and Google may charge your Google Cloud account.

## Notifications and alarms

Desktop notifications go through your computer's own notification system. The spoken warning is produced on your computer. Nothing is sent anywhere for these.

## Children

HookEcho does not knowingly collect information from anyone, including children under 13.

## Changes

If this policy changes, the new version will be published with the program and on the project page, with a new "last updated" date.

## Contact

Questions about this policy: [your email or the project's GitHub issues page].
