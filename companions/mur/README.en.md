# Moli on the wall

[Français](README.md)

A touch screen on the wall that shows Moli alone, full screen: a Raspberry Pi behind a touch
monitor. The Pi only displays; everything runs on the Moli server. Android tablets already
have the app's wall tablet mode (System › Tablet).

`install.sh` sets up console autologin, a minimal labwc session that keeps the browser open
full screen on Moli, touch input (browser zoom and swipe-back off, the page keeps its own
gestures), screen brightness over HDMI (DDC/CI) following the room's light when Moli knows a light
sensor there, else the time of day (the screen dims in the dark but never turns off), sleep when nobody is in the room (`PRESENCE_SENSOR`, a Moli presence point, and
`SLEEP_AFTER` minutes: the page turns black and the backlight goes to 0, back at the first
presence or touch; the picture is never cut, as a screen without signal reconnects and
wakes by itself), and Wi-Fi without power saving. The home page may change with the hour:
`?accueil=calendrier,10h:energie,17h:calendrier&retour=5`.

**Hardware**: Raspberry Pi 4 (2 GB or more) or 5; an HDMI touch monitor whose touch goes
over USB (any HDMI screen and a USB mouse work for a first try); micro-HDMI to HDMI cable,
USB cable to the monitor's touch port, official Pi power supply.

**Install**: flash *Raspberry Pi OS Lite (64-bit)* with Raspberry Pi Imager (hostname, user,
home Wi-Fi, SSH by public key), boot, then from a computer at home:

```sh
scp -r companions/mur <user>@moli-mur.local:~/mur
ssh <user>@moli-mur.local 'sh ~/mur/install.sh http://<moli-server>:8790 && sudo reboot'
```

**Settings**: `/etc/moli-mur.conf` (Moli address, `ROTATION`, day and night brightness and
hours, `LIGHT_SENSOR`: a Moli point such as `z2m:0x…/illuminance`), applied at next boot;
brightness is re-read every minute.

**Power**: use the official Pi power supply (5.1 V 3 A for a Pi 4). A phone charger
under-volts as soon as the browser works and can reboot the Pi mid-install. If the Pi does
not join Wi-Fi on first boot, plug Ethernet and run `sudo nmcli device wifi connect <ssid>
--ask`: on Raspberry Pi OS Trixie a hand-written `network-config` is read but not applied.

**Verified** on a Raspberry Pi 4 (4 GB, Raspberry Pi OS Lite Trixie 64-bit): install and
re-run, autostart, Moli full screen at 1080p (screen captured with `grim`), browser reopened
after closing, no translate prompt, brightness timer active; also in a fresh Debian 13
(day/night switch with `ddcutil` stubbed); shellcheck. **Not yet verified**: touch,
rotation, DDC/CI over the Pi's HDMI, the cursor.

**Next** (in the dashboard, so for Android tablets too): a "Wall" page readable from across
the room (family day, week and month, a colour per person, weather, groceries); online
calendars by their secret iCal address, refreshed every few minutes; a family drawing board;
a screensaver with home photos and the day's journal; a "Parchment" skin for the 2D plan
(ink on old paper, candles for lights, footsteps where a motion sensor sees someone); room
wake-up on motion; voice on the wall later.
