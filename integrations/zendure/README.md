# Zendure

- Un appareil « Zendure SolarFlow » lu en local par l'API zenSDK (`GET /properties/report`) :
  niveau de charge, puissances (solaire, réseau, maison, charge/décharge), température, tension,
  SOC par batterie, et les réglages (limites de charge/décharge, bornes SOC).
- Points pilotables (écriture `POST /properties/write`, corps `{"sn": …, "properties": {…}}`) :
  `output_limit` (W, décharge), `input_limit` (W, charge), `soc_set` (%, cible max) et `min_soc`
  (%, plancher). Les ordres sont bornés par le hub (min/max du point).
- Pas de clé : l'API locale n'est pas authentifiée. Elle doit être **activée** sur l'appareil
  (ajouter HEMS dans l'application Zendure, sous EN 18031 elle est désactivée par défaut).
- `host` = l'adresse du SolarFlow sur le réseau (visible en mDNS `_zendure._tcp`).
- Le pilotage a été essayé sur un vrai SolarFlow 1600 AC+ : un `output_limit` envoyé par
  `POST /properties/write` est bien accepté (`{"ok": true}`). Les trois autres points (`input_limit`,
  `soc_set`, `min_soc`) empruntent le même chemin mais n'ont pas été vérifiés un par un.
