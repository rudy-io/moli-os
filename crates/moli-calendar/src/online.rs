//! An online calendar: its secret iCalendar address (Google's « adresse
//! secrète au format iCal », iCloud's public link, Outlook's published
//! calendar…) is fetched every [`crate::FETCH_EVERY`] and the answer written
//! to the calendar's file, where everything else reads it. The address is a
//! secret (whoever has it reads the calendar): it is never logged nor said,
//! only its host. The last copy stays read while the address does not
//! answer.

use std::hash::{Hash as _, Hasher as _};
use std::path::Path;
use std::time::{Duration, Instant};

use http::header::{ACCEPT, HOST, LOCATION, USER_AGENT};

use crate::{CalendarConfig, MAX_FILE};

/// How long one fetch may take.
const LIMIT: Duration = Duration::from_secs(30);
/// After a failure, tried again sooner than the usual rhythm.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// Redirections followed (iCloud sends to the server that holds the calendar).
const MAX_REDIRECTS: usize = 4;

/// Where an online calendar is: when it was last fetched, and why it could
/// not be.
#[derive(Debug, Default)]
pub struct Fetched {
    /// The address fetched last (its hash: the address itself is not kept
    /// here), and when.
    last: Option<(u64, Instant, bool)>,
    /// Why the last fetch failed, said for a person (without the address).
    pub problem: Option<String>,
}

fn hash(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

impl Fetched {
    /// Fetches `url` into `path` when it is time (never yet, the address
    /// changed, or [`crate::FETCH_EVERY`] since the last time).
    pub async fn maybe_fetch(
        &mut self,
        url: Option<&str>,
        path: &Path,
        calendar: &CalendarConfig,
        instance: &str,
    ) {
        let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) else {
            self.last = None;
            self.problem = Some(moli_i18n::tr!(
                "pilotes.calendar.adresse_absente",
                nom = calendar.name
            ));
            return;
        };
        let key = hash(url);
        let due = match self.last {
            Some((k, at, ok)) if k == key => {
                at.elapsed() >= if ok { crate::FETCH_EVERY } else { RETRY }
            }
            _ => true,
        };
        if !due {
            return;
        }
        let outcome = async {
            let body = fetch(url).await?;
            write(path, &body).await.map_err(|e| e.to_string())?;
            Ok::<usize, String>(body.len())
        }
        .await;
        match outcome {
            Ok(bytes) => {
                tracing::info!(
                    instance,
                    calendar = calendar.id,
                    bytes,
                    "online calendar fetched"
                );
                self.problem = None;
                self.last = Some((key, Instant::now(), true));
            }
            Err(error) => {
                tracing::warn!(instance, calendar = calendar.id, %error, "online calendar not fetched");
                self.problem = Some(moli_i18n::tr!(
                    "pilotes.calendar.adresse_injoignable",
                    nom = calendar.name,
                    erreur = error
                ));
                self.last = Some((key, Instant::now(), false));
            }
        }
    }
}

/// `webcal://` (what calendars give to subscribe) is `https://`.
#[must_use]
pub fn normalized(url: &str) -> String {
    let url = url.trim();
    match url.get(..9) {
        Some(head) if head.eq_ignore_ascii_case("webcal://") => format!("https://{}", &url[9..]),
        _ => url.to_owned(),
    }
}

/// Whether `url` can be an online calendar's address (said to the person
/// giving it, before it is kept).
pub fn check(url: &str) -> anyhow::Result<()> {
    let url = moli_net::WebUrl::parse(&normalized(url))?;
    anyhow::ensure!(!url.host.is_empty(), "no host");
    Ok(())
}

/// What a person may give as an online calendar from the dashboard: an
/// encrypted address on the internet, never one of the house's own network
/// (the box, another server) nor this machine.
pub fn check_public(url: &str) -> anyhow::Result<()> {
    let url = moli_net::WebUrl::parse(&normalized(url))?;
    anyhow::ensure!(url.tls, "not encrypted");
    let host = url
        .host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    anyhow::ensure!(
        !host.is_empty()
            && host != "localhost"
            && !host.ends_with(".localhost")
            && host
                .rsplit_once('.')
                .is_none_or(|(_, last)| last != "local"),
        "a local name"
    );
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        let local = match ip.to_canonical() {
            std::net::IpAddr::V4(v4) => {
                v4.is_private()
                    || v4.is_loopback()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local()
            }
        };
        anyhow::ensure!(!local, "an address of the local network");
    }
    Ok(())
}

/// Where a redirection goes: an address, or a path on the same host.
fn redirected(from: &moli_net::WebUrl, location: &str) -> anyhow::Result<moli_net::WebUrl> {
    let location = location.trim();
    if location.starts_with('/') {
        return Ok(moli_net::WebUrl {
            tls: from.tls,
            host: from.host.clone(),
            port: from.port,
            path: location.to_owned(),
        });
    }
    let next = moli_net::WebUrl::parse(&normalized(location))?;
    // Never from https down to http: the address would travel in clear.
    anyhow::ensure!(
        next.tls || !from.tls,
        "{}: redirected to an unencrypted address",
        from.host
    );
    Ok(next)
}

/// The calendar at `url`: an iCalendar text, at most [`MAX_FILE`] bytes.
/// Errors name the host, never the address.
pub async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let mut url = moli_net::WebUrl::parse(&normalized(url)).map_err(|e| e.to_string())?;
    for _ in 0..=MAX_REDIRECTS {
        let request = http::Request::builder()
            .method(http::Method::GET)
            .uri(url.path.as_str())
            .header(HOST, url.host.as_str())
            .header(USER_AGENT, "moli-os")
            .header(ACCEPT, "text/calendar, */*")
            .body(http_body_util::Full::new(moli_net::Body::new()))
            .map_err(|e| e.to_string())?;
        let max = usize::try_from(MAX_FILE).unwrap_or(usize::MAX);
        let (status, headers, body) =
            moli_net::web_with_headers(&url.host, url.port, url.tls, request, LIMIT, max)
                .await
                .map_err(|e| format!("{e:#}").replace(&url.path, "/…"))?;
        if status.is_redirection() {
            let location = headers
                .get(LOCATION)
                .and_then(|l| l.to_str().ok())
                .ok_or_else(|| {
                    format!("{}: HTTP {} without an address", url.host, status.as_u16())
                })?;
            url = redirected(&url, location).map_err(|e| e.to_string())?;
            continue;
        }
        if !status.is_success() {
            return Err(format!("{}: HTTP {}", url.host, status.as_u16()));
        }
        let start = String::from_utf8_lossy(&body[..body.len().min(512)]).to_ascii_uppercase();
        if !start.contains("BEGIN:VCALENDAR") {
            return Err(format!("{}: the answer is not a calendar", url.host));
        }
        return Ok(body.to_vec());
    }
    Err(format!("{}: too many redirections", url.host))
}

/// Writes `body` to `path` (through a file beside it, renamed: a reader
/// never sees half a calendar), unless the file already holds it.
async fn write(path: &Path, body: &[u8]) -> std::io::Result<()> {
    if tokio::fs::read(path).await.is_ok_and(|old| old == body) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    tokio::fs::write(&part, body).await?;
    tokio::fs::rename(&part, path).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    #[test]
    fn webcal_is_https() {
        assert_eq!(
            normalized(" webcal://p42-caldav.icloud.com/published/2/abc "),
            "https://p42-caldav.icloud.com/published/2/abc"
        );
        assert_eq!(
            normalized("https://example.org/a.ics"),
            "https://example.org/a.ics"
        );
        assert!(check("webcal://example.org/a.ics").is_ok());
        assert!(check("ftp://example.org/a.ics").is_err());
    }

    #[test]
    fn the_dashboard_gives_only_public_encrypted_addresses() {
        assert!(check_public("webcal://p42-caldav.icloud.com/published/2/abc").is_ok());
        for wrong in [
            "http://example.org/a.ics",
            "https://localhost/a.ics",
            "https://127.0.0.1/a.ics",
            "https://192.168.0.1/a.ics",
            "https://10.0.0.2:8443/a.ics",
            "https://[::1]/a.ics",
            "https://box.local/a.ics",
        ] {
            assert!(check_public(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_redirection_never_drops_encryption() {
        let from = moli_net::WebUrl::parse("https://a.example.org/x").unwrap();
        assert_eq!(redirected(&from, "/y").unwrap().host, "a.example.org");
        assert_eq!(
            redirected(&from, "https://b.example.org/z").unwrap().path,
            "/z"
        );
        assert!(redirected(&from, "http://b.example.org/z").is_err());
    }

    /// A one-shot server: answers each connection with the next of `answers`.
    async fn server(answers: Vec<String>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for answer in answers {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let _ = socket.read(&mut buf).await;
                socket.write_all(answer.as_bytes()).await.unwrap();
                socket.shutdown().await.ok();
            }
        });
        port
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/calendar\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn a_calendar_is_fetched_through_a_redirection_and_written() {
        let calendar = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Judo\r\nDTSTART;VALUE=DATE:20270101\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let port = server(vec![
            "HTTP/1.1 302 Found\r\nLocation: /ailleurs.ics\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
            ok(calendar),
        ])
        .await;
        let dir = std::env::temp_dir().join(format!("moli-calendar-online-{port}"));
        let path = dir.join("calendars/famille.ics");
        let config = CalendarConfig {
            id: "famille".into(),
            name: "Famille".into(),
            file: None,
            quiet: false,
            online: true,
            color: None,
            person: None,
            managed: false,
        };
        let mut fetched = Fetched::default();
        let url = format!("http://127.0.0.1:{port}/secret-token/basic.ics");
        fetched
            .maybe_fetch(Some(&url), &path, &config, "test")
            .await;
        assert_eq!(fetched.problem, None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), calendar);
        // Not again before its time.
        fetched
            .maybe_fetch(Some(&url), &path, &config, "test")
            .await;
        assert_eq!(fetched.problem, None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn what_is_not_a_calendar_is_refused_without_saying_the_address() {
        let port = server(vec![
            ok("<html>Connexion</html>"),
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        ])
        .await;
        let url = format!("http://127.0.0.1:{port}/private-token/basic.ics");
        let first = fetch(&url).await.unwrap_err();
        assert!(
            first.contains("not a calendar") && !first.contains("private-token"),
            "{first}"
        );
        let second = fetch(&url).await.unwrap_err();
        assert!(
            second.contains("404") && !second.contains("private-token"),
            "{second}"
        );
    }

    #[tokio::test]
    async fn without_an_address_it_says_so() {
        let config = CalendarConfig {
            id: "famille".into(),
            name: "Famille".into(),
            file: None,
            quiet: false,
            online: true,
            color: None,
            person: None,
            managed: false,
        };
        let mut fetched = Fetched::default();
        fetched
            .maybe_fetch(None, Path::new("/nulle-part.ics"), &config, "test")
            .await;
        assert!(fetched.problem.is_some());
    }
}
