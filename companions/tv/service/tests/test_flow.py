import asyncio
import base64
import importlib
import io
import time
from urllib.parse import parse_qs, urlsplit

import httpx
import pytest
from PIL import Image

from moli_picker.config import Config
from moli_picker.store import EncryptedStore, make_catalog


def flow_module():
    try:
        return importlib.import_module("moli_picker.service")
    except ModuleNotFoundError:
        pytest.fail("Google workflow is not implemented yet")


def jpeg(color):
    stream = io.BytesIO()
    Image.new("RGB", (32, 48), color).save(stream, format="JPEG")
    return stream.getvalue()


def config(tmp_path):
    return Config(tmp_path, b"x" * 32, "https://home.example", "https://unit.cloudflareaccess.com", "audience", "client", "client-secret")


class GoogleMock:
    def __init__(self):
        self.calls = []
        self.fail_image = False
        self.repeat_page = False
        self.reject_token = False
        self.ready = True

    async def __call__(self, request):
        self.calls.append(request)
        path = request.url.path
        if request.url.host == "oauth2.googleapis.com":
            if self.reject_token:
                return httpx.Response(400, json={"error": "invalid_grant", "secret": "MUST NOT ESCAPE"})
            return httpx.Response(200, json={"access_token": "access-private", "refresh_token": "refresh-private", "expires_in": 3600, "token_type": "Bearer"})
        if path == "/v1/sessions" and request.method == "POST":
            assert request.content == b'{"pickingConfig":{"maxItemCount":"200"}}'
            return httpx.Response(200, json={"id": "session1", "pickerUri": "https://photos.google.com/picker/session1", "expireTime": "2099-01-01T00:00:00Z", "pollingConfig": {"pollInterval": "0.01s", "timeoutIn": "10s"}})
        if path == "/v1/sessions/session1":
            if request.method == "DELETE":
                return httpx.Response(200, json={})
            return httpx.Response(200, json={"mediaItemsSet": self.ready, "pollingConfig": {"pollInterval": "2s", "timeoutIn": "5s"}})
        if path == "/v1/mediaItems":
            first = "pageToken" not in request.url.params
            return httpx.Response(200, json={"mediaItems": [{"id": "1" if first else "2", "type": "PHOTO", "mediaFile": {"mimeType": "image/jpeg", "baseUrl": "https://lh3.googleusercontent.com/" + ("1" if first else "2")}}], **({"nextPageToken": "next"} if first or self.repeat_page else {})})
        if request.url.host == "lh3.googleusercontent.com":
            if self.fail_image and path.startswith("/2"):
                return httpx.Response(200, content=b"not an image")
            assert request.headers["authorization"] == "Bearer access-private"
            return httpx.Response(200, content=jpeg("red" if path.startswith("/1") else "blue"))
        raise AssertionError("Unexpected endpoint")


async def connected(tmp_path, google):
    m = flow_module()
    http = httpx.AsyncClient(transport=httpx.MockTransport(google))
    service = m.PhotoService(config(tmp_path), http=http, autostart=False)
    url = await service.begin_oauth("source_a", "person")
    query = parse_qs(urlsplit(url).query)
    assert query["scope"] == [m.SCOPE]
    assert query["code_challenge_method"] == ["S256"]
    assert "client-secret" not in url and "verifier" not in url
    await service.finish_oauth(query["state"][0], "person", "code")
    return service, http


async def test_complete_oauth_picker_pagination_and_atomic_catalog(tmp_path):
    google = GoogleMock()
    service, http = await connected(tmp_path, google)
    try:
        await service.start_selection("source_a", "person")
        await service.run_source("source_a")
        state = service.store.snapshot()
        assert state["sources"]["source_a"]["task"]["phase"] == "complete"
        assert len(make_catalog(state["sources"])["files"]) == 2
        assert all(b"access-private" not in file.read_bytes() for file in tmp_path.rglob("*") if file.is_file())
        with pytest.raises(flow_module().FlowError):
            await service.start_selection("source_a", "different-person")
    finally:
        await http.aclose()


@pytest.mark.parametrize("failure", ["fail_image", "repeat_page"])
async def test_import_failure_keeps_previous_catalog(tmp_path, failure):
    google = GoogleMock()
    service, http = await connected(tmp_path, google)
    try:
        old = service.store.put_photo(jpeg("green"))
        service.store.update(lambda state: state["sources"]["source_a"].update(files=[old]))
        previous = make_catalog(service.store.snapshot()["sources"])
        setattr(google, failure, True)
        await service.start_selection("source_a", "person")
        await service.run_source("source_a")
        assert make_catalog(service.store.snapshot()["sources"]) == previous
        assert service.store.snapshot()["sources"]["source_a"]["task"]["phase"] == "error"
    finally:
        await http.aclose()


async def test_oauth_subject_binding_and_single_use(tmp_path):
    m = flow_module()
    google = GoogleMock()
    async with httpx.AsyncClient(transport=httpx.MockTransport(google)) as http:
        service = m.PhotoService(config(tmp_path), http=http, autostart=False)
        state = parse_qs(urlsplit(await service.begin_oauth("source_a", "person")).query)["state"][0]
        with pytest.raises(m.FlowError):
            await service.finish_oauth(state, "other", "code")
        assert not google.calls
        await service.finish_oauth(state, "person", "code")
        with pytest.raises(m.FlowError):
            await service.finish_oauth(state, "person", "code")
        assert len(google.calls) == 1


async def test_refresh_failure_is_safe_and_keeps_old_catalog(tmp_path):
    google = GoogleMock()
    service, http = await connected(tmp_path, google)
    try:
        service.store.update(lambda state: state["sources"]["source_a"]["tokens"].update(expires_at=0))
        google.reject_token = True
        with pytest.raises(flow_module().FlowError) as error:
            await service.start_selection("source_a", "person")
        assert str(error.value) == "google_authorization_required"
        assert "MUST NOT ESCAPE" not in str(error.value)
    finally:
        await http.aclose()


async def test_restart_resumes_encrypted_pending_task(tmp_path):
    google = GoogleMock()
    service, http = await connected(tmp_path, google)
    try:
        await service.start_selection("source_a", "person")
        restarted = flow_module().PhotoService(config(tmp_path), http=http, autostart=False)
        await restarted.run_source("source_a")
        assert len(make_catalog(restarted.store.snapshot()["sources"])["files"]) == 2
    finally:
        await http.aclose()


async def test_callback_cannot_replace_tokens_during_active_import(tmp_path):
    google = GoogleMock()
    service, http = await connected(tmp_path, google)
    try:
        pending = parse_qs(urlsplit(await service.begin_oauth("source_a", "person")).query)["state"][0]
        await service.start_selection("source_a", "person")
        before = len(google.calls)
        with pytest.raises(flow_module().FlowError, match="selection_in_progress"):
            await service.finish_oauth(pending, "person", "other-code")
        assert len(google.calls) == before
    finally:
        await http.aclose()


def test_polling_deadline_is_distinct_from_media_expiration(tmp_path):
    m = flow_module()
    service = m.PhotoService(config(tmp_path), autostart=False)
    now = time.time()
    result = service._polling({"expireTime": "2099-01-01T00:00:00Z", "pollingConfig": {"pollInterval": "2s", "timeoutIn": "10s"}})
    assert now + 9 < result["deadline"] < now + 11
    assert result["expires"] > now + 3600


async def test_google_responses_redirects_and_size_are_bounded(tmp_path):
    m = flow_module()
    for response in (httpx.Response(302, headers={"Location": "https://evil.example"}), httpx.Response(200, headers={"Content-Length": "5000"}, content=b"small"), httpx.Response(200, content=b"x" * 2000)):
        async with httpx.AsyncClient(transport=httpx.MockTransport(lambda _: response)) as http:
            service = m.PhotoService(config(tmp_path), http=http, autostart=False)
            with pytest.raises(m.FlowError):
                await service._request("GET", "https://lh3.googleusercontent.com/x", limit=1024)


async def test_expired_polling_never_calls_google(tmp_path):
    google = GoogleMock()
    service, http = await connected(tmp_path, google)
    try:
        await service.start_selection("source_a", "person")
        service._update_task("source_a", deadline=time.time() - 1)
        calls = len(google.calls)
        await service.run_source("source_a")
        assert len(google.calls) == calls
        assert service.store.snapshot()["sources"]["source_a"]["task"]["error"] == "selection_expired"
    finally:
        await http.aclose()


def test_jpeg_preserves_orientation_and_removes_metadata():
    m = flow_module()
    image = Image.new("RGB", (2400, 1200), "red")
    exif = Image.Exif()
    exif[274] = 6
    exif[315] = "private-author"
    source = io.BytesIO()
    image.save(source, "JPEG", exif=exif)
    converted = m.display_jpeg(source.getvalue())
    with Image.open(io.BytesIO(converted)) as result:
        assert result.size == (1024, 2048)
        assert not result.getexif()
        assert "comment" not in result.info
    assert b"private-author" not in converted


@pytest.mark.parametrize('cleanup_failure', [False, True])
async def test_new_selection_during_previous_cleanup_is_resumed(tmp_path, cleanup_failure):
    service, http = await connected(tmp_path, GoogleMock())
    service.autostart = True
    cleaning, release, second_complete = asyncio.Event(), asyncio.Event(), asyncio.Event()
    sessions, imported = [], []

    async def google(name, method, path, **kwargs):
        if method == 'POST':
            session = 'session-' + str(len(sessions) + 1)
            sessions.append(session)
            return {'id': session, 'pickerUri': 'https://photos.google.com/picker/' + session,
                    'pollingConfig': {'pollInterval': '0.001s', 'timeoutIn': '10s'}}
        if method == 'GET':
            return {'mediaItemsSet': True}
        if path.endswith('session-1'):
            cleaning.set()
            await release.wait()
            if cleanup_failure:
                raise RuntimeError('synthetic cleanup failure')
        else:
            second_complete.set()
        return {}

    async def import_photos(name, task):
        imported.append(task['session'])
        return [service.store.put_photo(jpeg('red' if len(imported) == 1 else 'blue'))]

    service._google = google
    service._import = import_photos
    try:
        await service.start_selection('source_a', 'person')
        await asyncio.wait_for(cleaning.wait(), 2)
        old_job = service.jobs['source_a']
        assert service._source('source_a')['task']['phase'] == 'complete'
        await service.start_selection('source_a', 'person')
        assert not old_job.done()
        assert service._source('source_a')['task']['session'] == 'session-2'
        release.set()
        await asyncio.wait_for(second_complete.wait(), 2)
        task = service._source('source_a')['task']
        assert task['phase'] == 'complete' and task['session'] == 'session-2'
        assert imported == ['session-1', 'session-2']
        assert 'error' not in task
    finally:
        release.set()
        await service.close()
        await http.aclose()


async def test_failed_error_write_does_not_respawn_same_session(tmp_path):
    service, http = await connected(tmp_path, GoogleMock())
    await service.start_selection('source_a', 'person')
    service._update_task('source_a', deadline=time.time() - 1)
    original_run, original_update = service.run_source, service.store.update
    count = 0
    async def counted(name):
        nonlocal count
        count += 1
        await original_run(name)
    def unavailable(*_):
        raise flow_module().StoreError('cache_full')
    service.run_source = counted
    service.store.update = unavailable
    service.autostart = True
    try:
        service.spawn('source_a')
        await service.jobs['source_a']
        for _ in range(5):
            await asyncio.sleep(0)
        assert count == 1 and 'source_a' not in service.jobs
    finally:
        service.store.update = original_update
        await service.close()
        await http.aclose()


async def test_reconnect_waits_for_old_account_refresh(tmp_path):
    service, http = await connected(tmp_path, GoogleMock())
    pending = parse_qs(urlsplit(await service.begin_oauth('source_a', 'person')).query)['state'][0]
    refreshing, release = asyncio.Event(), asyncio.Event()
    async def json_response(method, url, **kwargs):
        is_refresh = kwargs['data']['grant_type'] == 'refresh_token'
        if is_refresh:
            refreshing.set()
            await release.wait()
        return {'access_token': 'old-refreshed' if is_refresh else 'new-account',
                'refresh_token': 'old-refresh' if is_refresh else 'new-refresh',
                'token_type': 'Bearer', 'expires_in': 3600}
    service._json = json_response
    refresh = asyncio.create_task(service.access_token('source_a', force=True))
    try:
        await asyncio.wait_for(refreshing.wait(), 1)
        reconnect = asyncio.create_task(service.finish_oauth(pending, 'person', 'new-code'))
        await asyncio.sleep(0)
        assert not reconnect.done()
        release.set()
        await asyncio.gather(refresh, reconnect)
        assert service._source('source_a')['tokens']['access_token'] == 'new-account'
        assert service._source('source_a')['tokens']['refresh_token'] == 'new-refresh'
    finally:
        release.set()
        await refresh
        await http.aclose()
