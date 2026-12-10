"""Read-only validation in the deployment image, as its normal runtime user."""
import ssl

from .config import Config
from .store import EncryptedStore


def check(config=None):
    config = config or Config.from_env()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(config.tls_cert, config.tls_key)
    store = EncryptedStore(config.state_dir, config.cache_key, readonly=True, sources=dict(config.sources))
    for source in store.snapshot()["sources"].values():
        for item in source["files"]:
            store.read_photo(item)


if __name__ == "__main__":
    try:
        check()
    except Exception:
        print("Preflight failed: verify TLS and encrypted state compatibility.", flush=True)
        raise SystemExit(1) from None
    print("TLS and encrypted state verified.", flush=True)
