"""Single process and single state writer, two explicitly bound listeners."""
import asyncio
import logging
import signal
import ssl
from contextlib import contextmanager
from pathlib import Path

import uvicorn

from .apps import create_apps
from .config import Config
from .service import PhotoService


class Server(uvicorn.Server):
    @contextmanager
    def capture_signals(self):
        yield


async def run():
    config = Config.from_env()
    if not config.tls_cert or not config.tls_key or not Path(config.tls_cert).is_file() or not Path(config.tls_key).is_file():
        raise ValueError("TLS configuration required")
    service = PhotoService(config)
    management, tv = create_apps(service)
    common = {"access_log": False, "log_config": None, "log_level": "critical", "proxy_headers": False,
              "server_header": False, "timeout_keep_alive": 5, "limit_concurrency": 16, "timeout_graceful_shutdown": 30}
    phone_server = Server(uvicorn.Config(management, host="127.0.0.1", port=8793, **common))
    tv_server = Server(uvicorn.Config(tv, host="0.0.0.0", port=8792, ssl_certfile=config.tls_cert,
                                   ssl_keyfile=config.tls_key, ssl_version=ssl.PROTOCOL_TLS_SERVER, **common))
    def stop(*_):
        phone_server.should_exit = tv_server.should_exit = True
    for signum in (signal.SIGINT, signal.SIGTERM):
        signal.signal(signum, stop)
    tasks = [asyncio.create_task(server.serve()) for server in (phone_server, tv_server)]
    try:
        await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
    finally:
        stop()
        await asyncio.gather(*tasks)
        await service.close()


def main():
    # Network debug logs may contain OAuth codes or private media URLs.
    logging.disable(logging.CRITICAL)
    try:
        asyncio.run(run())
    except KeyboardInterrupt:
        pass
    except BaseException:
        print("Photo service startup failed; verify private runtime configuration.", flush=True)
        raise SystemExit(1) from None


if __name__ == "__main__":
    main()
