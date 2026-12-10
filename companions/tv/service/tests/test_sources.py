import base64
import json
import pytest
from moli_picker.config import Config
from moli_picker.service import PhotoService
from moli_picker.store import EncryptedStore, StoreError

def test_sources_are_configurable_and_stable(tmp_path):
    config=Config(tmp_path,b'x'*32,'https://home.example','https://unit.cloudflareaccess.com','audience',sources=(('holiday','Holiday'),('art','Artwork'),('nature','Nature')))
    service=PhotoService(config,autostart=False)
    assert set(service.store.snapshot()['sources'])=={'holiday','art','nature'}
    assert [s['label'] for s in service.status('operator')['sources']]==['Holiday','Artwork','Nature']
    with pytest.raises(StoreError):
        EncryptedStore(tmp_path,b'x'*32,sources=('changed',))

@pytest.mark.parametrize('sources',[(),(('a','A'),('a','Again')),(('../escape','A'),),(('a',''),)])
def test_invalid_sources_are_refused(tmp_path,sources):
    with pytest.raises(ValueError):
        Config(tmp_path,b'x'*32,'https://home.example','https://unit.cloudflareaccess.com','audience',sources=sources)

def test_runtime_sources_are_public_json(monkeypatch):
    monkeypatch.delenv('MOLI_RUNTIME_SECRETS_FILE',raising=False)
    for key,value in {'MOLI_CACHE_KEY':base64.b64encode(b'x'*32).decode(),'MOLI_PUBLIC_ORIGIN':'https://home.example','MOLI_ACCESS_ISSUER':'https://unit.cloudflareaccess.com','MOLI_ACCESS_AUDIENCE':'synthetic-audience','MOLI_PHOTO_SOURCES':json.dumps({'art':'Artwork'})}.items():monkeypatch.setenv(key,value)
    assert Config.from_env().sources==( ('art','Artwork'), )
    monkeypatch.setenv('MOLI_PHOTO_SOURCES','[]')
    with pytest.raises(ValueError):Config.from_env()
