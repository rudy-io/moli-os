//! HTTPS to LAN appliances (Hue bridge, Reolink station…).
//!
//! They serve certificates no public CA vouches for. Instead of disabling
//! verification, the certificate's SHA-256 fingerprint is pinned the first
//! time (trust on first use) and enforced afterwards: another machine
//! answering on that address is refused.

pub mod cast;
pub mod lan;
mod legacy;
pub mod multipart;
pub mod proto;
pub mod raop;
pub mod upnp;
pub mod wol;
pub mod ws;
pub mod wyoming;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, bail};
use http::{Request, StatusCode};
use http_body_util::{BodyExt as _, Full, LengthLimitError, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1::{self, SendRequest};
use hyper_util::rt::TokioIo;
use ring::digest::{SHA256, digest};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use socket2::{SockRef, TcpKeepalive};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

pub use http::Method;
pub use hyper::body::Bytes as Body;
/// A body read as it arrives ([`web_stream`]).
pub use hyper::body::Incoming;

/// Per step (connect, handshake, exchange).
pub const TIMEOUT: Duration = Duration::from_secs(4);

/// Marker of a pin mismatch in handshake errors.
pub const PIN_MISMATCH: &str = "certificate does not match the pinned fingerprint";

const MIB: usize = 1024 * 1024;

/// Largest answer read from a device (JSON states, UPnP documents).
pub const MAX_BODY: usize = 4 * MIB;

/// Largest answer read by [`PinnedHttps::send_slow`] (camera images).
pub const MAX_SLOW_BODY: usize = 16 * MIB;

/// An answer over its limit. Never retried: the device would send it again.
#[derive(Debug)]
struct BodyTooLarge(usize);

impl std::fmt::Display for BodyTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_multiple_of(MIB) {
            write!(f, "body too large (over {} MiB)", self.0 / MIB)
        } else {
            write!(f, "body too large (over {} bytes)", self.0)
        }
    }
}

impl std::error::Error for BodyTooLarge {}

/// A whole answer, at most `limit` bytes: a device (or whatever answers in
/// its place) cannot make us buffer without end.
async fn read_body<B>(body: B, limit: usize) -> anyhow::Result<Bytes>
where
    B: hyper::body::Body<Data = Bytes>,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    match Limited::new(body, limit).collect().await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(e) if e.is::<LengthLimitError>() => Err(BodyTooLarge(limit).into()),
        Err(e) => Err(anyhow::anyhow!(e)),
    }
}

#[derive(Debug)]
struct Pin {
    /// The fingerprint enforced. `None` until the first handshake, whose
    /// certificate becomes the only one accepted afterwards.
    expected: Mutex<Option<String>>,
    seen: Mutex<Option<String>>,
    provider: Arc<CryptoProvider>,
}

/// Lowercase hex without separators: `AB:CD:…` as typed in a config file
/// must match what [`fingerprint`] computes.
fn normalize(pin: &str) -> String {
    pin.chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn fingerprint(cert: &CertificateDer<'_>) -> String {
    use std::fmt::Write as _;
    digest(&SHA256, cert.as_ref())
        .as_ref()
        .iter()
        .fold(String::with_capacity(64), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

/// A certificate's SHA-256 fingerprint, as [`PinnedTls`] pins it.
#[must_use]
pub fn certificate_fingerprint(cert: &[u8]) -> String {
    fingerprint(&CertificateDer::from(cert))
}

/// A certificate's validity as written in it: not before, not after.
#[must_use]
pub fn certificate_validity(cert: &[u8]) -> Option<(String, String)> {
    legacy::validity(cert)
}

/// Checks that `signature` (RSA PKCS#1, SHA-256) over `message` was made
/// by the key of `cert`, and that `cert` is the one pinned (`pin`): a Cast
/// device's identity, which signs its TLS certificate of the moment.
///
/// # Errors
/// Another certificate, no RSA key in it, or a signature that does not hold.
pub fn verify_cast_signature(
    cert: &[u8],
    pin: &str,
    message: &[u8],
    signature: &[u8],
) -> anyhow::Result<()> {
    if fingerprint(&CertificateDer::from(cert)) != normalize(pin) {
        anyhow::bail!("Cast device identity does not match the pinned fingerprint");
    }
    let key = legacy::rsa_key(cert)
        .ok_or_else(|| anyhow::anyhow!("Cast device certificate has no RSA key"))?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, key)
        .verify(message, signature)
        .map_err(|_| anyhow::anyhow!("invalid Cast device signature"))
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let seen = fingerprint(end_entity);
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(seen.clone());
        // Check and record under one lock: two first handshakes racing must
        // not both win.
        let mut expected = self.expected.lock().unwrap_or_else(PoisonError::into_inner);
        match expected.as_deref() {
            Some(pinned) if pinned != seen => Err(rustls::Error::General(PIN_MISMATCH.into())),
            Some(_) => Ok(ServerCertVerified::assertion()),
            None => {
                // First contact: from now on, only this certificate.
                *expected = Some(seen);
                Ok(ServerCertVerified::assertion())
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
        .or_else(|e| legacy_signature(e, message, cert, dss))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
        .or_else(|e| legacy_signature(e, message, cert, dss))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// webpki cannot parse X.509 v1 certificates: check the handshake
/// signature against such a certificate's key directly. Anything else keeps
/// webpki's verdict.
fn legacy_signature(
    error: rustls::Error,
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
) -> Result<HandshakeSignatureValid, rustls::Error> {
    match legacy::verify(cert.as_ref(), dss.scheme, message, dss.signature()) {
        Some(true) => Ok(HandshakeSignatureValid::assertion()),
        Some(false) => Err(rustls::Error::General(
            "handshake signature does not match the certificate".into(),
        )),
        None => Err(error),
    }
}

/// The cryptography behind every TLS connection, in one place.
///
/// rustls deprecated its ring provider in 0.23.48 because ring has no
/// post-quantum key exchange; nothing it already did became unsafe. Its
/// replacement, aws-lc-rs, brings a C library into the static image: a change
/// to make on its own, not with a version bump.
#[allow(deprecated)]
pub fn tls_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// The same for appliances of the house: X25519 is offered first, as before
/// rustls 0.23.48, which moved P-384 to the front. Small devices may not know
/// P-384, or be slow at it; it stays available, last.
fn lan_tls_provider() -> Arc<CryptoProvider> {
    let mut provider = Arc::unwrap_or_clone(tls_provider());
    provider
        .kx_groups
        .sort_by_key(|group| group.name() == rustls::NamedGroup::secp384r1);
    Arc::new(provider)
}

/// TLS for web APIs: certificates checked against the public CAs (Mozilla's
/// list, built in: the image has no system store).
pub fn public_tls() -> Arc<ClientConfig> {
    static CONFIG: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let config = ClientConfig::builder_with_provider(tls_provider())
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(config)
    }))
}

/// A rustls client configuration that pins a certificate (trust on first
/// use), for any TLS transport (HTTPS here, MQTT in drivers).
#[derive(Clone)]
pub struct PinnedTls {
    pub config: Arc<ClientConfig>,
    pin: Arc<Pin>,
}

impl std::fmt::Debug for PinnedTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinnedTls").finish_non_exhaustive()
    }
}

impl PinnedTls {
    /// `pin`: the fingerprint recorded earlier (hex, any case, `:` allowed),
    /// `None` to pin the first certificate seen.
    pub fn new(pin: Option<String>) -> anyhow::Result<Self> {
        let provider = lan_tls_provider();
        let pin = Arc::new(Pin {
            expected: Mutex::new(pin.map(|pin| normalize(&pin))),
            seen: Mutex::new(None),
            provider: Arc::clone(&provider),
        });
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::clone(&pin) as Arc<dyn ServerCertVerifier>)
            .with_no_client_auth();
        Ok(Self {
            config: Arc::new(config),
            pin,
        })
    }

    /// Same, presenting a client certificate (PEM): appliances that pair a
    /// remote by its certificate (Android TV Remote).
    pub fn with_client_cert(
        pin: Option<String>,
        cert_pem: &str,
        key_pem: &str,
    ) -> anyhow::Result<Self> {
        use rustls::pki_types::PrivateKeyDer;
        use rustls::pki_types::pem::PemObject as _;
        let chain = CertificateDer::pem_slice_iter(cert_pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .context("client certificate (PEM)")?;
        if chain.is_empty() {
            bail!("no certificate in the client certificate PEM");
        }
        let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).context("client key (PEM)")?;
        let provider = lan_tls_provider();
        let pin = Arc::new(Pin {
            expected: Mutex::new(pin.map(|pin| normalize(&pin))),
            seen: Mutex::new(None),
            provider: Arc::clone(&provider),
        });
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::clone(&pin) as Arc<dyn ServerCertVerifier>)
            .with_client_auth_cert(chain, key)
            .context("client certificate")?;
        Ok(Self {
            config: Arc::new(config),
            pin,
        })
    }

    /// A TLS stream to `host:port` with these settings (raw protocols:
    /// protobuf over TLS, Cast…).
    pub async fn connect(
        &self,
        host: &str,
        port: u16,
    ) -> anyhow::Result<tokio_rustls::client::TlsStream<TcpStream>> {
        let tcp = tokio::time::timeout(TIMEOUT, TcpStream::connect((host, port)))
            .await
            .context("connect timeout")??;
        let _ = tcp.set_nodelay(true);
        let name = ServerName::try_from(host.to_owned()).context("server name")?;
        let tls = tokio::time::timeout(
            TIMEOUT,
            TlsConnector::from(Arc::clone(&self.config)).connect(name, tcp),
        )
        .await
        .context("TLS handshake timeout")??;
        Ok(tls)
    }

    /// Fingerprint of the certificate presented during the last handshake.
    pub fn seen_fingerprint(&self) -> Option<String> {
        self.pin
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Fingerprint enforced: the one given, or the first one seen.
    pub fn pinned_fingerprint(&self) -> Option<String> {
        self.pin
            .expected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// One appliance: TLS settings and a reusable connection for requests
/// (streams get their own).
pub struct PinnedHttps {
    host: String,
    port: u16,
    /// The name the certificate must bear: `host`, unless the appliance is
    /// reached at a local address under a certificate for a public name
    /// (`with_roots`).
    name: String,
    tls: TlsConnector,
    /// The pin (trust on first use); `None` with an authority of its own.
    pinned: Option<PinnedTls>,
    conn: tokio::sync::Mutex<Option<SendRequest<Full<Bytes>>>>,
    /// Long requests (camera images) keep their own connection between
    /// calls: a new TLS handshake for every image was most of their cost.
    slow: tokio::sync::Mutex<Option<SendRequest<Full<Bytes>>>>,
}

impl std::fmt::Debug for PinnedHttps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinnedHttps")
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl PinnedHttps {
    /// `pin`: the fingerprint recorded earlier, `None` to pin the first
    /// certificate seen (store it before sending any secret).
    pub fn new(host: &str, port: u16, pin: Option<String>) -> anyhow::Result<Self> {
        let pinned = PinnedTls::new(pin)?;
        Ok(Self {
            host: host.to_owned(),
            port,
            name: host.to_owned(),
            tls: TlsConnector::from(Arc::clone(&pinned.config)),
            pinned: Some(pinned),
            conn: tokio::sync::Mutex::new(None),
            slow: tokio::sync::Mutex::new(None),
        })
    }

    /// An appliance whose certificate its maker signs with an authority of
    /// its own (`roots_pem`, published by the maker): checked in full (chain,
    /// dates, `name`), nothing pinned, so a certificate renewed every few
    /// months is taken as it comes. Reached at `host`, while the certificate
    /// bears `name` (a Freebox answers on its local address under its public
    /// domain).
    pub fn with_roots(host: &str, port: u16, name: &str, roots_pem: &str) -> anyhow::Result<Self> {
        use rustls::pki_types::pem::PemObject as _;
        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(roots_pem.as_bytes()) {
            roots.add(cert.context("authority certificate (PEM)")?)?;
        }
        if roots.is_empty() {
            bail!("no authority certificate in the PEM");
        }
        ServerName::try_from(name.to_owned()).context("certificate name")?;
        let config = ClientConfig::builder_with_provider(lan_tls_provider())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Self {
            host: host.to_owned(),
            port,
            name: name.to_owned(),
            tls: TlsConnector::from(Arc::new(config)),
            pinned: None,
            conn: tokio::sync::Mutex::new(None),
            slow: tokio::sync::Mutex::new(None),
        })
    }

    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Fingerprint of the certificate presented during the last handshake.
    pub fn seen_fingerprint(&self) -> Option<String> {
        self.pinned.as_ref().and_then(PinnedTls::seen_fingerprint)
    }

    /// Fingerprint enforced: the one given, or the first one seen.
    pub fn pinned_fingerprint(&self) -> Option<String> {
        self.pinned.as_ref().and_then(PinnedTls::pinned_fingerprint)
    }

    /// A request builder with the `host` header set.
    #[must_use]
    pub fn request(&self, method: Method, path: &str) -> http::request::Builder {
        // With the port unless it is the default: some appliances route
        // on the whole `Host` (a Philips TV answers 404 otherwise).
        let host = if self.port == 443 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        };
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", host)
    }

    async fn connect(&self) -> anyhow::Result<SendRequest<Full<Bytes>>> {
        let tcp =
            tokio::time::timeout(TIMEOUT, TcpStream::connect((self.host.as_str(), self.port)))
                .await
                .context("connect timeout")?
                .with_context(|| format!("cannot reach {}", self.host))?;
        // An appliance unplugged mid-stream sends nothing, not even a reset:
        // keepalive probes turn that silence into an error within minutes.
        SockRef::from(&tcp).set_tcp_keepalive(
            &TcpKeepalive::new()
                .with_time(Duration::from_secs(60))
                .with_interval(Duration::from_secs(15)),
        )?;
        let name = ServerName::try_from(self.name.clone()).context("host name")?;
        let tls = tokio::time::timeout(TIMEOUT, self.tls.connect(name, tcp))
            .await
            .context("tls handshake timeout")?
            .context("tls handshake")?;
        let (sender, connection) = http1::handshake(TokioIo::new(tls)).await?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        Ok(sender)
    }

    /// A request on the shared connection. A reused connection the device
    /// silently dropped gets one retry on a fresh one: only send requests
    /// that are safe to repeat.
    pub async fn send(&self, request: Request<Full<Bytes>>) -> anyhow::Result<(StatusCode, Bytes)> {
        self.send_with_challenge(request)
            .await
            .map(|(status, body, _)| (status, body))
    }

    /// Like `send`, with the `WWW-Authenticate` header of the answer (for
    /// digest authentication).
    pub async fn send_with_challenge(
        &self,
        request: Request<Full<Bytes>>,
    ) -> anyhow::Result<(StatusCode, Bytes, Option<String>)> {
        let mut conn = self.conn.lock().await;
        let reused = conn.as_ref().is_some_and(|c| !c.is_closed());
        let retry = reused.then(|| clone_request(&request));
        match self.exchange(&mut conn, request).await {
            Err(e) if retry.is_some() && !e.is::<BodyTooLarge>() => {
                tracing::debug!(host = self.host, error = %e, "stale connection, retrying once");
                self.exchange(&mut conn, retry.expect("checked")).await
            }
            result => result,
        }
    }

    /// A request allowed `limit` instead of the usual few seconds (a
    /// battery camera waking up for an image), never on the shared
    /// connection. It reuses the images' own connection when that one is
    /// free (one image after another: no handshake each time); a second
    /// image in flight gets a fresh connection. Safe to repeat: a reused
    /// connection the device dropped is retried once on a fresh one. The
    /// answer may reach [`MAX_SLOW_BODY`] (every other one: [`MAX_BODY`]).
    pub async fn send_slow(
        &self,
        request: Request<Full<Bytes>>,
        limit: Duration,
    ) -> anyhow::Result<(StatusCode, Bytes)> {
        let mut slot = self.slow.try_lock().ok();
        let reused = slot
            .as_deref_mut()
            .and_then(Option::take)
            .filter(|s| !s.is_closed());
        let retry = reused.is_some().then(|| clone_request(&request));
        let mut sender = match reused {
            Some(sender) => sender,
            None => self.connect().await?,
        };
        let first = Self::exchange_slow(&mut sender, request, limit).await;
        let (result, sender) = match (first, retry) {
            (Err(e), Some(request)) if !e.is::<BodyTooLarge>() => {
                let mut fresh = self.connect().await?;
                let result = Self::exchange_slow(&mut fresh, request, limit).await;
                (result, fresh)
            }
            (result, _) => (result, sender),
        };
        match result {
            Ok(answer) => {
                if let Some(slot) = slot.as_deref_mut() {
                    *slot = Some(sender);
                }
                Ok(answer)
            }
            Err(e) => Err(e.context(format!("{} did not answer", self.host))),
        }
    }

    async fn exchange_slow(
        sender: &mut SendRequest<Full<Bytes>>,
        request: Request<Full<Bytes>>,
        limit: Duration,
    ) -> anyhow::Result<(StatusCode, Bytes)> {
        let exchange = async {
            sender.ready().await?;
            let response = sender.send_request(request).await?;
            let status = response.status();
            let body = read_body(response.into_body(), MAX_SLOW_BODY).await?;
            anyhow::Ok((status, body))
        };
        tokio::time::timeout(limit, exchange)
            .await
            .context("no answer in time")?
    }

    async fn exchange(
        &self,
        conn: &mut Option<SendRequest<Full<Bytes>>>,
        request: Request<Full<Bytes>>,
    ) -> anyhow::Result<(StatusCode, Bytes, Option<String>)> {
        if conn.as_ref().is_none_or(SendRequest::is_closed) {
            *conn = Some(self.connect().await?);
        }
        let sender = conn.as_mut().expect("connection just ensured");
        let exchange = async {
            sender.ready().await?;
            let response = sender.send_request(request).await?;
            let status = response.status();
            let challenge = response
                .headers()
                .get(http::header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = read_body(response.into_body(), MAX_BODY).await?;
            anyhow::Ok((status, body, challenge))
        };
        match tokio::time::timeout(TIMEOUT, exchange).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(e)) => {
                *conn = None;
                Err(e)
            }
            Err(_) => {
                *conn = None;
                bail!("{} did not answer in time", self.host)
            }
        }
    }

    /// `send_with_challenge`, never retried (a key press: replaying it
    /// would toggle twice).
    pub async fn send_once_with_challenge(
        &self,
        request: Request<Full<Bytes>>,
    ) -> anyhow::Result<(StatusCode, Bytes, Option<String>)> {
        let mut conn = self.conn.lock().await;
        self.exchange(&mut conn, request).await
    }

    /// A request sent once, never retried (a login: a retry could open a
    /// second session).
    pub async fn send_once(
        &self,
        request: Request<Full<Bytes>>,
    ) -> anyhow::Result<(StatusCode, Bytes)> {
        let mut conn = self.conn.lock().await;
        self.exchange(&mut conn, request)
            .await
            .map(|(status, body, _)| (status, body))
    }

    /// Connects and shakes hands, nothing more: records the certificate's
    /// fingerprint before any secret is sent.
    pub async fn handshake(&self) -> anyhow::Result<()> {
        let mut conn = self.conn.lock().await;
        *conn = Some(self.connect().await?);
        Ok(())
    }

    /// One request on a connection of its own, the whole answer: status,
    /// headers (a session cookie) and body (at most [`MAX_BODY`]).
    pub async fn exchange_full(
        &self,
        request: Request<Full<Bytes>>,
        wait: Duration,
    ) -> anyhow::Result<(StatusCode, http::HeaderMap, Bytes)> {
        let mut sender = self.connect().await?;
        let response = tokio::time::timeout(wait, sender.send_request(request))
            .await
            .with_context(|| format!("{} did not answer in time", self.host))??;
        let status = response.status();
        let headers = response.headers().clone();
        let body = tokio::time::timeout(wait, read_body(response.into_body(), MAX_BODY))
            .await
            .with_context(|| format!("{} did not answer in time", self.host))??;
        Ok((status, headers, body))
    }

    /// A long answer (a video) on a connection of its own, whatever its
    /// status: its head within `wait`, its body streamed as it comes.
    pub async fn stream_response(
        &self,
        request: Request<Full<Bytes>>,
        wait: Duration,
    ) -> anyhow::Result<http::Response<Incoming>> {
        let mut sender = self.connect().await?;
        tokio::time::timeout(wait, sender.send_request(request))
            .await
            .with_context(|| format!("{} did not answer in time", self.host))?
            .map_err(Into::into)
    }

    /// A long-lived response (event stream) on a dedicated connection. Its
    /// length has no end by design: the caller bounds what it buffers.
    pub async fn stream(&self, request: Request<Full<Bytes>>) -> anyhow::Result<Incoming> {
        let mut sender = self.connect().await?;
        let response = tokio::time::timeout(TIMEOUT, sender.send_request(request))
            .await
            .context("stream timeout")??;
        if !response.status().is_success() {
            bail!("stream refused: {}", response.status());
        }
        Ok(response.into_body())
    }
}

fn clone_request(request: &Request<Full<Bytes>>) -> Request<Full<Bytes>> {
    let mut copy = Request::builder()
        .method(request.method().clone())
        .uri(request.uri().clone())
        .version(request.version())
        .body(request.body().clone())
        .expect("valid request");
    *copy.headers_mut() = request.headers().clone();
    copy
}

/// A JSON body for a request builder.
pub fn json_body(
    builder: http::request::Builder,
    body: &serde_json::Value,
) -> anyhow::Result<Request<Full<Bytes>>> {
    Ok(builder
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))?)
}

/// A plain text body for a request builder (`content_type` as the device
/// wants it).
pub fn text_body(
    builder: http::request::Builder,
    content_type: &str,
    body: String,
) -> anyhow::Result<Request<Full<Bytes>>> {
    Ok(builder
        .header("content-type", content_type)
        .body(Full::new(Bytes::from(body)))?)
}

/// An empty body for a request builder.
pub fn empty(builder: http::request::Builder) -> anyhow::Result<Request<Full<Bytes>>> {
    Ok(builder.body(Full::new(Bytes::new()))?)
}

/// One plain-HTTP request to a LAN device (UPnP, local JSON APIs), on its
/// own connection: devices like these often close idle ones.
pub async fn plain(
    host: &str,
    port: u16,
    request: Request<Full<Bytes>>,
) -> anyhow::Result<(StatusCode, Bytes)> {
    plain_with_headers(host, port, request)
        .await
        .map(|(status, _, body)| (status, body))
}

/// Same, with the answer's headers (cookies, challenges).
pub async fn plain_with_headers(
    host: &str,
    port: u16,
    request: Request<Full<Bytes>>,
) -> anyhow::Result<(StatusCode, http::HeaderMap, Bytes)> {
    plain_waiting(host, port, request, TIMEOUT).await
}

/// One plain-HTTP request that may take longer than [`TIMEOUT`] to answer
/// (a WebRTC peer gathering its addresses before it answers an offer).
pub async fn plain_within(
    host: &str,
    port: u16,
    request: Request<Full<Bytes>>,
    wait: Duration,
) -> anyhow::Result<(StatusCode, Bytes)> {
    plain_waiting(host, port, request, wait)
        .await
        .map(|(status, _, body)| (status, body))
}

async fn plain_waiting(
    host: &str,
    port: u16,
    request: Request<Full<Bytes>>,
    wait: Duration,
) -> anyhow::Result<(StatusCode, http::HeaderMap, Bytes)> {
    let exchange = async {
        let tcp = TcpStream::connect((host, port))
            .await
            .with_context(|| format!("cannot reach {host}:{port}"))?;
        // Embedded HTTP servers are not always RFC-tolerant: a Tapo L530
        // answers 400 to `content-length:` and 200 to `Content-Length:`
        // (as Daikin's BRP069 does for `host:`, see moli-profile).
        let (mut sender, connection) = http1::Builder::new()
            .title_case_headers(true)
            .handshake(TokioIo::new(tcp))
            .await?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let response = sender.send_request(request).await?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = read_body(response.into_body(), MAX_BODY).await?;
        anyhow::Ok((status, headers, body))
    };
    tokio::time::timeout(wait, exchange)
        .await
        .with_context(|| format!("{host} did not answer in time"))?
}

/// A long plain-HTTP answer (a video) from a LAN service, on its own
/// connection, whatever its status: its head within `wait`, its body
/// streamed as it comes.
pub async fn plain_stream(
    host: &str,
    port: u16,
    request: Request<Full<Bytes>>,
    wait: Duration,
) -> anyhow::Result<http::Response<Incoming>> {
    let exchange = async {
        let tcp = TcpStream::connect((host, port))
            .await
            .with_context(|| format!("cannot reach {host}:{port}"))?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(tcp)).await?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        anyhow::Ok(sender.send_request(request).await?)
    };
    tokio::time::timeout(wait, exchange)
        .await
        .with_context(|| format!("{host} did not answer in time"))?
}

/// Connection establishment failed before any HTTP request could be sent.
/// Only the TCP/DNS stage can produce this marker; timeouts after connection
/// and response failures remain ambiguous for rotating credentials.
#[derive(Debug)]
pub struct RequestNotDispatched(std::io::Error);

impl std::fmt::Display for RequestNotDispatched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("request not dispatched: connection failed")
    }
}
impl std::error::Error for RequestNotDispatched {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// One request to a web API (an LLM, a cloud service), on its own
/// connection: TLS checked against the public CAs when `tls`, the whole
/// exchange within `limit`, the answer capped at `max_body` bytes. The
/// `host` header is added when missing.
pub async fn web(
    host: &str,
    port: u16,
    tls: bool,
    request: Request<Full<Bytes>>,
    limit: Duration,
    max_body: usize,
) -> anyhow::Result<(StatusCode, Bytes)> {
    let exchange = async {
        let (status, body) = web_stream(host, port, tls, request, limit).await?;
        let body = http_body_util::Limited::new(body, max_body)
            .collect()
            .await
            .map_err(|e| anyhow::anyhow!("{host}: {e}"))?
            .to_bytes();
        anyhow::Ok((status, body))
    };
    tokio::time::timeout(limit, exchange)
        .await
        .with_context(|| format!("{host} did not answer in time"))?
}

/// Like [`web`], with the answer's headers too (a service that sets cookies).
pub async fn web_with_headers(
    host: &str,
    port: u16,
    tls: bool,
    request: Request<Full<Bytes>>,
    limit: Duration,
    max_body: usize,
) -> anyhow::Result<(StatusCode, http::HeaderMap, Bytes)> {
    let exchange = async {
        let (head, body) = web_response(host, port, tls, request, limit)
            .await?
            .into_parts();
        let body = http_body_util::Limited::new(body, max_body)
            .collect()
            .await
            .map_err(|e| anyhow::anyhow!("{host}: {e}"))?
            .to_bytes();
        anyhow::Ok((head.status, head.headers, body))
    };
    tokio::time::timeout(limit, exchange)
        .await
        .with_context(|| format!("{host} did not answer in time"))?
}

/// Like [`web`], but the answer's body is handed over as it arrives (audio
/// played while it is made): `limit` bounds the wait for the answer's head
/// only, the caller bounds the body (time and size).
pub async fn web_stream(
    host: &str,
    port: u16,
    tls: bool,
    request: Request<Full<Bytes>>,
    limit: Duration,
) -> anyhow::Result<(StatusCode, Incoming)> {
    let response = web_response(host, port, tls, request, limit).await?;
    Ok((response.status(), response.into_body()))
}

/// The answer's head (and its body, still to read), within `limit`.
async fn web_response(
    host: &str,
    port: u16,
    tls: bool,
    mut request: Request<Full<Bytes>>,
    limit: Duration,
) -> anyhow::Result<http::Response<Incoming>> {
    if !request.headers().contains_key(http::header::HOST) {
        let value = if (tls && port == 443) || (!tls && port == 80) {
            host.to_owned()
        } else {
            format!("{host}:{port}")
        };
        request
            .headers_mut()
            .insert(http::header::HOST, value.parse().context("host header")?);
    }
    let exchange = async {
        let tcp = TcpStream::connect((host, port))
            .await
            .map_err(RequestNotDispatched)
            .with_context(|| format!("cannot reach {host}:{port}"))?;
        let response = if tls {
            let name = ServerName::try_from(host.to_owned()).context("host name")?;
            let stream = TlsConnector::from(public_tls())
                .connect(name, tcp)
                .await
                .with_context(|| format!("{host}: TLS"))?;
            let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            sender.send_request(request).await?
        } else {
            let (mut sender, connection) = http1::handshake(TokioIo::new(tcp)).await?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            sender.send_request(request).await?
        };
        anyhow::Ok(response)
    };
    tokio::time::timeout(limit, exchange)
        .await
        .with_context(|| format!("{host} did not answer in time"))?
}

/// An `http(s)://host[:port]/path?query` address, for [`web`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebUrl {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// Path and query, starting with `/`.
    pub path: String,
}

impl WebUrl {
    pub fn parse(url: &str) -> anyhow::Result<Self> {
        let url = url.trim();
        let (tls, rest) = if let Some(rest) = url.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            (false, rest)
        } else {
            bail!("the address must start with https:// or http://");
        };
        let cut = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(cut);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().context("invalid port")?),
            None => (authority, if tls { 443 } else { 80 }),
        };
        if host.is_empty() || host.contains('@') {
            bail!("the address has no usable host");
        }
        let path = if path.is_empty() {
            "/".to_owned()
        } else if path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_owned()
        };
        Ok(Self {
            tls,
            host: host.to_owned(),
            port,
            path,
        })
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    /// From supermomo31's Cast work (#129): one identity, two signatures
    /// over two TLS certificates in turn.
    #[test]
    fn a_cast_identity_signs_each_tls_certificate_but_no_replay_nor_stranger() {
        let cert = hex(
            "308202e8308201d0a0030201020214499e23948a2a70f7e2dc330c87cd82946bb4bd66300d06092a864886f70d01010b050030143112301006035504030c09636173742d74657374301e170d3236313130333230313730355a170d3236313130343230313730355a30143112301006035504030c09636173742d7465737430820122300d06092a864886f70d01010105000382010f003082010a0282010100985fd9c83a2feafc952f86d588266fe4f6f09735dd62205824b79da91c2cd5478c53927b0ec1ac818bf02d0ea6798e9c88b8412ea78779ff314c98e5ab226b51cdb0ac7a00626bb99cb04f3eeab5a5a053b396f06eb8c99a107f9c7a2ff790415842798c6d7a1a889a227d18824c36ec0f56b3c72ee73358fd9835afe83845ae07fe58fc9c785abfd5d9c58f079fea4526059c27d7818961767067d7b144c372a588dd6d16f718b69c0d898238a437952f9fba95a52dbe8e1b0160068ad1e304a00811f032d03930a4a28e81c43637ea213744630b494ebff508bc27f1bc33dbc1c37c9386bd979c0b793ed016fe19bcdf18d6911db5c3f36931d796fa79a4290203010001a3323030301d0603551d0e0416041418ac473870e4e21f36f03081c2d3eedfbb0efd78300f0603551d130101ff040530030101ff300d06092a864886f70d01010b050003820101005ac744724ed068091fe2025485abf42cd43a595185852423db0e9e497cac4b398194dc49389c203622130d0b41e5a4cfaab8856b5c7928439c42ac16522f7a970082574b96769def6a1f76a9e29975d895bdafcb9f689c2ac754356b4d288fb71d7436e25532673a101bca8758d918e07a7f1474410f9ce4b3dc29db8ade02e2eaffa53c16010e76f238e615e372f3e4e1845c919ceb238fdfbd6a7e8ccf4a337df6e088587733671b4f1b3c2da2ebc277216672d64ea61e65b43a9e92fb9640255d2bb0a40c9c35d0ed29b8c42887f000feb2dab2f50fac58a20f7a9174f6e90632d13c38faeb1c736171f2bd228ce4d564a722ecee1af062a5de080db7a391",
        );
        let before = hex(
            "71e52e8a32857f9ba9f5bbbfe376780296d847116f05d6b70d7a623270f6f853646f73ca7ddd84a21853776d79e74b1e1ffc7218bb5ab5ed377bfbc48197b85cbf1ce97d676eebe8ea7690f76a44b0fb659fdfbc5600921b847406037ff8aa8ad13f9d3ebf2f85ed42bd811af543d26699b4e4fe189d6bde108d852d8140193801bea7114884f97bef91b6e1c1c81aca247d1686b339a6f3afa6b1234950e127e21cc25ff3520c13dc260e886905ba76e7256362f6f6e60a54d2ad75ca40b8c748d6d454db93e2d27a5f166dcf77c26bb9d261a8772618120dcb0ba78ff987237686f670465d82d44d99f545c8802f2fc1ac1ca5dca443e7d299a24d505916b6",
        );
        let after = hex(
            "439d3f6c6e84d0756a48865a0ed0ecf789cad26f74a7437ea00f8928403469638b810c3e4ed002cd779583aba7ce12dddea3147198ed595ed737dbd922af2ef72b685e8bd8d9136ae0067b393db9dcc5fdf6dc4ffd722bd4dc464af22c4e7d56cab526119d2bba6161f0b80b310490d0570501c7d84959f26ced3fc1dfbc26c801f58126b85281273227ee4a412437ff556d6aa183ec9078a490b5556c7a87b0922e512658f0d4db82c3c74c6083fae7deefcb58b9f39d70cbb5b833a7bfe56d193b787d722c5262ec01293019536cbc294d86da2b2f79f795018ad8d72418403a3c9508196205cde07e3bc6efb7a724786dece5a46f763d6c214ff61098f3f9",
        );
        let pin = certificate_fingerprint(&cert);
        assert!(verify_cast_signature(&cert, &pin, b"nonce:tls-before", &before).is_ok());
        assert!(verify_cast_signature(&cert, &pin, b"nonce:tls-after", &after).is_ok());
        assert!(verify_cast_signature(&cert, &pin, b"nonce:tls-after", &before).is_err());
        assert!(verify_cast_signature(&cert, &pin, b"another-nonce:tls-after", &after).is_err());
        assert!(verify_cast_signature(&cert, &"0".repeat(64), b"nonce:tls-after", &after).is_err());
        assert_eq!(
            certificate_validity(&cert),
            Some(("261103201705Z".into(), "261104201705Z".into()))
        );
    }

    /// The verifier only hashes the certificate's bytes: any bytes will do.
    fn verify(tls: &PinnedTls, cert: Vec<u8>) -> Result<ServerCertVerified, rustls::Error> {
        tls.pin.verify_server_cert(
            &CertificateDer::from(cert),
            &[],
            &ServerName::try_from("bridge").unwrap(),
            &[],
            UnixTime::now(),
        )
    }

    #[test]
    fn first_certificate_is_pinned_then_enforced() {
        let tls = PinnedTls::new(None).unwrap();
        assert_eq!(tls.pinned_fingerprint(), None);
        assert!(verify(&tls, vec![1, 2, 3]).is_ok());
        let pinned = tls.pinned_fingerprint().unwrap();
        assert_eq!(tls.seen_fingerprint().as_ref(), Some(&pinned));

        let refused = verify(&tls, vec![4, 5, 6]).unwrap_err();
        assert!(refused.to_string().contains(PIN_MISMATCH), "{refused}");
        assert_eq!(tls.pinned_fingerprint().as_ref(), Some(&pinned));
        assert!(verify(&tls, vec![1, 2, 3]).is_ok());
    }

    #[test]
    fn recorded_fingerprint_is_normalized() {
        let hex = fingerprint(&CertificateDer::from(vec![1, 2, 3]));
        let typed = hex
            .to_uppercase()
            .as_bytes()
            .chunks(2)
            .map(|pair| String::from_utf8_lossy(pair).into_owned())
            .collect::<Vec<_>>()
            .join(":");
        let tls = PinnedTls::new(Some(typed)).unwrap();
        assert_eq!(tls.pinned_fingerprint().as_ref(), Some(&hex));
        assert!(verify(&tls, vec![1, 2, 3]).is_ok());
        assert!(verify(&tls, vec![4, 5, 6]).is_err());
    }
}

#[cfg(test)]
mod plain_tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    #[tokio::test]
    async fn lan_requests_send_title_case_headers() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let device = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut seen = Vec::new();
            let mut buf = [0u8; 1024];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                seen.extend_from_slice(&buf[..n]);
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8_lossy(&seen).into_owned()
        });
        let request = Request::post("/app/handshake1")
            .header("host", "127.0.0.1")
            .header("content-type", "application/octet-stream")
            .body(Full::new(Bytes::from_static(&[0; 16])))
            .unwrap();
        let (status, _) = plain("127.0.0.1", port, request).await.unwrap();
        assert_eq!(status, StatusCode::OK);
        let head = device.await.unwrap();
        for header in ["Host: ", "Content-Type: ", "Content-Length: 16"] {
            assert!(head.contains(header), "{header:?} missing from {head:?}");
        }
    }
}

#[cfg(test)]
mod provider_tests {
    use super::*;
    use rustls::NamedGroup;

    #[test]
    fn appliances_are_offered_x25519_first_and_p384_last() {
        let groups = |pinned: &PinnedTls| {
            let provider = pinned.config.crypto_provider();
            provider
                .kx_groups
                .iter()
                .map(|group| group.name())
                .collect::<Vec<_>>()
        };
        let pinned = PinnedTls::new(None).unwrap();
        assert_eq!(
            groups(&pinned),
            [
                NamedGroup::X25519,
                NamedGroup::secp256r1,
                NamedGroup::secp384r1
            ]
        );
    }
}

#[cfg(test)]
mod body_tests {
    use super::*;

    #[tokio::test]
    async fn bodies_are_capped() {
        let body = Full::new(Bytes::from(vec![0u8; 10]));
        assert_eq!(read_body(body.clone(), 10).await.unwrap().len(), 10);
        let refused = read_body(body, 9).await.unwrap_err();
        assert!(refused.is::<BodyTooLarge>());
        assert_eq!(refused.to_string(), "body too large (over 9 bytes)");
        assert_eq!(
            BodyTooLarge(MAX_BODY).to_string(),
            "body too large (over 4 MiB)"
        );
    }
}

#[cfg(test)]
mod web_url_tests {
    use super::WebUrl;

    #[test]
    fn addresses_parse() {
        let u = WebUrl::parse("https://n8n.example.fr/webhook/abc?x=1").unwrap();
        assert_eq!(
            (u.tls, u.host.as_str(), u.port, u.path.as_str()),
            (true, "n8n.example.fr", 443, "/webhook/abc?x=1")
        );
        let l = WebUrl::parse("http://192.168.0.62:5678").unwrap();
        assert_eq!((l.tls, l.port, l.path.as_str()), (false, 5678, "/"));
        assert!(WebUrl::parse("ftp://x").is_err());
        assert!(WebUrl::parse("https://user@host/").is_err());
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;

    fn request() -> Request<Full<Bytes>> {
        Request::builder()
            .method("POST")
            .uri("/rotate")
            .body(Full::new(Bytes::from_static(b"test")))
            .unwrap()
    }

    #[tokio::test]
    async fn refused_connection_is_provably_not_dispatched() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let error = web_with_headers(
            "127.0.0.1",
            port,
            false,
            request(),
            Duration::from_secs(2),
            1024,
        )
        .await
        .unwrap_err();
        assert!(error.is::<RequestNotDispatched>());
    }

    #[tokio::test]
    async fn failed_name_resolution_is_provably_not_dispatched() {
        let error = web_with_headers(
            "invalid hostname",
            443,
            true,
            request(),
            // Longer than a failed lookup: musl waits out its 5 s resolver
            // timeout even when the server refuses at once.
            Duration::from_secs(30),
            1024,
        )
        .await
        .unwrap_err();
        assert!(error.is::<RequestNotDispatched>());
    }

    #[tokio::test]
    async fn lost_response_and_deadline_after_connection_are_ambiguous() {
        for lose_response in [true, false] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0u8; 1024];
                let read = tokio::io::AsyncReadExt::read(&mut stream, &mut bytes)
                    .await
                    .unwrap();
                assert!(read > 0);
                if !lose_response {
                    std::future::pending::<()>().await;
                }
            });
            let error = web_with_headers(
                "127.0.0.1",
                port,
                false,
                request(),
                Duration::from_millis(100),
                1024,
            )
            .await
            .unwrap_err();
            assert!(!error.is::<RequestNotDispatched>());
            server.abort();
        }
    }

    /// A certificate signed by the maker's own authority: taken with that
    /// authority and the name it bears (reached at another address), refused
    /// with another name or another authority. Nothing is pinned.
    #[tokio::test]
    async fn an_authority_of_its_own_checks_the_chain_and_the_name() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let authority = |name: &str| {
            let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
            params
                .distinguished_name
                .push(rcgen::DnType::CommonName, name);
            params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
            rcgen::CertifiedIssuer::self_signed(params, rcgen::KeyPair::generate().unwrap())
                .unwrap()
        };
        let maker = authority("Maker Root CA");
        let stranger = authority("Another Root CA");
        let box_key = rcgen::KeyPair::generate().unwrap();
        let leaf = rcgen::CertificateParams::new(vec!["box.example".to_owned()])
            .unwrap()
            .signed_by(&box_key, &maker)
            .unwrap();
        let server = rustls::ServerConfig::builder_with_provider(tls_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(box_key.serialize_der()).into(),
            )
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
            while let Ok((socket, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(socket).await else {
                        return;
                    };
                    let mut buf = vec![0; 4096];
                    let _ = stream.read(&mut buf).await;
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok")
                        .await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        let get = |https: &PinnedHttps| empty(https.request(http::Method::GET, "/")).unwrap();

        let good = PinnedHttps::with_roots("127.0.0.1", port, "box.example", &maker.pem()).unwrap();
        let (status, body) = good.send(get(&good)).await.unwrap();
        assert_eq!((status.as_u16(), &body[..]), (200, &b"ok"[..]));
        assert_eq!(good.seen_fingerprint(), None, "nothing pinned");

        let name =
            PinnedHttps::with_roots("127.0.0.1", port, "other.example", &maker.pem()).unwrap();
        assert!(name.send(get(&name)).await.is_err(), "another name");
        let stranger =
            PinnedHttps::with_roots("127.0.0.1", port, "box.example", &stranger.pem()).unwrap();
        assert!(
            stranger.send(get(&stranger)).await.is_err(),
            "another authority"
        );
        assert!(PinnedHttps::with_roots("127.0.0.1", port, "box.example", "").is_err());
    }
}
