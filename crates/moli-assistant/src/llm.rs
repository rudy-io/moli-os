//! OpenAI-compatible endpoints: OpenAI itself, Mistral, a local Ollama…
//! Three calls: chat completions (with tools), transcription and speech.

use std::time::Duration;

use anyhow::{Context as _, bail};
use http::{Method, Request};
use http_body_util::{BodyExt as _, Full};
use moli_net::Body as Bytes;
use serde_json::Value as Json;

const CHAT_LIMIT: Duration = Duration::from_secs(45);
/// A web search reads pages before it answers.
const SEARCH_LIMIT: Duration = Duration::from_secs(30);
const LISTEN_LIMIT: Duration = Duration::from_secs(30);
const SPEAK_LIMIT: Duration = Duration::from_secs(20);
/// A streamed voice: its first bytes come within this, or the house's voice speaks.
const SPEAK_HEAD: Duration = Duration::from_secs(10);
const CHECK_LIMIT: Duration = Duration::from_secs(10);
const MAX_ANSWER: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    tls: bool,
    host: String,
    port: u16,
    /// Path prefix (`/v1`), without a trailing slash; empty for none.
    base: String,
}

impl Endpoint {
    pub(crate) fn parse(url: &str) -> anyhow::Result<Self> {
        let (tls, rest) = if let Some(rest) = url.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            (false, rest)
        } else {
            bail!("base_url must start with https:// or http://");
        };
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().context("base_url: invalid port")?),
            None => (authority, if tls { 443 } else { 80 }),
        };
        if host.is_empty() {
            bail!("base_url has no host");
        }
        let path = path.trim_matches('/');
        Ok(Self {
            tls,
            host: host.to_owned(),
            port,
            base: if path.is_empty() {
                String::new()
            } else {
                format!("/{path}")
            },
        })
    }

    /// The host requests go to (a name or an address, without the port).
    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    /// Plain HTTP only makes sense for a model on the local network: no key
    /// is required there, and none is ever sent (it would travel in clear).
    pub(crate) fn is_local(&self) -> bool {
        !self.tls
    }

    /// Whether the host is at home: a loopback or private address,
    /// `localhost`, a bare name (a container, a machine of the LAN) or a
    /// `.local` / `.lan` name. The address says it, not the lack of TLS.
    pub(crate) fn at_home(&self) -> bool {
        host_at_home(&self.host)
    }

    fn request(
        &self,
        key: Option<&str>,
        tail: &str,
        content_type: &str,
        accept: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<Request<Full<Bytes>>> {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(format!("{}{tail}", self.base))
            .header("content-type", content_type)
            .header("accept", accept);
        // Over TLS only, whatever the vault holds.
        if let Some(key) = key.filter(|_| self.tls) {
            builder = builder.header("authorization", format!("Bearer {key}"));
        }
        Ok(builder.body(Full::new(Bytes::from(body)))?)
    }

    /// The provider's own words, never the request (it holds the key).
    fn refused(&self, status: http::StatusCode, answer: &[u8]) -> anyhow::Error {
        let json: Json = serde_json::from_slice(answer).unwrap_or(Json::Null);
        let message = json["error"]["message"].as_str().map_or_else(
            || String::from_utf8_lossy(&answer[..answer.len().min(200)]).into_owned(),
            str::to_owned,
        );
        anyhow::anyhow!("{}: HTTP {} {message}", self.host, status.as_u16())
    }

    /// The raw answer of a POST; the provider's own error words otherwise.
    async fn send(
        &self,
        key: Option<&str>,
        tail: &str,
        content_type: &str,
        accept: &str,
        body: Vec<u8>,
        limit: Duration,
    ) -> anyhow::Result<Bytes> {
        let request = self.request(key, tail, content_type, accept, body)?;
        let (status, answer) =
            moli_net::web(&self.host, self.port, self.tls, request, limit, MAX_ANSWER).await?;
        if !status.is_success() {
            return Err(self.refused(status, &answer));
        }
        Ok(answer)
    }

    async fn post(
        &self,
        key: Option<&str>,
        tail: &str,
        content_type: &str,
        body: Vec<u8>,
        limit: Duration,
    ) -> anyhow::Result<Json> {
        let answer = self
            .send(key, tail, content_type, "application/json", body, limit)
            .await?;
        let json: Json = serde_json::from_slice(&answer).unwrap_or(Json::Null);
        if json.is_null() {
            bail!("{}: the answer is not JSON", self.host);
        }
        Ok(json)
    }

    /// Text to speech (`/audio/speech`): MP3 bytes. `style` steers the
    /// voice (models that take instructions); empty = none. `speed` 1 = the
    /// model's own pace.
    pub(crate) async fn speech(
        &self,
        key: Option<&str>,
        model: &str,
        voice: &str,
        style: &str,
        speed: f64,
        text: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let body = speech_body(model, voice, style, speed, text, "mp3");
        let audio = self
            .send(
                key,
                "/audio/speech",
                "application/json",
                "audio/mpeg",
                body,
                SPEAK_LIMIT,
            )
            .await?;
        anyhow::ensure!(!audio.is_empty(), "{}: empty audio", self.host);
        Ok(audio.to_vec())
    }

    /// The same as it is made, in `format` (`pcm`: raw 16-bit, 24 kHz mono;
    /// `mp3`), handed over chunk by chunk, so the voice starts before the
    /// sentence is whole. Bounded here up to the answer's head; the caller
    /// bounds the rest.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn speech_stream(
        &self,
        key: Option<&str>,
        model: &str,
        voice: &str,
        style: &str,
        speed: f64,
        format: &str,
        text: &str,
    ) -> anyhow::Result<moli_net::Incoming> {
        let body = speech_body(model, voice, style, speed, text, format);
        let accept = if format == "mp3" {
            "audio/mpeg"
        } else {
            "audio/pcm"
        };
        let request = self.request(key, "/audio/speech", "application/json", accept, body)?;
        let (status, audio) =
            moli_net::web_stream(&self.host, self.port, self.tls, request, SPEAK_HEAD).await?;
        if !status.is_success() {
            let answer = tokio::time::timeout(
                SPEAK_HEAD,
                http_body_util::Limited::new(audio, 64 * 1024).collect(),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .map(http_body_util::Collected::to_bytes)
            .unwrap_or_default();
            return Err(self.refused(status, &answer));
        }
        Ok(audio)
    }

    /// Whether the provider accepts `key` (`GET /models`): `false` for a
    /// refused key, an error when the provider cannot be reached.
    pub(crate) async fn check(&self, key: &str) -> anyhow::Result<bool> {
        let request = self.models(key)?;
        let (status, _) = moli_net::web(
            &self.host,
            self.port,
            self.tls,
            request,
            CHECK_LIMIT,
            MAX_ANSWER,
        )
        .await?;
        self.accepts(status)
    }

    /// `GET /models` with `key`: over TLS only, a key never travels in clear.
    fn models(&self, key: &str) -> anyhow::Result<Request<Full<Bytes>>> {
        anyhow::ensure!(self.tls, "{}: a key is only sent over https", self.host);
        Ok(Request::builder()
            .method(Method::GET)
            .uri(format!("{}/models", self.base))
            .header("accept", "application/json")
            .header("authorization", format!("Bearer {key}"))
            .body(Full::new(Bytes::new()))?)
    }

    /// The provider's verdict on a key, by the status of its answer.
    fn accepts(&self, status: http::StatusCode) -> anyhow::Result<bool> {
        match status.as_u16() {
            200..=299 => Ok(true),
            401 | 403 => Ok(false),
            other => bail!("{}: HTTP {other}", self.host),
        }
    }

    pub(crate) async fn chat(&self, key: Option<&str>, body: &Json) -> anyhow::Result<Json> {
        self.post(
            key,
            "/chat/completions",
            "application/json",
            body.to_string().into_bytes(),
            CHAT_LIMIT,
        )
        .await
    }

    /// A question answered from the web (`/responses` with `web_search`).
    pub(crate) async fn respond(&self, key: Option<&str>, body: &Json) -> anyhow::Result<Json> {
        self.post(
            key,
            "/responses",
            "application/json",
            body.to_string().into_bytes(),
            SEARCH_LIMIT,
        )
        .await
    }

    /// Speech to text (`/audio/transcriptions`), in the house's language, with
    /// the names it may hear. A provider that refuses them (HTTP 400) is asked
    /// again without: a name less well written beats no dictation.
    pub(crate) async fn transcribe(
        &self,
        key: Option<&str>,
        model: &str,
        audio: &[u8],
        mime: &str,
        vocabulary: &[String],
    ) -> anyhow::Result<String> {
        match self
            .transcribe_once(key, model, audio, mime, vocabulary)
            .await
        {
            Err(e) if !vocabulary.is_empty() && e.to_string().contains("HTTP 400") => {
                tracing::warn!(error = %e, "transcription asked again without the house's names");
                self.transcribe_once(key, model, audio, mime, &[]).await
            }
            heard => heard,
        }
    }

    async fn transcribe_once(
        &self,
        key: Option<&str>,
        model: &str,
        audio: &[u8],
        mime: &str,
        vocabulary: &[String],
    ) -> anyhow::Result<String> {
        let boundary = format!("moli{:x}", moli_core::now_ms());
        let ext = match mime {
            "audio/ogg" => "ogg",
            "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
            "audio/mpeg" => "mp3",
            "audio/wav" | "audio/x-wav" => "wav",
            _ => "webm",
        };
        // The provider wants the two-letter code (`fr`, `en`).
        let house = moli_i18n::language();
        let language = house.split(['-', '_']).next().unwrap_or(&house);
        let mut body = Vec::with_capacity(audio.len() + 512);
        let mut fields = vec![("model", model), ("response_format", "json")];
        let hint = hint(vocabulary);
        // OpenAI's current model takes lists; the others one language and a
        // sentence of context.
        if model.starts_with("gpt-transcribe") {
            fields.push(("languages[]", language));
            fields.extend(vocabulary.iter().map(|w| ("keywords[]", w.as_str())));
        } else {
            fields.push(("language", language));
            if !hint.is_empty() {
                fields.push(("prompt", &hint));
            }
        }
        for (name, value) in fields {
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                    .as_bytes(),
            );
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"voix.{ext}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(audio);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let answer = self
            .post(
                key,
                "/audio/transcriptions",
                &format!("multipart/form-data; boundary={boundary}"),
                body,
                LISTEN_LIMIT,
            )
            .await?;
        Ok(answer["text"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned())
    }
}

/// The names as a prompt: Whisper reads 224 tokens of it at most.
fn hint(vocabulary: &[String]) -> String {
    const MAX: usize = 500;
    let mut out = String::new();
    for word in vocabulary {
        if out.len() + word.len() > MAX {
            break;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(word);
    }
    out
}

/// The body of a speech request; `format` as the provider names it.
fn speech_body(
    model: &str,
    voice: &str,
    style: &str,
    speed: f64,
    text: &str,
    format: &str,
) -> Vec<u8> {
    let mut body = serde_json::json!({
        "model": model,
        "voice": voice,
        "input": text,
        "response_format": format,
    });
    if !style.is_empty() {
        body["instructions"] = serde_json::json!(style);
    }
    if (speed - 1.0).abs() > f64::EPSILON {
        body["speed"] = serde_json::json!(speed);
    }
    body.to_string().into_bytes()
}

/// Whether `host` is at home (see [`Endpoint::at_home`]): the same rule for
/// every address Moli judges, whoever read it.
pub(crate) fn host_at_home(host: &str) -> bool {
    // An IPv6 literal keeps its brackets in the parsed host.
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    // A name without a dot made only of digits is an IPv4 address for the
    // resolver (`134744072`, `0x08080808` = 8.8.8.8): judged as one.
    let number = legacy_ipv4(host).map(std::net::IpAddr::V4);
    if let Some(ip) = number.or_else(|| host.parse::<std::net::IpAddr>().ok()) {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => {
                let first = v6.segments()[0];
                v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
            }
        };
    }
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || !host.contains('.')
        || matches!(host.rsplit_once('.'), Some((_, "local" | "lan")))
}

/// A dotless IPv4 address as `inet_aton` reads it: decimal, octal (`0…`) or
/// hexadecimal (`0x…`). `None` for a name. A number too big for an address
/// gives `0.0.0.0`: a number is never taken for a name at home.
fn legacy_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    let lower = host.to_ascii_lowercase();
    let value = if let Some(hex) = lower.strip_prefix("0x") {
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    } else {
        if lower.is_empty() || !lower.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        match lower.strip_prefix('0') {
            Some(octal) if !octal.is_empty() => u32::from_str_radix(octal, 8).ok(),
            _ => lower.parse::<u32>().ok(),
        }
    };
    Some(value.map_or(std::net::Ipv4Addr::UNSPECIFIED, std::net::Ipv4Addr::from))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{Endpoint, Method};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// One HTTP exchange: answers `status` with `body`, gives back the request.
    pub(crate) async fn fake_http(
        status: u16,
        body: &'static [u8],
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_request(&mut socket).await;
            answer(&mut socket, status, body).await;
            request
        });
        (url, task)
    }

    /// A provider for several requests in a row: `answers` in turn (500
    /// once they run out); keeps every request.
    pub(crate) async fn fake_provider(
        answers: Vec<String>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = asked.clone();
        tokio::spawn(async move {
            for i in 0.. {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let request = read_request(&mut socket).await;
                kept.lock().unwrap().push(request);
                match answers.get(i) {
                    Some(body) => answer(&mut socket, 200, body.as_bytes()).await,
                    None => answer(&mut socket, 500, br#"{"error":{"message":"no more"}}"#).await,
                }
            }
        });
        (url, asked)
    }

    /// One request, whole (head and body).
    async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            raw.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&raw).to_string();
            if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                let len = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if rest.len() >= len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        String::from_utf8_lossy(&raw).to_string()
    }

    async fn answer(socket: &mut tokio::net::TcpStream, status: u16, body: &[u8]) {
        let head = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
    }

    #[tokio::test]
    async fn speech_returns_the_audio() {
        let (url, task) = fake_http(200, b"ID3fake-mp3").await;
        let audio = Endpoint::parse(&url)
            .unwrap()
            .speech(
                None,
                "gpt-4o-mini-tts",
                "sage",
                "Voix posée.",
                1.2,
                "Bonsoir",
            )
            .await
            .unwrap();
        assert_eq!(audio, b"ID3fake-mp3");
        let request = task.await.unwrap();
        assert!(request.starts_with("POST /v1/audio/speech "), "{request}");
        assert!(request.contains("\"input\":\"Bonsoir\""));
        assert!(request.contains("\"instructions\":\"Voix posée.\""));
        assert!(request.contains("\"response_format\":\"mp3\""));
        assert!(request.contains("\"speed\":1.2"), "{request}");
        // The model's own pace is not asked for.
        let (url, task) = fake_http(200, b"ID3fake-mp3").await;
        Endpoint::parse(&url)
            .unwrap()
            .speech(None, "m", "v", "", 1.0, "Bonsoir")
            .await
            .unwrap();
        assert!(!task.await.unwrap().contains("speed"));
    }

    #[tokio::test]
    async fn speech_to_text_is_asked_in_the_houses_language() {
        let (url, task) = fake_http(200, br#"{"text":" Bonsoir "}"#).await;
        let text = Endpoint::parse(&url)
            .unwrap()
            .transcribe(None, "m", b"RIFFxxxx", "audio/wav", &["Volet Est".into()])
            .await
            .unwrap();
        assert_eq!(text, "Bonsoir");
        let request = task.await.unwrap();
        assert!(
            request.contains("name=\"language\"\r\n\r\nfr\r\n"),
            "{request}"
        );
        assert!(
            request.contains("name=\"prompt\"\r\n\r\nVolet Est\r\n"),
            "{request}"
        );
    }

    #[tokio::test]
    async fn the_current_model_is_given_names_as_keywords() {
        let (url, task) = fake_http(200, br#"{"text":"Bonsoir"}"#).await;
        Endpoint::parse(&url)
            .unwrap()
            .transcribe(
                None,
                "gpt-transcribe",
                b"RIFFxxxx",
                "audio/wav",
                &["Salon".into(), "Volet Est".into()],
            )
            .await
            .unwrap();
        let request = task.await.unwrap();
        for field in [
            "name=\"languages[]\"\r\n\r\nfr\r\n",
            "name=\"keywords[]\"\r\n\r\nSalon\r\n",
            "name=\"keywords[]\"\r\n\r\nVolet Est\r\n",
        ] {
            assert!(request.contains(field), "{request}");
        }
        assert!(!request.contains("name=\"language\""), "{request}");
        assert!(!request.contains("name=\"prompt\""), "{request}");
    }

    #[tokio::test]
    async fn a_key_is_checked_against_the_provider() {
        let openai = Endpoint::parse("https://api.example/v1").unwrap();
        let request = openai.models("sk-good").unwrap();
        assert_eq!(*request.method(), Method::GET);
        assert_eq!(request.uri(), "/v1/models");
        assert_eq!(request.headers()["authorization"], "Bearer sk-good");
        assert!(openai.accepts(http::StatusCode::OK).unwrap());
        assert!(!openai.accepts(http::StatusCode::UNAUTHORIZED).unwrap());
        assert!(!openai.accepts(http::StatusCode::FORBIDDEN).unwrap());
        assert!(
            openai
                .accepts(http::StatusCode::INTERNAL_SERVER_ERROR)
                .is_err()
        );
    }

    /// A key never travels in clear: a plain-http model gets none, and a key
    /// is not even checked there (refused before anything is sent).
    #[tokio::test]
    async fn a_key_never_travels_in_clear() {
        let (url, task) = fake_http(200, br#"{"choices":[]}"#).await;
        let local = Endpoint::parse(&url).unwrap();
        local
            .chat(Some("sk-good"), &serde_json::json!({}))
            .await
            .unwrap();
        let request = task.await.unwrap();
        assert!(!request.contains("sk-good"), "{request}");
        assert!(
            !request.to_ascii_lowercase().contains("authorization"),
            "{request}"
        );
        let (url, task) = fake_http(200, br#"{"data":[]}"#).await;
        assert!(
            Endpoint::parse(&url)
                .unwrap()
                .check("sk-good")
                .await
                .is_err()
        );
        assert!(!task.is_finished(), "nothing was sent");
        task.abort();
        // Over TLS, the key goes with the request.
        let request = Endpoint::parse("https://api.example/v1")
            .unwrap()
            .request(
                Some("sk-good"),
                "/chat/completions",
                "a/b",
                "a/b",
                Vec::new(),
            )
            .unwrap();
        assert_eq!(request.headers()["authorization"], "Bearer sk-good");
    }

    #[tokio::test]
    async fn speech_failure_names_the_provider_error() {
        let (url, _task) = fake_http(500, br#"{"error":{"message":"boom"}}"#).await;
        let err = Endpoint::parse(&url)
            .unwrap()
            .speech(None, "m", "v", "", 1.0, "x")
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("HTTP 500 boom"), "{err}");
    }

    #[test]
    fn at_home_is_a_private_address_not_just_the_lack_of_tls() {
        let home = |url: &str| Endpoint::parse(url).unwrap().at_home();
        assert!(home("http://127.0.0.1:11434/v1"));
        assert!(home("http://192.168.0.20:11434/v1"));
        assert!(home("http://10.1.2.3/v1"));
        assert!(home("http://localhost:11434/v1"));
        assert!(
            home("http://ollama:11434/v1"),
            "a container name has no dot"
        );
        // A dotless number is an IPv4 address for the resolver, not a name.
        assert!(!home("http://134744072/v1"), "8.8.8.8 as one number");
        assert!(!home("http://0x08080808/v1"), "8.8.8.8 in hexadecimal");
        assert!(!home("http://01002004010/v1"), "8.8.8.8 in octal");
        assert!(!home("http://99999999999/v1"), "too big for an address");
        assert!(
            home("http://2130706433:11434/v1"),
            "127.0.0.1 as one number"
        );
        assert!(home("http://0xc0a80014/v1"), "192.168.0.20 in hexadecimal");
        assert!(home("http://cafe:11434/v1"), "a name made of hex letters");
        assert!(home("http://llm.local:11434/v1"));
        assert!(
            !home("http://api.example.com/v1"),
            "plain http to a public host"
        );
        assert!(!home("https://api.openai.com/v1"));
        assert!(
            home("https://192.168.0.20/v1"),
            "it is the address that says it, not the TLS"
        );
        // IPv6 literals keep their brackets in the parsed host.
        assert!(home("http://[::1]:11434/v1"));
        assert!(home("http://[fd00::1]:11434/v1"));
        assert!(home("http://[fe80::1]:11434/v1"));
        assert!(
            !home("http://[2001:db8::1]:11434/v1"),
            "a public IPv6 address is not at home"
        );
    }

    #[test]
    fn endpoints_parse() {
        let openai = Endpoint::parse("https://api.openai.com/v1/").unwrap();
        assert_eq!(openai.host, "api.openai.com");
        assert_eq!(openai.port, 443);
        assert_eq!(openai.base, "/v1");
        assert!(!openai.is_local());

        let ollama = Endpoint::parse("http://192.168.0.20:11434/v1").unwrap();
        assert_eq!((ollama.host.as_str(), ollama.port), ("192.168.0.20", 11434));
        assert!(ollama.is_local());

        let bare = Endpoint::parse("https://llm.example").unwrap();
        assert_eq!(bare.base, "");

        assert!(Endpoint::parse("ftp://x").is_err());
        assert!(Endpoint::parse("https://:443/v1").is_err());
    }
}
