import base64
import importlib
import json
import time

import httpx
import jwt
import pytest
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, rsa

from moli_picker.store import EncryptedStore


def security():
    try:
        return importlib.import_module("moli_picker.security")
    except ModuleNotFoundError:
        pytest.fail("Authentication is not implemented yet")


def test_tv_signature_replay_timestamp_and_persistence(tmp_path):
    m = security()
    private = ec.generate_private_key(ec.SECP256R1())
    public = private.public_key()
    store = EncryptedStore(tmp_path, b"x" * 32)
    auth = m.TvAuthenticator([public], store)
    stamp, nonce = str(int(time.time())), "a" * 22
    # Nonce must be canonical unpadded base64url of exactly 16 bytes.
    nonce = base64.urlsafe_b64encode(b"a" * 16).decode().rstrip("=")
    message = f"GET\n/tv/catalog\n{stamp}\n{nonce}".encode()
    signature = base64.b64encode(private.sign(message, ec.ECDSA(hashes.SHA256()))).decode()
    headers = {"x-moli-timestamp": stamp, "x-moli-nonce": nonce, "x-moli-signature": signature}
    auth.verify("GET", "/tv/catalog", headers)
    with pytest.raises(m.AuthError):
        auth.verify("GET", "/tv/catalog", headers)
    restarted = m.TvAuthenticator([public], EncryptedStore(tmp_path, b"x" * 32))
    with pytest.raises(m.AuthError):
        restarted.verify("GET", "/tv/catalog", headers)
    with pytest.raises(m.AuthError):
        restarted.verify("GET", "/tv/photos/other.jpg", headers)
    with pytest.raises(m.AuthError):
        m.TvAuthenticator([], store).verify("GET", "/tv/catalog", headers)


async def test_access_requires_signed_issuer_audience_and_subject():
    m = security()
    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    jwk = json.loads(jwt.algorithms.RSAAlgorithm.to_jwk(key.public_key())) | {"kid": "key", "alg": "RS256"}
    async def handler(request):
        assert str(request.url) == "https://unit.cloudflareaccess.com/cdn-cgi/access/certs"
        return httpx.Response(200, json={"keys": [jwk]})
    async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
        auth = m.AccessAuthenticator("https://unit.cloudflareaccess.com", "test-audience", http)
        claims = {"sub": "person", "iss": "https://unit.cloudflareaccess.com", "aud": ["test-audience"], "exp": int(time.time()) + 300, "iat": int(time.time())}
        def token(payload):
            return jwt.encode(payload, key, algorithm="RS256", headers={"kid": "key"})
        assert await auth.verify(token(claims)) == "person"
        for update in ({"aud": "other"}, {"iss": "https://evil.example"}, {"exp": 1}, {"sub": ""}):
            with pytest.raises(m.AuthError):
                await auth.verify(token(claims | update))
        with pytest.raises(m.AuthError):
            await auth.verify("")


@pytest.mark.parametrize("url", ["http://lh3.googleusercontent.com/x", "https://evil.com/x", "https://googleusercontent.com/x", "https://lh3.googleusercontent.com.evil.org/x", "https://a:b@example.com/x", "https://lh3.googleusercontent.com:443/x", "https://lh3.googleusercontent.com/x?q=x", "https://lh3.googleusercontent.com/x#y"])
def test_media_url_rejects_untrusted_locations(url):
    m = security()
    with pytest.raises(m.AuthError):
        m.media_url(url)


def test_media_url_keeps_google_path():
    m = security()
    assert m.media_url("https://lh3.googleusercontent.com/opaque") == "https://lh3.googleusercontent.com/opaque=w2048-h2048"
