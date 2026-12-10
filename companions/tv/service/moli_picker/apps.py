"""Two disjoint ASGI applications. A TV credential cannot reach management."""
import asyncio
from contextlib import asynccontextmanager
from pathlib import Path

from fastapi import FastAPI, Request
from fastapi.responses import HTMLResponse, JSONResponse, RedirectResponse, Response

from .security import AccessAuthenticator, AuthError, TvAuthenticator
from .service import FlowError
from .store import PHOTO_NAME, StoreError, make_catalog

PREFIX = "/tv-photos"
STATIC = Path(__file__).with_name("static")
SECURITY_HEADERS = {"Cache-Control": "no-store", "Referrer-Policy": "no-referrer", "X-Content-Type-Options": "nosniff",
                    "X-Frame-Options": "DENY", "Content-Security-Policy": "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"}


def failure(error):
    code = str(error)
    status = 403 if code in ("source_owned_by_other_user", "invalid_oauth_state") else 409
    if code in ("google_not_configured", "google_unavailable", "cache_write_failed", "cache_full"):
        status = 503
    return JSONResponse({"error": code}, status_code=status)


def create_apps(service):
    @asynccontextmanager
    async def lifespan(_):
        await service.start()
        yield
        await service.close()

    management = FastAPI(docs_url=None, redoc_url=None, openapi_url=None, lifespan=lifespan)
    tv = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)
    management.state.access = AccessAuthenticator(service.config.access_issuer, service.config.access_audience, service.http)
    tv.state.auth = TvAuthenticator(service.config.tv_public_keys, service.store)

    @management.middleware("http")
    async def protect_phone(request, call_next):
        try:
            if request.url.path != PREFIX and not request.url.path.startswith(PREFIX + "/"):
                response = Response(status_code=404)
            else:
                subject = await management.state.access.verify(request.headers.get("cf-access-jwt-assertion", ""))
                request.state.subject = subject
                if request.method not in ("GET", "HEAD") and request.headers.get("origin") != service.config.public_origin:
                    response = JSONResponse({"error": "same_origin_required"}, status_code=403)
                elif request.method not in ("GET", "HEAD", "POST"):
                    response = Response(status_code=405)
                else:
                    response = await call_next(request)
        except AuthError:
            response = JSONResponse({"error": "access_required"}, status_code=403)
        except (FlowError, StoreError) as error:
            response = failure(error)
        except Exception:
            response = JSONResponse({"error": "service_unavailable"}, status_code=503)
        response.headers.update(SECURITY_HEADERS)
        return response

    @tv.middleware("http")
    async def protect_tv(request, call_next):
        try:
            raw_path = request.scope.get("raw_path", b"").decode("ascii")
            if request.url.query or raw_path != request.url.path:
                raise AuthError("invalid_path")
            tv.state.auth.verify(request.method, raw_path, request.headers)
            response = await call_next(request)
        except (AuthError, UnicodeDecodeError):
            response = JSONResponse({"error": "device_authentication_required"}, status_code=403)
        except (StoreError, OSError):
            response = JSONResponse({"error": "cache_unavailable"}, status_code=503)
        except Exception:
            response = JSONResponse({"error": "service_unavailable"}, status_code=503)
        response.headers.update(SECURITY_HEADERS)
        return response

    @management.get(PREFIX)
    async def slash():
        return RedirectResponse(PREFIX + "/", status_code=303)

    @management.get(PREFIX + "/", response_class=HTMLResponse)
    async def home():
        return HTMLResponse((STATIC / "index.html").read_text(encoding="utf-8"))

    @management.get(PREFIX + "/assets/{name}")
    async def asset(name: str):
        kinds = {"app.js": "text/javascript", "i18n.js": "text/javascript", "app.css": "text/css"}
        if name not in kinds:
            return Response(status_code=404)
        return Response((STATIC / name).read_bytes(), media_type=kinds[name])

    @management.get(PREFIX + "/api/status")
    async def status(request: Request):
        return service.status(request.state.subject)

    @management.post(PREFIX + "/api/sources/{name}/connect")
    async def connect(name: str, request: Request):
        return {"url": await service.begin_oauth(name, request.state.subject)}

    @management.get(PREFIX + "/oauth/callback")
    async def callback(request: Request):
        try:
            if request.query_params.get("error"):
                raise FlowError("authorization_cancelled")
            await service.finish_oauth(request.query_params.get("state"), request.state.subject, request.query_params.get("code"))
            return RedirectResponse(PREFIX + "/?result=connected", status_code=303)
        except (FlowError, StoreError):
            # Strip the authorization code from both location and response body.
            return RedirectResponse(PREFIX + "/?result=connection-failed", status_code=303)

    @management.post(PREFIX + "/api/sources/{name}/select")
    async def select(name: str, request: Request):
        await service.start_selection(name, request.state.subject)
        return service.status(request.state.subject)

    @tv.get("/tv/catalog")
    async def catalog():
        result = make_catalog(service.store.snapshot()["sources"])
        if not result["files"]:
            return JSONResponse({"error": "catalog_not_ready"}, status_code=503)
        return result

    @tv.get("/tv/photos/{name}")
    async def photo(name: str):
        if not PHOTO_NAME.fullmatch(name):
            return Response(status_code=404)
        files = make_catalog(service.store.snapshot()["sources"])["files"]
        item = next((item for item in files if item["name"] == name), None)
        if item is None:
            return Response(status_code=404)
        data = await asyncio.to_thread(service.store.read_photo, item)
        return Response(data, media_type="image/jpeg", headers={"ETag": '"' + item["sha256"] + '"'})

    return management, tv
