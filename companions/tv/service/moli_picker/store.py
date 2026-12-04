"""Authenticated ciphertext only, immutable media and atomic state publication."""
import copy
import hashlib
import json
import os
import re
import threading
from pathlib import Path

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

MAX_ITEMS = 200
MAX_IMAGE = 20 * 1024 * 1024
MAX_CACHE = 1024 * 1024 * 1024
PHOTO_NAME = re.compile(r"google-([a-f0-9]{64})\.jpg\Z")


class StoreError(Exception):
    """Safe fixed message, never ciphertext, private metadata or paths."""


def make_catalog(sources):
    files, seen = [], set()
    lists = [source.get("files", []) for source in sources.values()]
    for index in range(max(map(len, lists), default=0)):
        for source in lists:
            if index < len(source) and source[index]["name"] not in seen:
                files.append(source[index])
                seen.add(source[index]["name"])
                if len(files) == MAX_ITEMS:
                    break
        if len(files) == MAX_ITEMS:
            break
    payload = json.dumps(files, sort_keys=True, separators=(",", ":")).encode()
    return {"version": hashlib.sha256(payload).hexdigest(), "files": files}


class EncryptedStore:
    def __init__(self, directory: Path, key: bytes, quota=MAX_CACHE, reserve=4 * 1024 * 1024, *, readonly=False, sources=("source_a", "source_b")):
        if len(key) != 32:
            raise StoreError("invalid_cache_key")
        self.directory = Path(directory)
        self.readonly = readonly
        self.sources = tuple(sources)
        self.quota, self.reserve = quota, reserve
        self.aes = AESGCM(key)
        self.lock = threading.RLock()
        if not readonly:
            self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
            (self.directory / "photos").mkdir(exist_ok=True, mode=0o700)
        state_path = self.directory / "state.enc"
        if state_path.exists():
            try:
                self.state = json.loads(self._decrypt(state_path.read_bytes(), b"state-v1"))
                self._validate(self.state)
            except (OSError, ValueError, KeyError, TypeError, InvalidTag, StoreError):
                raise StoreError("unreadable_state") from None
        else:
            # Never silently initialise around abandoned photo/state files.
            if any(p.is_file() for p in self.directory.rglob("*")):
                raise StoreError("missing_state")
            self.state = {"schema": 1, "sources": {name: {"files": [], "tokens": {}, "owner": None, "task": None} for name in self.sources}, "oauth": {}, "nonces": {}}
            if not readonly:
                self._write_state(self.state)

    def _validate(self, state):
        if state["schema"] != 1 or set(state["sources"]) != set(self.sources):
            raise ValueError()
        if not isinstance(state["oauth"], dict) or not isinstance(state["nonces"], dict):
            raise ValueError()
        for source in state["sources"].values():
            if not isinstance(source["tokens"], dict) or len(source["files"]) > MAX_ITEMS:
                raise ValueError()
            for item in source["files"]:
                if not PHOTO_NAME.fullmatch(item["name"]) or item["name"] != f"google-{item['sha256']}.jpg" or not 0 < item["size"] <= MAX_IMAGE:
                    raise ValueError()

    def usage(self):
        return sum(p.stat().st_size for p in self.directory.rglob("*") if p.is_file())

    def _encrypt(self, data, aad):
        nonce = os.urandom(12)
        return b"MP1" + nonce + self.aes.encrypt(nonce, data, aad)

    def _decrypt(self, data, aad):
        if len(data) < 31 or data[:3] != b"MP1":
            raise StoreError("unreadable_cache")
        return self.aes.decrypt(data[3:15], data[15:], aad)

    def _atomic(self, path, data, reserve=0):
        if self.readonly:
            raise StoreError("readonly_store")
        # Include current files + new temporary ciphertext, even when replacing state.
        if self.usage() + len(data) + reserve > self.quota:
            raise StoreError("cache_full")
        temporary = path.with_name(path.name + ".tmp")
        try:
            fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "wb") as file:
                file.write(data)
                file.flush()
                os.fsync(file.fileno())
            os.replace(temporary, path)
            if os.name != "nt":
                fd = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
                try:
                    os.fsync(fd)
                finally:
                    os.close(fd)
        except OSError:
            raise StoreError("cache_write_failed") from None

    def _write_state(self, state):
        self._validate(state)
        data = json.dumps(state, separators=(",", ":"), ensure_ascii=True).encode()
        if len(data) > 1024 * 1024:
            raise StoreError("state_too_large")
        self._atomic(self.directory / "state.enc", self._encrypt(data, b"state-v1"))

    def snapshot(self):
        with self.lock:
            return copy.deepcopy(self.state)

    def update(self, change):
        with self.lock:
            candidate = copy.deepcopy(self.state)
            result = change(candidate)
            self._write_state(candidate)
            self.state = candidate
            return result

    def put_photo(self, data):
        if not 0 < len(data) <= MAX_IMAGE:
            raise StoreError("invalid_photo_size")
        digest = hashlib.sha256(data).hexdigest()
        item = {"name": f"google-{digest}.jpg", "sha256": digest, "size": len(data)}
        path = self.directory / "photos" / (item["name"] + ".enc")
        with self.lock:
            if path.exists():
                self.read_photo(item)
            else:
                self._atomic(path, self._encrypt(data, item["name"].encode()), self.reserve)
        return item

    def read_photo(self, item):
        if not PHOTO_NAME.fullmatch(item["name"]):
            raise StoreError("invalid_photo_name")
        try:
            path = self.directory / "photos" / (item["name"] + ".enc")
            if path.stat().st_size > MAX_IMAGE + 31:
                raise StoreError("invalid_photo_size")
            data = self._decrypt(path.read_bytes(), item["name"].encode())
            if len(data) != item["size"] or hashlib.sha256(data).hexdigest() != item["sha256"]:
                raise StoreError("invalid_photo_digest")
            return data
        except (OSError, InvalidTag):
            raise StoreError("unreadable_photo") from None
