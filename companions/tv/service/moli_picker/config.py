import base64
import json
import os
import re
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import urlsplit

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec


@dataclass(frozen=True)
class Config:
    state_dir: Path
    cache_key: bytes = field(repr=False)
    public_origin: str
    access_issuer: str
    access_audience: str
    google_client_id: str = ""
    google_client_secret: str = field(default="", repr=False)
    tv_public_keys: tuple = ()
    tls_cert: str = ""
    tls_key: str = ""
    # Stable ids are storage keys; changing them requires a separate data directory.
    sources: tuple = (("source_a", "Source A"), ("source_b", "Source B"))

    def __post_init__(self):
        if not 1 <= len(self.sources) <= 8:
            raise ValueError("Invalid photo sources")
        seen = set()
        for name, label in self.sources:
            if not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_-]{0,31}", name) or name in seen or not isinstance(label, str) or not 1 <= len(label) <= 64:
                raise ValueError("Invalid photo sources")
            seen.add(name)

    @property
    def google_ready(self):
        return bool(self.google_client_id and self.google_client_secret)

    @property
    def callback_uri(self):
        return self.public_origin + "/tv-photos/oauth/callback"

    @classmethod
    def from_env(cls):
        try:
            values = dict(os.environ)
            if values.get("MOLI_RUNTIME_SECRETS_FILE"):
                secret_path = Path(values["MOLI_RUNTIME_SECRETS_FILE"])
                if secret_path.stat().st_size > 32768:
                    raise ValueError()
                runtime = json.loads(secret_path.read_text(encoding="utf-8"))
                if not isinstance(runtime, dict) or set(runtime) - {"MOLI_CACHE_KEY", "MOLI_GOOGLE_CLIENT_SECRET"} or not all(isinstance(v, str) for v in runtime.values()):
                    raise ValueError()
                values.update(runtime)
            origin = values["MOLI_PUBLIC_ORIGIN"]
            parsed = urlsplit(origin)
            if parsed.scheme != "https" or not parsed.netloc or parsed.path or parsed.query or parsed.fragment or parsed.username or parsed.password or parsed.port:
                raise ValueError()
            issuer = values["MOLI_ACCESS_ISSUER"]
            if not re.fullmatch(r"https://[a-z0-9-]+\.cloudflareaccess\.com", issuer):
                raise ValueError()
            audience = values["MOLI_ACCESS_AUDIENCE"]
            if not 8 <= len(audience) <= 512:
                raise ValueError()
            key = base64.b64decode(values["MOLI_CACHE_KEY"], validate=True)
            if len(key) != 32:
                raise ValueError()
            raw_keys = json.loads(values.get("MOLI_TV_PUBLIC_KEYS", "[]"))
            if not isinstance(raw_keys, list) or len(raw_keys) > 8:
                raise ValueError()
            keys = []
            for encoded in raw_keys:
                public = serialization.load_der_public_key(base64.b64decode(encoded, validate=True))
                if not isinstance(public, ec.EllipticCurvePublicKey) or not isinstance(public.curve, ec.SECP256R1):
                    raise ValueError()
                keys.append(public)
            return cls(Path(values.get("MOLI_STATE_DIR", "/data")), key, origin, issuer, audience,
                       values.get("MOLI_GOOGLE_CLIENT_ID", ""), values.get("MOLI_GOOGLE_CLIENT_SECRET", ""),
                       tuple(keys), values.get("MOLI_TLS_CERT", ""), values.get("MOLI_TLS_KEY", ""),
                       tuple(json.loads(values.get("MOLI_PHOTO_SOURCES", '{"source_a":"Source A","source_b":"Source B"}')).items()))
        except (ValueError, KeyError, TypeError, OSError, AttributeError):
            raise ValueError("Configuration required or invalid; refusing to start") from None
