import base64
import json

import pytest

from moli_picker.config import Config


def environment(monkeypatch):
    for name in ("MOLI_CACHE_KEY", "MOLI_RUNTIME_SECRETS_FILE", "MOLI_TV_PUBLIC_KEYS", "MOLI_GOOGLE_CLIENT_SECRET"):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("MOLI_PUBLIC_ORIGIN", "https://house.example")
    monkeypatch.setenv("MOLI_ACCESS_ISSUER", "https://unit.cloudflareaccess.com")
    monkeypatch.setenv("MOLI_ACCESS_AUDIENCE", "test-audience")


def test_bootstrap_requires_key_and_valid_access_configuration(monkeypatch):
    environment(monkeypatch)
    with pytest.raises(ValueError):
        Config.from_env()
    monkeypatch.setenv("MOLI_CACHE_KEY", base64.b64encode(b"x" * 32).decode())
    config = Config.from_env()
    assert not config.google_ready
    assert config.tv_public_keys == ()
    assert config.callback_uri == "https://house.example/tv-photos/oauth/callback"
    monkeypatch.setenv("MOLI_ACCESS_ISSUER", "https://attacker.example")
    with pytest.raises(ValueError):
        Config.from_env()


def test_runtime_file_loads_only_secret_whitelist(monkeypatch, tmp_path):
    environment(monkeypatch)
    runtime = tmp_path / "runtime.json"
    # Synthetic test data, never real credentials.
    runtime.write_text(json.dumps({"MOLI_CACHE_KEY": base64.b64encode(b"x" * 32).decode(), "MOLI_GOOGLE_CLIENT_SECRET": "synthetic-test-secret"}))
    monkeypatch.setenv("MOLI_RUNTIME_SECRETS_FILE", str(runtime))
    assert Config.from_env().google_client_secret == "synthetic-test-secret"
    runtime.write_text(json.dumps({"MOLI_ACCESS_ISSUER": "https://other.cloudflareaccess.com"}))
    with pytest.raises(ValueError):
        Config.from_env()
