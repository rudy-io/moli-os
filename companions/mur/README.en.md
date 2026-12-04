# Moli on the wall

[Français](README.md)

A touch screen on the wall that shows Moli alone, full screen: a Raspberry Pi behind a touch
monitor. The Pi only displays; everything runs on the Moli server. Android tablets already
have the app's wall tablet mode (System › Tablet).

`install.sh` sets up console autologin, a minimal labwc session that keeps the browser open
full screen on Moli, touch input (browser zoom and swipe-back off, the page keeps its own
gestures), screen brightness by time of day over HDMI (DDC/CI; the screen dims at night but
never turns off), and Wi-Fi without power saving.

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
hours), applied at next boot; brightness is re-read every 5 minutes.

**Verified**: `install.sh` end to end in a fresh Debian 13 (packages, settings, re-run,
day/night brightness switch, with `systemctl` and `ddcutil` stubbed); shellcheck. **Not yet
verified on a real Pi**: the graphical session, touch, rotation, DDC/CI over the Pi's HDMI,
the cursor.

**Next** (in the dashboard, so for Android tablets too): a "Wall" page readable from across
the room (family day, week and month, a colour per person, weather, groceries); online
calendars by their secret iCal address, refreshed every few minutes; a family drawing board;
a screensaver with home photos and the day's journal; a "Parchment" skin for the 2D plan
(ink on old paper, candles for lights, footsteps where a motion sensor sees someone); room
wake-up on motion; voice on the wall later.
