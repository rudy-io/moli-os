# Server contract / Contrat serveur

Native gateway: GET only, origin from local configuration, no redirects,
foreign hosts, arbitrary paths/queries or command bridge. Deadline and size
limits apply. No transcript or audio address reaches JavaScript.

GET routes: `/api/plan`, `/api/home`, `/api/devices`, `/api/energy`,
`/api/energy/series?step=hour`, `/api/weather/map`, `/api/weather/forecast`,
`/api/weather/planes`, `/api/weather/land/{z}/{x}/{y}.png`.
Missing optional weather data stays empty.

Aircraft positions come from [adsb.lol](https://www.adsb.lol/docs/open-data/api),
under ODbL 1.0, through the Moli server only. Public keyless mode refreshes about
every three minutes; positions are a periodically refreshed snapshot, not live
tracking. Route enrichment, when available, comes from [adsbdb](https://www.adsbdb.com/)
and remains in server memory. No real aircraft data is bundled with the app.
FR : avions adsb.lol, licence ODbL 1.0, fraîcheur d’environ trois minutes en mode
public sans clé. Le client ne contacte jamais directement ces fournisseurs.

Native `/api/events` SSE: `snapshot.devices`, public `notice`, `availability`,
`device_removed`, configured satellite `state` (`idle`, `listening`, `thinking`,
`speaking`). Optional events safely ignored when absent:

- `voice_visual`: `device`, `clip`, `phase` (`audio`, `playing`, `stopped`), `ts`,
  `offset_ms`, `step_ms=40`, `levels` (at most 256 integers 0–255), `complete`.
  Clip max two minutes; fresh timestamp; configured outputs only.
- `mascot_appearance`: `outfit` (`classic`, `christmas`), `accent`
  (`amber`, `blue`, `mint`, `rose`).
- `mascot_action`: `id`, `action` (`flip`, `wave`, `dance`), `ts`.
  Freshness and replay checks prevent delayed actions after reconnect.

La voix et les gestes ne jouent que dans le vrai économiseur Android ; l’aperçu
n’écoute pas les conversations. La démo produit ses propres gestes fictifs.
Le serveur filtre les droits avant publication du flux SSE. Commandes et garde
restent entièrement dans Moli OS.
