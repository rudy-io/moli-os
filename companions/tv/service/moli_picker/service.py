"""OAuth, bounded Google requests and durable per-source import jobs."""
import asyncio
import base64
import hashlib
import io
import json
import re
import secrets
import time
import warnings
from datetime import datetime
from urllib.parse import quote, urlencode, urlsplit

import httpx
from PIL import Image, ImageOps, UnidentifiedImageError

from .security import AuthError, media_url
from .store import EncryptedStore, MAX_IMAGE, MAX_ITEMS, StoreError, make_catalog

SCOPE = "https://www.googleapis.com/auth/photospicker.mediaitems.readonly"
API = "https://photospicker.googleapis.com/v1"
TOKEN = "https://oauth2.googleapis.com/token"
ACTIVE = ("picking", "importing")


class FlowError(Exception):
    pass


def display_jpeg(data):
    try:
        with warnings.catch_warnings():
            warnings.simplefilter("error", Image.DecompressionBombWarning)
            with Image.open(io.BytesIO(data)) as source:
                if source.width * source.height > 40_000_000 or getattr(source, "n_frames", 1) != 1:
                    raise FlowError("invalid_image")
                image = ImageOps.exif_transpose(source)
                image.thumbnail((2048, 2048), Image.Resampling.LANCZOS)
                # Fresh RGB pixels remove EXIF, GPS, comments, profiles and thumbnails.
                clean = Image.new("RGB", image.size, "white")
                if "A" in image.getbands():
                    clean.paste(image.convert("RGB"), mask=image.getchannel("A"))
                else:
                    clean.paste(image.convert("RGB"))
                output = io.BytesIO()
                clean.save(output, "JPEG", quality=90, optimize=True)
                return output.getvalue()
    except (OSError, ValueError, UnidentifiedImageError, Image.DecompressionBombError, Image.DecompressionBombWarning):
        raise FlowError("invalid_image") from None


def duration(value):
    if not isinstance(value, str) or not re.fullmatch(r"\d+(?:\.\d{1,9})?s", value):
        raise FlowError("invalid_google_response")
    return float(value[:-1])


class PhotoService:
    def __init__(self, config, *, http=None, autostart=True):
        self.config = config
        self.sources = dict(config.sources)
        self.store = EncryptedStore(config.state_dir, config.cache_key, sources=self.sources)
        self.http = http or httpx.AsyncClient(timeout=httpx.Timeout(20, connect=10), follow_redirects=False,
                                            limits=httpx.Limits(max_connections=4, max_keepalive_connections=2), trust_env=False)
        self.owns_http = http is None
        self.autostart = autostart
        self.source_locks = {name: asyncio.Lock() for name in self.sources}
        self.token_locks = {name: asyncio.Lock() for name in self.sources}
        self.jobs = {}
        self.closing = False
        self.import_lock = asyncio.Lock()

    async def start(self):
        if self.config.google_ready:
            for name, source in self.store.snapshot()["sources"].items():
                if source.get("task") and source["task"]["phase"] in ACTIVE:
                    self.spawn(name)

    async def close(self):
        self.closing = True
        for task in self.jobs.values():
            task.cancel()
        await asyncio.gather(*self.jobs.values(), return_exceptions=True)
        if self.owns_http:
            await self.http.aclose()

    def spawn(self, name):
        if self.autostart and not self.closing and (name not in self.jobs or self.jobs[name].done()):
            session = (self._source(name).get("task") or {}).get("session")
            self.jobs[name] = asyncio.create_task(self.run_source(name), name="photo-import")
            self.jobs[name].add_done_callback(lambda job: self._finished(name, session, job))

    def _finished(self, name, session, job):
        if self.jobs.get(name) is job:
            self.jobs.pop(name)
            task = self._source(name).get("task")
            if task and task["phase"] in ACTIVE and task.get("session") != session:
                self.spawn(name)

    def _source(self, name, subject=None):
        if name not in self.sources:
            raise FlowError("unknown_source")
        source = self.store.snapshot()["sources"][name]
        if subject is not None and source.get("owner") not in (None, subject):
            raise FlowError("source_owned_by_other_user")
        return source

    def _require_google(self):
        if not self.config.google_ready:
            raise FlowError("google_not_configured")

    async def _request(self, method, url, *, limit=1024 * 1024, **kwargs):
        try:
            async with asyncio.timeout(45):
                async with self.http.stream(method, url, timeout=20, follow_redirects=False, **kwargs) as response:
                    if response.status_code < 200 or response.status_code >= 300:
                        if response.status_code in (400, 401) and url == TOKEN:
                            raise FlowError("google_authorization_required")
                        if response.status_code == 401:
                            raise FlowError("google_token_expired")
                        if response.status_code == 429:
                            raise FlowError("google_rate_limited")
                        raise FlowError("google_request_failed")
                    length = response.headers.get("content-length")
                    if length and (not length.isdecimal() or int(length) > limit):
                        raise FlowError("google_response_too_large")
                    body = bytearray()
                    async for chunk in response.aiter_bytes():
                        body.extend(chunk)
                        if len(body) > limit:
                            raise FlowError("google_response_too_large")
                    return bytes(body)
        except (httpx.HTTPError, TimeoutError):
            raise FlowError("google_unavailable") from None

    async def _json(self, method, url, **kwargs):
        try:
            result = json.loads(await self._request(method, url, **kwargs))
            if not isinstance(result, dict):
                raise ValueError()
            return result
        except (ValueError, TypeError):
            raise FlowError("invalid_google_response") from None

    def _tokens(self, response, previous=None):
        token, refresh = response.get("access_token"), response.get("refresh_token") or (previous or {}).get("refresh_token")
        if (not isinstance(token, str) or not 1 <= len(token) <= 8192 or not isinstance(refresh, str) or not 1 <= len(refresh) <= 8192
                or str(response.get("token_type", "")).lower() != "bearer"):
            raise FlowError("google_authorization_required")
        if "scope" in response and SCOPE not in str(response["scope"]).split():
            raise FlowError("google_authorization_required")
        try:
            expiry = int(response["expires_in"])
            if not 1 <= expiry <= 86400:
                raise ValueError()
        except (KeyError, TypeError, ValueError):
            raise FlowError("invalid_google_response") from None
        return {"access_token": token, "refresh_token": refresh, "expires_at": time.time() + expiry}

    async def access_token(self, name, force=False):
        self._require_google()
        async with self.token_locks[name]:
            tokens = self._source(name)["tokens"]
            if not tokens.get("refresh_token"):
                raise FlowError("google_authorization_required")
            if not force and tokens.get("expires_at", 0) > time.time() + 60:
                return tokens["access_token"]
            response = await self._json("POST", TOKEN, data={"grant_type": "refresh_token", "refresh_token": tokens["refresh_token"],
                                        "client_id": self.config.google_client_id, "client_secret": self.config.google_client_secret})
            updated = self._tokens(response, tokens)
            self.store.update(lambda state: state["sources"][name].update(tokens=updated))
            return updated["access_token"]

    async def _google(self, name, method, path, **kwargs):
        for attempt in range(2):
            token = await self.access_token(name, force=attempt == 1)
            try:
                return await self._json(method, API + path, headers={"Authorization": "Bearer " + token}, **kwargs)
            except FlowError as error:
                if str(error) != "google_token_expired" or attempt:
                    raise

    async def begin_oauth(self, name, subject):
        self._require_google()
        async with self.source_locks.get(name, asyncio.Lock()):
            source = self._source(name, subject)
            if source.get("task") and source["task"]["phase"] in ACTIVE:
                raise FlowError("selection_in_progress")
            state, verifier = secrets.token_urlsafe(32), secrets.token_urlsafe(48)
            digest = hashlib.sha256(state.encode()).hexdigest()
            def remember(data):
                data["oauth"] = {key: value for key, value in data["oauth"].items() if value["expires"] > time.time() and value["source"] != name}
                if len(data["oauth"]) >= 16:
                    raise FlowError("too_many_connections")
                data["oauth"][digest] = {"source": name, "subject": subject, "verifier": verifier, "expires": time.time() + 600}
            self.store.update(remember)
            challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
            return "https://accounts.google.com/o/oauth2/v2/auth?" + urlencode({"client_id": self.config.google_client_id,
                "redirect_uri": self.config.callback_uri, "response_type": "code", "scope": SCOPE,
                "access_type": "offline", "prompt": "consent select_account", "state": state,
                "code_challenge": challenge, "code_challenge_method": "S256"})

    async def finish_oauth(self, state, subject, code):
        self._require_google()
        if not isinstance(state, str) or not 32 <= len(state) <= 128 or not isinstance(code, str) or not 1 <= len(code) <= 4096:
            raise FlowError("invalid_oauth_state")
        digest = hashlib.sha256(state.encode()).hexdigest()
        pending = self.store.snapshot()["oauth"].get(digest)
        if not pending or pending["subject"] != subject or pending["expires"] <= time.time():
            raise FlowError("invalid_oauth_state")
        name = pending["source"]
        async with self.source_locks[name]:
            source = self._source(name, subject)
            if source.get("task") and source["task"]["phase"] in ACTIVE:
                raise FlowError("selection_in_progress")
            def consume(data):
                current = data["oauth"].pop(digest, None)
                if not current or current["subject"] != subject or current["expires"] <= time.time():
                    raise FlowError("invalid_oauth_state")
            self.store.update(consume)
            response = await self._json("POST", TOKEN, data={"grant_type": "authorization_code", "code": code,
                "redirect_uri": self.config.callback_uri, "client_id": self.config.google_client_id,
                "client_secret": self.config.google_client_secret, "code_verifier": pending["verifier"]})
            tokens = self._tokens(response)
            # A refresh already in flight must finish before replacing this account.
            async with self.token_locks[name]:
                self.store.update(lambda data: data["sources"][name].update(owner=subject, tokens=tokens))
        return name

    def _polling(self, response, task=None):
        now = time.time()
        config = response.get("pollingConfig", {})
        interval, timeout = duration(config.get("pollInterval", "5s")), duration(config.get("timeoutIn", "0s"))
        if not 0 < interval <= 86400 or timeout <= 0:
            raise FlowError("selection_expired")
        expiry = (task or {}).get("expires", now + 86400)
        if response.get("expireTime"):
            try:
                expiry = min(expiry, datetime.fromisoformat(response["expireTime"].replace("Z", "+00:00")).timestamp())
            except (ValueError, TypeError):
                raise FlowError("invalid_google_response") from None
        deadline = min((task or {}).get("deadline", now + 3600), now + timeout, expiry)
        if deadline <= now:
            raise FlowError("selection_expired")
        return {"expires": expiry, "deadline": deadline, "interval": interval, "next_poll": now + interval}

    async def start_selection(self, name, subject):
        self._require_google()
        async with self.source_locks.get(name, asyncio.Lock()):
            source = self._source(name, subject)
            if source.get("owner") != subject or not source.get("tokens"):
                raise FlowError("google_authorization_required")
            if source.get("task") and source["task"]["phase"] in ACTIVE:
                self.spawn(name)
                return
            response = await self._google(name, "POST", "/sessions", json={"pickingConfig": {"maxItemCount": "200"}})
            session, uri = response.get("id"), response.get("pickerUri")
            if not isinstance(session, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,512}", session):
                raise FlowError("invalid_google_response")
            if not isinstance(uri, str) or len(uri) > 4096:
                raise FlowError("invalid_google_response")
            parsed = urlsplit(uri)
            if parsed.scheme != "https" or parsed.netloc != "photos.google.com" or parsed.username or parsed.fragment:
                raise FlowError("invalid_google_response")
            task = {"phase": "picking", "session": session, "picker_uri": uri, "count": 0, **self._polling(response)}
            self.store.update(lambda state: state["sources"][name].update(task=task))
            self.spawn(name)

    def _update_task(self, name, expected_session=None, **changes):
        def update(state):
            task = state["sources"][name]["task"]
            if task and (expected_session is None or task.get("session") == expected_session):
                task.update(changes)
        self.store.update(update)

    async def run_source(self, name):
        session = (self._source(name).get("task") or {}).get("session")
        try:
            while True:
                task = self._source(name).get("task")
                if not task or task["phase"] not in ACTIVE:
                    return
                if task["phase"] == "importing":
                    break
                if time.time() >= task["deadline"]:
                    raise FlowError("selection_expired")
                await asyncio.sleep(max(0, min(task["next_poll"], task["deadline"]) - time.time()))
                if time.time() >= task["deadline"]:
                    raise FlowError("selection_expired")
                response = await self._google(name, "GET", "/sessions/" + quote(task["session"], safe=""))
                if response.get("mediaItemsSet") is True:
                    self._update_task(name, phase="importing", count=0)
                    break
                self._update_task(name, **self._polling(response, task))
            # At most one image decode/encode pipeline on the household host.
            async with self.import_lock:
                task = self._source(name)["task"]
                if time.time() >= task["expires"]:
                    raise FlowError("selection_expired")
                async with asyncio.timeout(1200):
                    files = await self._import(name, task)
                def publish(state):
                    source = state["sources"][name]
                    source["files"] = files
                    source["task"] = {"phase": "complete", "session": task["session"], "count": len(files), "finished_at": time.time()}
                self.store.update(publish)
            # Google session cleanup is best effort AFTER the durable publication.
            try:
                await self._google(name, "DELETE", "/sessions/" + quote(task["session"], safe=""))
            except Exception:
                pass
        except asyncio.CancelledError:
            raise
        except (FlowError, StoreError, AuthError, TimeoutError) as error:
            safe = str(error) if isinstance(error, (FlowError, StoreError, AuthError)) else "transfer_timeout"
            try:
                self._update_task(name, expected_session=session, phase="error", error=safe, picker_uri=None)
            except StoreError:
                pass
        except Exception:
            # Never emit exception strings: http exceptions can embed private URLs.
            try:
                self._update_task(name, expected_session=session, phase="error", error="transfer_failed", picker_uri=None)
            except StoreError:
                pass

    async def _import(self, name, task):
        items, pages, seen = [], set(), set()
        page = None
        for _ in range(20):
            params = {"sessionId": task["session"], "pageSize": "100"}
            if page:
                params["pageToken"] = page
            response = await self._google(name, "GET", "/mediaItems", params=params)
            batch = response.get("mediaItems", [])
            if not isinstance(batch, list) or len(batch) > 100 or len(items) + len(batch) > MAX_ITEMS:
                raise FlowError("invalid_google_response")
            items.extend(batch)
            page = response.get("nextPageToken")
            if not page:
                break
            if not isinstance(page, str) or len(page) > 4096 or page in pages:
                raise FlowError("invalid_google_pagination")
            pages.add(page)
        else:
            raise FlowError("too_many_google_pages")
        files = []
        for item in items:
            if time.time() >= task["expires"]:
                raise FlowError("selection_expired")
            if not isinstance(item, dict):
                raise FlowError("invalid_google_response")
            if item.get("type") == "VIDEO":
                continue
            media = item.get("mediaFile", {})
            if item.get("type") != "PHOTO" or not isinstance(media, dict) or not str(media.get("mimeType", "")).startswith("image/"):
                raise FlowError("invalid_google_response")
            url = media_url(media.get("baseUrl"))
            for attempt in range(2):
                token = await self.access_token(name, force=attempt == 1)
                try:
                    data = await self._request("GET", url, limit=MAX_IMAGE, headers={"Authorization": "Bearer " + token})
                    break
                except FlowError as error:
                    if str(error) != "google_token_expired" or attempt:
                        raise
            jpeg = await asyncio.to_thread(display_jpeg, data)
            file = await asyncio.to_thread(self.store.put_photo, jpeg)
            if file["name"] not in seen:
                files.append(file)
                seen.add(file["name"])
                self._update_task(name, count=len(files))
        if not files:
            raise FlowError("no_photos_selected")
        # Verify every immutable blob before switching the active source manifest.
        for file in files:
            await asyncio.to_thread(self.store.read_photo, file)
        return files

    def status(self, subject):
        snapshot = self.store.snapshot()
        sources = []
        for name, source in snapshot["sources"].items():
            allowed = source.get("owner") in (None, subject)
            task = source.get("task") or {}
            sources.append({"id": name, "label": self.sources[name], "allowed": allowed,
                "connected": bool(source.get("tokens")), "count": len(source["files"]), "phase": task.get("phase", "idle"),
                "imported": task.get("count", 0), "error": task.get("error") if allowed else None,
                "pickerUrl": task.get("picker_uri") if allowed and task.get("phase") == "picking" else None})
        return {"googleConfigured": self.config.google_ready, "pairedDevices": len(self.config.tv_public_keys),
                "photoCount": len(make_catalog(snapshot["sources"])["files"]), "sources": sources}
