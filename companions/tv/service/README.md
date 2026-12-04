# Service photo optionnel / Optional photo service

FR : sélection explicite de photos Google Photos Picker, gestion via Cloudflare Access,
cache AES-GCM et flux TV en lecture seule signé ECDSA P-256. Aucun compte, projet
Google, domaine ou sélection n'est fourni. Sans ce service, le tableau TV fonctionne
avec des photos locales ou sans photos. Il ne parcourt jamais toute la photothèque.

EN: explicit Google Photos Picker selections, Cloudflare Access management, encrypted
AES-GCM cache and read-only ECDSA P-256 signed TV feed. No Google account, project,
domain or photo selection is included. The TV can work without this service, using
local photos or no photos. It never crawls an entire photo library.

## Runtime configuration

Install Python 3.12 and `pip install -r requirements.txt`; run `python -m moli_picker`.
Use a single process/writer for each state directory. Supply configuration through
your service manager or secret manager. Never commit credentials or environment files.

| Variable | Meaning / sens |
| --- | --- |
| `MOLI_PUBLIC_ORIGIN` | HTTPS management origin without path or port, e.g. `https://photos.example.org` |
| `MOLI_ACCESS_ISSUER` | Your Cloudflare Access issuer, `https://TEAM.cloudflareaccess.com` |
| `MOLI_ACCESS_AUDIENCE` | Your Access application's audience |
| `MOLI_CACHE_KEY` | Secret: base64 of 32 random bytes; retain securely to recover the encrypted cache |
| `MOLI_STATE_DIR` | Persistent private encrypted cache directory, default `/data` |
| `MOLI_PHOTO_SOURCES` | JSON mapping 1–8 stable IDs to display labels, e.g. `{"album":"Shared album"}` |
| `MOLI_GOOGLE_CLIENT_ID` / `MOLI_GOOGLE_CLIENT_SECRET` | Your optional OAuth client; without it Google import stays disabled |
| `MOLI_TV_PUBLIC_KEYS` | JSON array of base64 DER P-256 public keys exported by your TV |
| `MOLI_TLS_CERT` / `MOLI_TLS_KEY` | Runtime paths to the TV listener's TLS certificate and private key |
| `MOLI_RUNTIME_SECRETS_FILE` | Optional secret-manager mounted tmpfs JSON, containing only `MOLI_CACHE_KEY` and/or `MOLI_GOOGLE_CLIENT_SECRET`; never a file in this repository |

The management listener binds **127.0.0.1:8793**. Route only `/tv-photos` and its
children through your authenticated Access proxy; it validates JWT issuer/audience
and same-origin writes itself. OAuth callback:
`https://photos.example.org/tv-photos/oauth/callback`. Configure this exact URI in
your own Google project. No registration or Google request is needed to run tests.

The TV listener binds **0.0.0.0:8792 with TLS**, verifies signed requests and rejects
replays. Restrict its firewall to the intended TVs. Configure the matching certificate
SHA-256 pin and TV public key as described in the companion README. A TV key grants
photo reading only, never management access. Provision the TV key with
`adb shell am broadcast -n org.moli.tv/.PhotoKeyProvisionReceiver -a org.moli.tv.PROVISION_PHOTO_KEY`.
For debug builds, read the public key using `adb exec-out run-as org.moli.tv cat files/photo-device-public.der`
and base64-encode its binary bytes into the service's public key list. The private
key stays in Android Keystore. Place a `files/photo-service.json` in TV private
storage using debug `run-as`, containing `baseUrl` (HTTPS origin of port 8792),
`certificateSha256` (64 hex digits of your TLS certificate's DER SHA-256), and
`manageUrl` (your `/tv-photos/` HTTPS management URL). These are public configuration
values, not credentials. The certificate must also match the hostname in `baseUrl`;
pinning never disables hostname verification. A graphical production provisioner
is not included yet. Do not expose the plaintext management
listener publicly or use it without the Access gateway.

Sources are claimed by the authenticated user who connects them. IDs are stable
storage keys: rename labels freely; changing IDs requires a separate data directory.
Each source is independently selected and disconnected. Imported photos are bounded,
decoded/re-encoded to strip metadata and stored encrypted; short-lived Google media
URLs and OAuth tokens are never sent to the TV. Local TV copies remain available
when this service is unavailable. Disconnect does not retroactively erase exported
copies, backups or other devices.

Tests: install `pip install --require-hashes -r requirements-dev.txt`, then run
`python -m pytest -q`. The development lock includes all transitive dependencies
and hashes. Regenerate it with
`uv pip compile requirements-dev.in --universal --python-version 3.12 --generate-hashes --no-header --output-file requirements-dev.txt`.
It constrains runtime versions to `requirements.txt`.

Rollback: stop this optional process and disable the
TV remote photo configuration; keep the encrypted directory and its key for recovery.
Do not delete an existing cache as part of an upgrade. To revoke a TV, remove its
public key and restart the service. Back up the key separately from encrypted data.

FR : les identifiants de sources restent stables. Pour revenir en arrière, arrêter
le service et désactiver son flux sur la TV ; conserver le cache chiffré et sa clé.
La révocation retire la clé publique de la TV, puis redémarre le service.
