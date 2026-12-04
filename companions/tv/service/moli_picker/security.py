"""Independent phone (Access JWT) and TV (pinned device key) authentication."""
import asyncio
import base64
import hashlib
import re
import time
from urllib.parse import urlsplit

import httpx
import jwt
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec


class AuthError(Exception):
    pass


def media_url(value):
    if not isinstance(value, str) or len(value) > 8192 or any(ord(c) < 33 for c in value) or "\\" in value:
        raise AuthError("invalid_media_url")
    parsed = urlsplit(value)
    if (parsed.scheme != "https" or not re.fullmatch(r"[a-z0-9.-]+\.googleusercontent\.com", parsed.netloc)
            or parsed.username or parsed.password or parsed.port or parsed.query or parsed.fragment or not parsed.path):
        raise AuthError("invalid_media_url")
    return value + "=w2048-h2048"


class AccessAuthenticator:
    def __init__(self, issuer, audience, http):
        self.issuer, self.audience, self.http = issuer, audience, http
        self.keys, self.expires, self.last_fetch = {}, 0, 0
        self.lock = asyncio.Lock()

    async def verify(self, token):
        try:
            if not token or len(token) > 16384:
                raise AuthError("access_required")
            header = jwt.get_unverified_header(token)
            if header.get("alg") != "RS256" or not isinstance(header.get("kid"), str):
                raise AuthError("invalid_access")
            kid = header["kid"]
            async with self.lock:
                now = time.time()
                if now >= self.expires or (kid not in self.keys and now - self.last_fetch >= 60):
                    self.last_fetch = now
                    async with self.http.stream("GET", self.issuer + "/cdn-cgi/access/certs", timeout=10, follow_redirects=False) as response:
                        if response.status_code != 200:
                            raise AuthError("access_unavailable")
                        body = bytearray()
                        async for chunk in response.aiter_bytes():
                            body.extend(chunk)
                            if len(body) > 128 * 1024:
                                raise AuthError("invalid_access_keys")
                    import json
                    data = json.loads(body)
                    if not isinstance(data.get("keys"), list) or len(data["keys"]) > 20:
                        raise AuthError("invalid_access_keys")
                    self.keys = {item["kid"]: jwt.algorithms.RSAAlgorithm.from_jwk(item) for item in data["keys"] if item.get("kty") == "RSA" and item.get("alg", "RS256") == "RS256"}
                    self.expires = now + 3600
            if kid not in self.keys:
                raise AuthError("invalid_access")
            payload = jwt.decode(token, self.keys[kid], algorithms=["RS256"], audience=self.audience, issuer=self.issuer,
                                 options={"require": ["exp", "iat", "sub", "iss", "aud"]})
            subject = payload["sub"]
            if not isinstance(subject, str) or not 1 <= len(subject) <= 256:
                raise AuthError("invalid_access")
            return subject
        except (jwt.PyJWTError, httpx.HTTPError, ValueError, KeyError, TypeError):
            raise AuthError("invalid_access") from None


class TvAuthenticator:
    def __init__(self, public_keys, store):
        self.keys, self.store = public_keys, store

    def verify(self, method, path, headers):
        try:
            stamp = headers.get("x-moli-timestamp", "")
            nonce = headers.get("x-moli-nonce", "")
            signature = headers.get("x-moli-signature", "")
            now = time.time()
            if method != "GET" or not re.fullmatch(r"[0-9]{10,12}", stamp) or abs(now - int(stamp)) > 120:
                raise AuthError("invalid_tv_auth")
            if not re.fullmatch(r"[A-Za-z0-9_-]{22}", nonce) or base64.urlsafe_b64encode(base64.urlsafe_b64decode(nonce + "==")).decode().rstrip("=") != nonce:
                raise AuthError("invalid_tv_auth")
            if not 80 <= len(signature) <= 104:
                raise AuthError("invalid_tv_auth")
            raw = base64.b64decode(signature, validate=True)
            message = f"GET\n{path}\n{stamp}\n{nonce}".encode()
            matched = None
            for index, key in enumerate(self.keys):
                try:
                    key.verify(raw, message, ec.ECDSA(hashes.SHA256()))
                    matched = index
                    break
                except InvalidSignature:
                    continue
            if matched is None:
                raise AuthError("invalid_tv_auth")
            # Nonce is global to all currently paired keys and durable over restart.
            digest = hashlib.sha256(nonce.encode()).hexdigest()
            def remember(state):
                state["nonces"] = {key: expiry for key, expiry in state["nonces"].items() if expiry > now}
                if digest in state["nonces"] or len(state["nonces"]) >= 4096:
                    raise AuthError("replayed_tv_request")
                state["nonces"][digest] = now + 240
            self.store.update(remember)
        except (ValueError, TypeError):
            raise AuthError("invalid_tv_auth") from None
