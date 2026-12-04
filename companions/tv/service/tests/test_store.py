import base64
import hashlib
import importlib
import json

import pytest


def module():
    try:
        return importlib.import_module("moli_picker.store")
    except ModuleNotFoundError:
        pytest.fail("Encrypted store is not implemented yet")


def test_encrypted_state_and_photos_survive_restart(tmp_path):
    m = module()
    key = b"x" * 32
    store = m.EncryptedStore(tmp_path, key)
    store.update(lambda state: state["sources"]["source_a"].update(tokens={"access_token": "private-token"}))
    photo = b"private-jpeg-bytes"
    item = store.put_photo(photo)
    assert item == {"name": "google-" + hashlib.sha256(photo).hexdigest() + ".jpg", "sha256": hashlib.sha256(photo).hexdigest(), "size": len(photo)}
    assert all(b"private" not in path.read_bytes() for path in tmp_path.rglob("*") if path.is_file())
    reopened = m.EncryptedStore(tmp_path, key)
    assert reopened.snapshot()["sources"]["source_a"]["tokens"]["access_token"] == "private-token"
    assert reopened.read_photo(item) == photo
    with pytest.raises(m.StoreError):
        m.EncryptedStore(tmp_path, b"y" * 32)


def test_quota_and_corruption_keep_previous_state(tmp_path):
    m = module()
    store = m.EncryptedStore(tmp_path, b"x" * 32, quota=8192, reserve=2048)
    before = store.snapshot()
    with pytest.raises(m.StoreError):
        store.put_photo(b"x" * 9000)
    assert store.snapshot() == before
    item = store.put_photo(b"abc")
    (tmp_path / "photos" / (item["name"] + ".enc")).write_bytes(b"corrupted")
    with pytest.raises(m.StoreError):
        store.read_photo(item)


def test_catalog_interleaves_sources_deduplicates_and_limits(tmp_path):
    m = module()
    def item(n):
        digest = hashlib.sha256(str(n).encode()).hexdigest()
        return {"name": f"google-{digest}.jpg", "sha256": digest, "size": 123}
    sources = {"source_a": {"files": [item(n) for n in range(200)]}, "source_b": {"files": [item(n) for n in range(100, 300)]}}
    catalog = m.make_catalog(sources)
    assert len(catalog["files"]) == 200
    assert catalog["files"][:4] == [item(0), item(100), item(1), item(101)]
    assert len({file["name"] for file in catalog["files"]}) == 200
    assert m.make_catalog(sources) == catalog
