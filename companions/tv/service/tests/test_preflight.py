from dataclasses import replace
from datetime import datetime, timedelta, timezone

import pytest
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID

from moli_picker.config import Config
from moli_picker.preflight import check
from moli_picker.store import EncryptedStore, StoreError


def config(tmp_path):
    key = ec.generate_private_key(ec.SECP256R1())
    subject = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, 'synthetic.test')])
    cert = (x509.CertificateBuilder().subject_name(subject).issuer_name(subject).public_key(key.public_key())
            .serial_number(1).not_valid_before(datetime.now(timezone.utc) - timedelta(days=1))
            .not_valid_after(datetime.now(timezone.utc) + timedelta(days=1)).sign(key, hashes.SHA256()))
    cert_path, key_path = tmp_path / 'test.crt', tmp_path / 'test.key'
    cert_path.write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    key_path.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    return Config(tmp_path / 'data', b'x' * 32, 'https://home.example', 'https://unit.cloudflareaccess.com',
                  'audience', tls_cert=str(cert_path), tls_key=str(key_path))


def snapshot(path):
    return {str(p.relative_to(path)): p.read_bytes() if p.is_file() else None for p in path.rglob('*')}


def test_preflight_checks_tls_state_photos_without_writes(tmp_path):
    cfg = config(tmp_path)
    store = EncryptedStore(cfg.state_dir, cfg.cache_key)
    photo = store.put_photo(b'synthetic photo')
    store.update(lambda state: state['sources']['source_a'].update(files=[photo]))
    before = snapshot(cfg.state_dir)
    check(cfg)
    assert snapshot(cfg.state_dir) == before
    with pytest.raises(StoreError, match='unreadable_state'):
        check(replace(cfg, cache_key=b'y' * 32))
    assert snapshot(cfg.state_dir) == before
    (cfg.state_dir / 'photos' / (photo['name'] + '.enc')).write_bytes(b'corrupt')
    with pytest.raises(StoreError):
        check(cfg)


def test_initial_preflight_never_initializes_state(tmp_path):
    cfg = config(tmp_path)
    cfg.state_dir.mkdir()
    check(cfg)
    assert list(cfg.state_dir.iterdir()) == []
    (cfg.state_dir / 'abandoned.enc').write_bytes(b'synthetic')
    with pytest.raises(StoreError, match='missing_state'):
        check(cfg)


def test_preflight_rejects_wrong_tls_key(tmp_path):
    import ssl
    cfg = config(tmp_path)
    other = ec.generate_private_key(ec.SECP256R1())
    with open(cfg.tls_key, 'wb') as stream:
        stream.write(other.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    with pytest.raises(ssl.SSLError):
        check(cfg)
    assert not cfg.state_dir.exists()
