# Moli OS

Agent-native, ultra-light home automation, written in Rust. [Version française](README.fr.md).

Home Assistant was designed for a human clicking through a UI. Moli OS is designed for
agents (Claude Code, Codex, any model behind an API) to configure, operate, debug and
eventually **write the drivers**, while never sitting in the real-time control loop. The
binary is fully deterministic.

Moli started as one family's home automation, built with AI agents, and is shared as it is:
free to use, change and redistribute (Apache-2.0). No support is promised; issues and pull
requests are welcome ([`CONTRIBUTING.md`](CONTRIBUTING.md)). The interface speaks French and
English.

Measured on the author's house (139 devices, 928 values), in its container
(details and history: [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md)):

| | Moli OS (2026-11-27) | Home Assistant (2026-10-04, same house) |
|---|---|---|
| Memory (anonymous pages of the container) | 29 MiB (45 MiB RSS), just after a start | 2.1 GiB |
| CPU | about 1 %, with 5 dashboards open | 1.5 % at rest |
| Image | 22.7 MB (`FROM scratch`) | 2.4 GB |

On that house the memory grows with uptime (about 115 MiB after a week): being looked into,
see [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md).

## What's in it

- **Hub**: typed values with units, stable identities (never derived from names), labels
  (name/room) kept apart from identity, live event bus, supervised drivers (a panicking
  driver is restarted with backoff, the core never goes down), journal of every write,
  last-known-state cache restored with its original age, encrypted secret store, a guard
  that holds agent commands in protected rooms, quiet hours and protected devices for a human.
- **66 integrations** (`integrations/`), each one opt-in, one `[[driver]]` line in
  `moli.toml`; a house only sees the pages of what it has:
  - *radio and local protocols*: native Zigbee (EZSP coordinator), Zigbee2MQTT, Matter,
    Z-Wave (through Z-Wave JS UI), RFXCOM, ESPHome;
  - *lights and plugs*: Hue, IKEA Dirigera, LIFX, WiZ, Govee, WLED, Tapo, Kasa, Meross,
    Shelly, Tuya (local, gateways, robot vacuums), Valetudo robot vacuums;
  - *heating and climate*: room thermostats, radiator valves, boiler relay, Viessmann ViCare,
    Daikin, Airzone, MELCloud, Voltalis, heat pump page;
  - *shutters and security*: Somfy TaHoma (Overkiz), alarm (modes, sensors, delays, Tuya
    panels), Reolink, Frigate (live view, past events, clips, zones);
  - *energy*: Linky (local TIC or Enedis), GRDF Gazpar, Tempo and per-kWh price history,
    Shelly EM, Meross EM06, solar inverters (Solarman, Deye, TSUN, ZCS, Solis, IzyPower),
    home batteries (Jackery), Solcast forecasts, ENGIE Belgium;
  - *media and voice*: Sonos, Amazon Echo, AirPlay, Philips, Android TV and Apple TV,
    ESPHome voice satellites;
  - *printers*: Bambu Lab, Klipper / Moonraker, IPP;
  - *network and servers*: UPnP routers, Freebox, Synology, Proxmox VE;
  - *people and everyday life*: phones and presence, calendars and public holidays,
    Telegram, Pushover, waste collection (RecycleApp), weather (Open-Meteo, measured or
    forecast), pool (iopool), vehicles;
  - *bridges*: Home Assistant (to migrate step by step), a demo house that needs no hardware.
- **Dashboard** (Svelte 5) embedded in the binary: home, rooms, outdoors, heating, energy
  and solar, alarm, cameras, 3D printing, servers, a live floor plan in 2D and 3D; themes
  and a menu set per screen; devices added from the dashboard by their address.
- **Moli, the assistant**: conversation (text or voice) with an OpenAI-compatible model or
  the house's own model, acting under the guard; can hand long requests to a local agent.
- **Automations**: graphs drawn in a visual editor or by Moli, run by a deterministic engine,
  never active until a human validates the exact version.
- **Mobile app** (`mobile/`, Expo): the dashboard, notifications, the phone as a sensor.
- **Android companions**: [Moli TV](companions/tv/README.en.md), a read-only
  screensaver with photos, floor plan, energy and voice animation; [Moli Auto](companions/auto/README.md),
  a configurable car launcher with vehicle telemetry and explicitly shared house controls.
  Both start without household data and include an offline synthetic demo.
- **Moli on the wall** ([companions/mur](companions/mur/README.en.md)): a Raspberry Pi behind a
  touch monitor, showing Moli full screen and dimming at night.
- **Surfaces**, one port: REST, server-sent events, **MCP** (streamable HTTP, and a
  read-only `/mcp/readonly`). Host allowlist on every route.

To see everything without any device: the demo villa (118 simulated devices, a floor plan,
automations, a year of energy), `docker compose -f demo/villa/compose.yaml up --build`, see
[`demo/villa/`](demo/villa/README.md).

## Run

```sh
git clone https://github.com/rudy-io/moli-os && cd moli-os
mkdir -p data && sudo chown 1000:1000 data   # the image runs as 1000:1000
docker compose up -d --build
docker compose logs moli-os                  # the installation code, at first start
```

Open `http://<host>:8790`, choose the language, type the installation code and choose the
house's code. Then add your devices in `data/moli.toml` (one `[[driver]]` per integration).
Guide (in French): [`docs/components/installation.md`](docs/components/installation.md).

**With an agent**: open this repository in Claude Code and ask it to install Moli: the
`installer-moli` skill (`.claude/skills/`) walks you through it, your codes and secrets
always typed by you. Other agents read [`AGENTS.md`](AGENTS.md). Once running, point an
agent at `http://<host>:8790/mcp`, or at `…/mcp/readonly` if it only needs to look
(recommended: the server refuses writes there).

## Develop

No local Rust toolchain needed: see `AGENTS.md`. Architecture: [`docs/`](docs/README.md).

## Contributors

Since the code was opened in October 2026, most of the new integrations and pages came from
outside: thank you to machenzy, sylvolt, Hogun974, Gjiae, MaTa31, neopheus, AlexWattier,
theomarie, plopoyop, Roddygithub, lepirlouit, ddcq, Odinouf, boubaiwatta, Lib-LOCALE,
NeoSlugman, Foncekar, dbrchrd, gaaaork, Damso13-ux, rahu-dynapps and Domoteek. The full list
is on [GitHub](https://github.com/rudy-io/moli-os/graphs/contributors).

## Credits

Moli OS is an independent implementation: it contains no code from the projects below. It owes
them protocol knowledge, interoperability cross-checks or data.

- Home Assistant: the home Moli OS was built beside; the import tools read an existing installation.
- tinytuya and localtuya: the Tuya local protocol; frames cross-checked against their output.
- python-kasa: the TP-Link KLAP session, cross-checked against its output.
- pydaikin, meross_lan / MerossIot, ha-bambulab, androidtvremote2: protocol documentation.
- Zigbee2MQTT, Z-Wave JS UI, rfxcom2mqtt, Frigate, Moonraker: their documented APIs.
- Powercalc: measured light power profiles (see `NOTICE`).
- Weather data by [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0).

Product names are trademarks of their respective owners. Moli OS is not affiliated with or
endorsed by them, nor by the Home Assistant project.

License: Apache-2.0 (`LICENSE`, `NOTICE`).
