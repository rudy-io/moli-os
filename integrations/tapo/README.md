# TP-Link Tapo

- KLAP v2 en HTTP local ; la session est vérifiée octet par octet contre python-kasa (avec un
  condensé factice). Le secret est le condensé `auth_hash`, jamais le mot de passe.
- Pas de fixture : les tests lisent des réponses écrites dans le code (`get_device_info`, et pour
  la mesure `component_nego` et `get_energy_usage`).
- Cibles : l'ampoule L530 (pas encore vue répondre en vrai) ; la prise KP125M (lecture et relais
  vérifiés, mesure d'après python-kasa, pas encore lue en vrai).
- Mesure : `power` (W), `energy_today` et `energy_month` (kWh), seulement pour une prise qui liste
  `energy_monitoring`. Pas de compteur à vie : le protocole SMART n'en donne pas.
- Reste : autres ampoules et prises non vérifiées ; identité de repli = l'adresse `host`.
