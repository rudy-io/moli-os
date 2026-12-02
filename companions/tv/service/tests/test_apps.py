import base64
import importlib
import time

import httpx
import pytest
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec

from moli_picker.config import Config
from moli_picker.service import PhotoService
from test_flow import GoogleMock, config, jpeg


def app_module():
    try:
        return importlib.import_module("moli_picker.apps")
    except ModuleNotFoundError:
        pytest.fail("Separate ASGI surfaces are not implemented yet")


async def test_phone_requires_access_and_same_origin_and_separates_tv(tmp_path):
    m = app_module()
    async with httpx.AsyncClient(transport=httpx.MockTransport(GoogleMock())) as google:
        service = PhotoService(config(tmp_path), http=google, autostart=False)
        management, tv = m.create_apps(service)
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=management), base_url="https://home.example") as phone:
            assert (await phone.get("/tv-photos/")).status_code == 403
            async def access(token):
                return "person"
            management.state.access.verify = access
            page = await phone.get("/tv-photos/")
            assert page.status_code == 200 and "Google Photos" in page.text
            assert page.headers["referrer-policy"] == "no-referrer"
            assert (await phone.post("/tv-photos/api/sources/source_a/connect")).status_code == 403
            assert (await phone.post("/tv-photos/api/sources/source_a/connect", headers={"Origin": "https://evil.example"})).status_code == 403
            result = await phone.post("/tv-photos/api/sources/source_a/connect", headers={"Origin": "https://home.example"})
            assert result.status_code == 200 and result.json()["url"].startswith("https://accounts.google.com/")
            assert (await phone.get("/tv/catalog")).status_code == 404
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=tv), base_url="https://tv.example") as client:
            assert (await client.get("/tv-photos/")).status_code in (403, 404)


async def test_signed_tv_can_only_read_active_photos(tmp_path):
    m = app_module()
    key = ec.generate_private_key(ec.SECP256R1())
    settings = Config(tmp_path, b"x" * 32, "https://home.example", "https://unit.cloudflareaccess.com", "audience", tv_public_keys=(key.public_key(),))
    service = PhotoService(settings, autostart=False)
    active, inactive = service.store.put_photo(jpeg("red")), service.store.put_photo(jpeg("blue"))
    service.store.update(lambda state: state["sources"]["source_a"].update(files=[active]))
    _, tv = m.create_apps(service)
    def signed(path, n):
        stamp = str(int(time.time()))
        nonce = base64.urlsafe_b64encode(n.to_bytes(16, "big")).decode().rstrip("=")
        signature = key.sign(f"GET\n{path}\n{stamp}\n{nonce}".encode(), ec.ECDSA(hashes.SHA256()))
        return {"X-Moli-Timestamp": stamp, "X-Moli-Nonce": nonce, "X-Moli-Signature": base64.b64encode(signature).decode()}
    async with httpx.AsyncClient(transport=httpx.ASGITransport(app=tv), base_url="https://tv.example") as client:
        assert (await client.get("/tv/catalog")).status_code == 403
        response = await client.get("/tv/catalog", headers=signed("/tv/catalog", 1))
        assert response.status_code == 200 and response.json()["files"] == [active]
        path = "/tv/photos/" + active["name"]
        response = await client.get(path, headers=signed(path, 2))
        assert response.content == jpeg("red")
        assert response.headers["content-type"] == "image/jpeg"
        path = "/tv/photos/" + inactive["name"]
        assert (await client.get(path, headers=signed(path, 3))).status_code == 404
        assert (await client.get("/tv/catalog?extra=1", headers=signed("/tv/catalog", 4))).status_code == 403
        service.store.update(lambda state: state["sources"]["source_a"].update(files=[]))
        assert (await client.get("/tv/catalog", headers=signed("/tv/catalog", 5))).status_code == 503
    await service.close()


async def test_bootstrap_without_google_is_useful_but_closed(tmp_path):
    m = app_module()
    service = PhotoService(Config(tmp_path, b"x" * 32, "https://home.example", "https://unit.cloudflareaccess.com", "audience"), autostart=False)
    management, _ = m.create_apps(service)
    async def access(token):
        return "person"
    management.state.access.verify = access
    async with httpx.AsyncClient(transport=httpx.ASGITransport(app=management), base_url="https://home.example") as client:
        response = await client.get("/tv-photos/api/status")
        assert response.status_code == 200 and response.json()["googleConfigured"] is False
        assert (await client.post("/tv-photos/api/sources/source_a/connect", headers={"Origin": "https://home.example"})).status_code == 503
    await service.close()
