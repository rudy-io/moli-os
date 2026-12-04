# Cache caméra optionnel / Optional camera cache

FR : ce service local fournit au maximum trois images, sans flux vidéo vers la TV.
Les caméras alimentées utilisent Frigate à la demande ; les caméras sur batterie
utilisent uniquement un événement d'un hub compatible, après vérification de leur
identité et de leur état éveillé. Lire le flux TV ne déclenche jamais une capture
sur batterie. Une caméra endormie n'est pas réveillée.

EN: local service serving up to three images, with no video stream to the TV.
Powered cameras use on-demand Frigate snapshots. Battery cameras use compatible
hub events only, checking camera identity and awake state before capture. Reading
the TV feed never triggers a battery snapshot or wakes a sleeping camera.

Install Python 3.12 and `pip install -r requirements.txt`. Copy the synthetic
`../examples/cameras.json` to your own configuration location, set the exact bind
address and `allowedClients` IPs, then run:

```sh
python cache.py --config /runtime/cameras.json --data /private/camera-cache
```

`live` entries require a Frigate `source` name and a `frigate` HTTP origin. This
mode needs no hub or camera credentials. Requests stop after TV demand expires;
unchanged JPEG bytes retain their original timestamp. Never map a battery camera
to `live`: Frigate itself must also be configured not to keep it awake.

For `event` entries supply the hub camera `uid`, `hubHost` and `hubPin` (SHA-256
certificate digest), plus `MOLI_CAMERA_USERNAME` and `MOLI_CAMERA_PASSWORD` through
your runtime secret manager. No sample identifiers or passwords are included.
The pin is checked before sending credentials. A new passage is required after
startup/reconnection; a cooldown limits captures. Cached images survive outages.
Support is limited to the hub protocol implemented in `Hub`, not every camera brand.

`/cameras.json` lists cached images, `/images/<id>.jpg?revision=<timestamp>` serves
the exact cached revision, `/health` reports collector health. Only explicitly
allowed client addresses can read them. The service uses plain HTTP on a trusted
LAN: restrict its firewall, never expose it to the Internet, and do not forward
arbitrary proxy client headers. Cached JPEGs are private, unencrypted files; place
the cache on an access-controlled/encrypted volume. Only synthetic tests are shipped.

Test: `python -m unittest -q`. Rollback: stop the service and remove the optional
`cameras` setting on the TV; keep cached files if needed. No camera firmware,
recording, motion rule or existing Frigate configuration is modified by this app.

FR : pour revenir en arrière, arrêter ce service et retirer sa configuration de
la TV. Les images du cache restent privées et doivent être protégées sur disque.
