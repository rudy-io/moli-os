//! The household's people: who lives here, what each may do, how each signs
//! in (« Personnes », like Home Assistant's persons and users).
//!
//! - `data/people.json` (written aside, then renamed; readable by Moli's user
//!   only, 0600 on unix): people, zones, pending invitations. Who lives here,
//!   their e-mails and places, but nothing that opens the house: a password
//!   lives in the encrypted store (`core/person/<id>/password`,
//!   PBKDF2-HMAC-SHA256), so do the sessions (their tokens as SHA-256 only);
//!   an invitation code is kept as an HMAC-SHA256 under a key of that store
//!   (`core/invite_key`), so the file alone cannot be tried against every
//!   code.
//! - Roles: `owner` (everything, manages people and the code), `member`
//!   (commands, approves automations with the code), `guest` (sees and
//!   commands its rooms only, until it expires: nothing of the rest of the
//!   house, nobody's whereabouts).
//! - Signing in: Cloudflare Access's verified e-mail names the person who has
//!   it (no password then), behind `[server.access]` only: without Access an
//!   e-mail opens nothing, and an owner who has only an e-mail does not count
//!   as an owner who can sign in; otherwise a password, from anywhere (a
//!   session bound to the person, not to an address: a phone changes
//!   address); a new person sets theirs with an invitation code. The e-mail
//!   of someone no longer of the house (a guest whose stay is over, a person
//!   removed) is a stranger's, whatever Access's rule still says: removed
//!   e-mails are kept in `data/former-emails.json` (0600 too), apart so that
//!   an older version still reads `people.json`.
//! - The e-mails of `[server.access] owners` become owners at the first start:
//!   a house that had owners keeps them, nothing to do; one an owner removed
//!   is not added back.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use axum::http::HeaderMap;
use axum::http::header::COOKIE;
use moli_core::{DeviceId, InstanceId, now_ms};
use moli_runtime::{Hub, Snapshot};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use ring::{hmac, pbkdf2};
use serde::{Deserialize, Serialize};

use crate::caller::Caller;
use crate::session::{LoginError, Sessions};

pub(crate) const FILE: &str = "people.json";
/// The e-mails of people no longer of the house, beside `people.json` (not
/// in it: a version before this one would refuse the whole file).
const FORMER_FILE: &str = "former-emails.json";
const COOKIE_NAME: &str = "moli_person";
const SESSIONS_KEY: &str = "person_sessions";
const SESSION_MAX_AGE_S: u64 = 30 * 24 * 3600;
const MAX_SESSIONS_PER_PERSON: usize = 10;
const MAX_PEOPLE: usize = 50;
const MAX_ZONES: usize = 50;
pub(crate) const MIN_PASSWORD: usize = 10;
const MAX_PASSWORD: usize = 200;
const INVITE_TTL_MS: u64 = 7 * 24 * 3600 * 1000;
/// An invitation code: letters none can misread, eight of them.
const INVITE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const INVITE_LEN: usize = 8;
/// The key invitation codes are kept under (encrypted store).
const INVITE_KEY: &str = "invite_key";
#[cfg(not(test))]
const PBKDF2_ROUNDS: u32 = 600_000;
#[cfg(test)]
const PBKDF2_ROUNDS: u32 = 1_000;
/// Drivers whose devices say where someone is (their phones, where each
/// person is, who is home): never a guest's, whatever their room.
pub(crate) const WHEREABOUTS: [&str; 3] = ["phones", "people", "presence"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Owner,
    Member,
    Guest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Person {
    /// Stable: phones and automations name it. Never renamed.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) role: Role,
    /// E-mails Cloudflare Access may vouch for (lowercase).
    #[serde(default)]
    pub(crate) emails: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) color: Option<String>,
    /// A guest's rooms (the only ones it may command).
    #[serde(default)]
    pub(crate) rooms: Vec<String>,
    /// A guest's end (ms): past it, the person may no longer sign in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expires: Option<u64>,
    /// Wi-Fi addresses of devices that say the person is home.
    #[serde(default)]
    pub(crate) macs: Vec<String>,
    #[serde(default)]
    pub(crate) created: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Zone {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) latitude: f64,
    pub(crate) longitude: f64,
    /// Metres.
    pub(crate) radius: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invite {
    /// HMAC-SHA256 of the code (hex), under the house's invitation key.
    #[serde(default)]
    code_hmac: String,
    /// What older versions kept: a bare SHA-256, which whoever read the
    /// file could try every code against. Such an invitation opens nothing:
    /// dropped when the file is read, the owner invites again.
    #[serde(default, skip_serializing)]
    code_sha256: Option<String>,
    person: String,
    expires: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Book {
    #[serde(default)]
    pub(crate) people: Vec<Person>,
    #[serde(default)]
    pub(crate) zones: Vec<Zone>,
    #[serde(default)]
    invites: Vec<Invite>,
    /// E-mails of people no longer of the house (removed, or taken off
    /// their card): Cloudflare Access may still let them in, Moli does not.
    /// Kept for good, in [`FORMER_FILE`]: dropping one would let its person
    /// back in. One given back to someone stays (that person wins).
    #[serde(skip)]
    former_emails: Vec<String>,
}

/// What an e-mail Cloudflare Access vouched for is to the house.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Vouched {
    /// One of its people.
    Person(PersonRef),
    /// An e-mail the house never had: the household, as Access let them in.
    Household,
    /// Someone no longer of the house (a guest whose stay is over, a person
    /// removed, an e-mail taken off a card), or, with `known_only`, anyone
    /// the house does not know: a stranger.
    Stranger,
}

/// Who a request comes from, when it is a person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PersonRef {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) role: Role,
    /// A guest's rooms.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) rooms: Vec<String>,
}

impl PersonRef {
    pub(crate) fn is_owner(&self) -> bool {
        self.role == Role::Owner
    }

    pub(crate) fn is_guest(&self) -> bool {
        self.role == Role::Guest
    }

    /// What a guest sees of the house, and commands: the devices whose rooms
    /// are all its own (a group's members' count too; a device without a
    /// room is nobody's), never one that says where someone is.
    pub(crate) fn guest_devices(&self, hub: &Hub, snapshot: &Snapshot) -> HashSet<DeviceId> {
        let hidden = whereabouts(snapshot);
        snapshot
            .devices
            .iter()
            .map(|view| &view.device.id)
            .filter(|id| self.in_rooms(hub, &hidden, id))
            .cloned()
            .collect()
    }

    /// The house as this guest sees it (its devices, the orders held for
    /// them), and the devices it sees.
    pub(crate) fn guest_view(&self, hub: &Hub) -> (Snapshot, HashSet<DeviceId>) {
        let mut snapshot = hub.snapshot();
        let sight = self.guest_devices(hub, &snapshot);
        snapshot
            .devices
            .retain(|view| sight.contains(&view.device.id));
        snapshot
            .approvals
            .retain(|a| a.point.split().is_some_and(|(id, _)| sight.contains(&id)));
        (snapshot, sight)
    }

    /// Whether this guest sees (and commands) `device`.
    pub(crate) fn guest_sees(&self, hub: &Hub, device: &DeviceId) -> bool {
        let snapshot = hub.snapshot();
        snapshot
            .devices
            .iter()
            .any(|view| view.device.id == *device)
            && self.in_rooms(hub, &whereabouts(&snapshot), device)
    }

    fn in_rooms(&self, hub: &Hub, hidden: &HashSet<InstanceId>, device: &DeviceId) -> bool {
        if hidden.contains(&device.instance()) {
            return false;
        }
        let rooms = hub.rooms_of(device);
        // A group with a member in no room reaches beyond the guest's rooms.
        !rooms.is_empty()
            && rooms.iter().all(|r| self.rooms.contains(r))
            && !hub.unassigned_member(device)
    }
}

/// The driver instances whose devices say where someone is.
fn whereabouts(snapshot: &Snapshot) -> HashSet<InstanceId> {
    snapshot
        .drivers
        .iter()
        .filter(|d| WHEREABOUTS.contains(&d.kind))
        .map(|d| d.instance.clone())
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersonSession {
    person: String,
    created: u64,
}

/// Why a change to the people was refused (a sentence for the person).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    Invalid(String),
    NotFound,
    LastOwner,
    Store,
}

pub(crate) struct People {
    hub: Hub,
    path: Option<PathBuf>,
    book: Mutex<Book>,
    sessions: Mutex<HashMap<String, PersonSession>>,
    write: tokio::sync::Mutex<()>,
    /// Cloudflare Access fronts the house (`[server.access]`): only then
    /// does an e-mail let someone in.
    behind_access: AtomicBool,
    /// [`FORMER_FILE`] exists but cannot be read: nobody it might name is
    /// let in (as with `known_only`), and it is never written over.
    former_lost: bool,
    /// People given a lesser role, as it happens (the connector drops
    /// their grants).
    demoted: tokio::sync::broadcast::Sender<String>,
}

impl Role {
    fn rank(self) -> u8 {
        match self {
            Self::Guest => 0,
            Self::Member => 1,
            Self::Owner => 2,
        }
    }
}

impl std::fmt::Debug for People {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("People")
            .field("people", &lock(&self.book).people.len())
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    s.len()
        .is_multiple_of(2)
        .then(|| {
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
                .collect()
        })
        .flatten()
}

fn hash(s: &str) -> String {
    hex(digest(&SHA256, s.as_bytes()).as_ref())
}

fn password_key(id: &str) -> String {
    format!("person/{id}/password")
}

/// `pbkdf2-sha256$<rounds>$<salt>$<hash>` (hex).
fn hash_password(password: &str) -> Option<String> {
    let mut salt = [0u8; 16];
    SystemRandom::new().fill(&mut salt).ok()?;
    let mut out = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ROUNDS)?,
        &salt,
        password.as_bytes(),
        &mut out,
    );
    Some(format!(
        "pbkdf2-sha256${PBKDF2_ROUNDS}${}${}",
        hex(&salt),
        hex(&out)
    ))
}

fn password_matches(stored: &str, attempt: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some("pbkdf2-sha256"), Some(rounds), Some(salt), Some(expected)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Some(rounds), Some(salt), Some(expected)) = (
        rounds.parse::<u32>().ok().and_then(NonZeroU32::new),
        unhex(salt),
        unhex(expected),
    ) else {
        return false;
    };
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        &salt,
        attempt.as_bytes(),
        &expected,
    )
    .is_ok()
}

fn token() -> Option<String> {
    let mut raw = [0u8; 32];
    SystemRandom::new().fill(&mut raw).ok()?;
    Some(hex(&raw))
}

fn invite_code() -> Option<String> {
    let mut raw = [0u8; INVITE_LEN];
    SystemRandom::new().fill(&mut raw).ok()?;
    let letters: String = raw
        .iter()
        .map(|b| char::from(INVITE_ALPHABET[usize::from(*b) % INVITE_ALPHABET.len()]))
        .collect();
    Some(format!("{}-{}", &letters[..4], &letters[4..]))
}

/// What a person types, as compared: no spaces, no dash, capitals.
fn plain_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// How an invitation code is kept: its HMAC-SHA256 under the house's key.
fn invite_digest(key: &hmac::Key, code: &str) -> String {
    hex(hmac::sign(key, plain_code(code).as_bytes()).as_ref())
}

/// `people.json` says who lives here, their e-mails and places: for Moli's
/// user alone (0600 on unix, like the secret store).
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    // A file left there (a crash) kept its own mode.
    private(path)?;
    file.write_all(bytes)
}

#[cfg(unix)]
fn private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn private(_: &Path) -> std::io::Result<()> {
    Ok(())
}

fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| kv.trim().strip_prefix(COOKIE_NAME)?.strip_prefix('='))
}

/// An id from a name: `Élodie` → `elodie`.
pub(crate) fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().to_lowercase().chars() {
        let c = match c {
            'à' | 'â' | 'ä' | 'á' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-').chars().take(32).collect::<String>();
    if s.is_empty() { "personne".into() } else { s }
}

fn text_ok(s: &str, max: usize) -> bool {
    let s = s.trim();
    !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
}

fn active(p: &Person) -> bool {
    p.expires.is_none_or(|end| now_ms() < end)
}

/// `emails` are no longer anyone's: kept as former ones.
fn retire(book: &mut Book, emails: impl IntoIterator<Item = String>) {
    for email in emails {
        if !book.former_emails.contains(&email) {
            book.former_emails.push(email);
        }
    }
}

/// The e-mails of [`FORMER_FILE`] (none yet: none), and whether the file
/// exists but cannot be read.
fn read_former(path: Option<&Path>) -> (Vec<String>, bool) {
    let Some(path) = path else {
        return (Vec::new(), false);
    };
    let read = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), false),
        Err(e) => Err(e.to_string()),
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| e.to_string()),
    };
    read.map_or_else(
        |e| {
            tracing::error!(error = %e, "former-emails.json unreadable: Cloudflare Access lets in the people only until it is fixed");
            (Vec::new(), true)
        },
        |former| (former, false),
    )
}

impl People {
    /// Reads `people.json` (none: nobody yet) and makes `owners` (Access
    /// e-mails of `[server.access]`) owners if nobody has their e-mail.
    pub(crate) fn open(hub: Hub, data_dir: Option<&Path>, owners: &[String]) -> Self {
        let path = data_dir.map(|d| d.join(FILE));
        let mut book: Book = path
            .as_deref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|raw| match serde_json::from_slice(&raw) {
                Ok(book) => Some(book),
                Err(e) => {
                    tracing::error!(error = %e, "people.json unreadable: nobody is known until it is fixed");
                    None
                }
            })
            .unwrap_or_default();
        let (former, former_lost) = read_former(data_dir.map(|d| d.join(FORMER_FILE)).as_deref());
        book.former_emails = former;
        let mut changed = false;
        for email in owners {
            let email = email.trim().to_lowercase();
            if email.is_empty() || book.people.iter().any(|p| p.emails.contains(&email)) {
                continue;
            }
            // Removed by an owner: the configuration does not bring them back.
            if book.former_emails.contains(&email) {
                tracing::warn!(%email, "an owner of [server.access] was removed from the people: not added back (take them out of moli.toml)");
                continue;
            }
            let local = email.split('@').next().unwrap_or("proprietaire");
            let mut name: String = local.chars().take(30).collect();
            if let Some(first) = name.get(..1) {
                name = first.to_uppercase() + &name[1..];
            }
            let id = unique_id(&book, &slug(local));
            book.people.push(Person {
                id,
                name,
                role: Role::Owner,
                emails: vec![email],
                color: None,
                rooms: Vec::new(),
                expires: None,
                macs: Vec::new(),
                created: now_ms(),
            });
            changed = true;
        }
        // Invitations of an older kind (a bare SHA-256) open nothing now.
        let invites = book.invites.len();
        book.invites
            .retain(|i| i.code_sha256.is_none() && !i.code_hmac.is_empty());
        if book.invites.len() < invites {
            tracing::warn!(
                dropped = invites - book.invites.len(),
                "pending invitations of an older kind dropped: invite again"
            );
            changed = true;
        }
        // Written by an older version, readable by all: Moli's user's only.
        if let Some(path) = path.as_deref().filter(|p| p.exists())
            && let Err(e) = private(path)
        {
            tracing::warn!(error = %e, "people.json left readable by others");
        }
        let sessions = hub
            .core_secret(SESSIONS_KEY)
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let people = Self {
            hub,
            path,
            book: Mutex::new(book),
            sessions: Mutex::new(sessions),
            write: tokio::sync::Mutex::new(()),
            // Access owners mean Access; the surfaces say it for sure.
            behind_access: AtomicBool::new(!owners.is_empty()),
            former_lost,
            demoted: tokio::sync::broadcast::channel(16).0,
        };
        if changed && let Err(e) = people.save_now() {
            tracing::error!(error = %e, "people.json not written");
        }
        people
    }

    fn save_now(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let (json, former) = {
            let book = lock(&self.book);
            let former = (!book.former_emails.is_empty())
                .then(|| serde_json::to_vec_pretty(&book.former_emails).unwrap_or_default());
            (
                serde_json::to_vec_pretty(&*book).unwrap_or_default(),
                former,
            )
        };
        // The former e-mails first: they only ever grow, so a failure past
        // this point leaves one more of them, never one less.
        if let Some(former) = former.filter(|_| !self.former_lost) {
            let target = path.with_file_name(FORMER_FILE);
            let tmp = target.with_extension("json.tmp");
            write_private(&tmp, &former)?;
            std::fs::rename(&tmp, &target)?;
        }
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, &json)?;
        std::fs::rename(&tmp, path)
    }

    async fn change<T>(
        &self,
        f: impl FnOnce(&mut Book) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        let _guard = self.write.lock().await;
        let before = lock(&self.book).clone();
        let out = {
            let mut book = lock(&self.book);
            f(&mut book)?
        };
        if self.save_now().is_err() {
            *lock(&self.book) = before;
            return Err(Refused::Store);
        }
        Ok(out)
    }

    pub(crate) fn book(&self) -> Book {
        lock(&self.book).clone()
    }

    /// Where the people's photos are kept (beside `people.json`), if the
    /// house keeps files.
    pub(crate) fn photos_dir(&self) -> Option<PathBuf> {
        Some(self.path.as_deref()?.parent()?.join("photos"))
    }

    /// Whether an owner can sign in (a password set, or an e-mail Access
    /// vouches for): until then, the house's code manages the people (else
    /// the first owner, created but not yet invited, could never be). An
    /// e-mail counts only behind Access: without it, nothing vouches for it.
    pub(crate) fn has_owner(&self) -> bool {
        let access = self.behind_access.load(Ordering::Relaxed);
        lock(&self.book).people.iter().any(|p| {
            p.role == Role::Owner
                && active(p)
                && ((access && !p.emails.is_empty())
                    || self.hub.core_secret(&password_key(&p.id)).is_some())
        })
    }

    /// Whether Cloudflare Access fronts the house (`[server.access]`).
    pub(crate) fn set_behind_access(&self, yes: bool) {
        self.behind_access.store(yes, Ordering::Relaxed);
    }

    /// The active owners who have an e-mail but no password: without Access,
    /// none of them can sign in, so the house's code manages the people.
    pub(crate) fn email_only_owners(&self) -> usize {
        lock(&self.book)
            .people
            .iter()
            .filter(|p| {
                p.role == Role::Owner
                    && active(p)
                    && !p.emails.is_empty()
                    && self.hub.core_secret(&password_key(&p.id)).is_none()
            })
            .count()
    }

    fn reference(p: &Person) -> PersonRef {
        PersonRef {
            id: p.id.clone(),
            name: p.name.clone(),
            role: p.role,
            rooms: p.rooms.clone(),
        }
    }

    /// When a person still of the house was added (ms): someone removed and
    /// added again under the same name is another person.
    pub(crate) fn since(&self, id: &str) -> Option<u64> {
        lock(&self.book)
            .people
            .iter()
            .find(|p| p.id == id && active(p))
            .map(|p| p.created)
    }

    pub(crate) fn get(&self, id: &str) -> Option<PersonRef> {
        lock(&self.book)
            .people
            .iter()
            .find(|p| p.id == id && active(p))
            .map(Self::reference)
    }

    /// The person Cloudflare Access vouched for, if Moli knows the e-mail.
    pub(crate) fn by_email(&self, email: &str) -> Option<PersonRef> {
        let email = email.trim().to_lowercase();
        lock(&self.book)
            .people
            .iter()
            .find(|p| active(p) && p.emails.contains(&email))
            .map(Self::reference)
    }

    /// Who an e-mail Cloudflare Access vouched for is: Access's rule may
    /// still name someone whose stay is over or who was removed, and they
    /// must not come back as the household. `known_only` (or the former
    /// e-mails lost to an unreadable file): once the house has people, an
    /// e-mail none of them has is a stranger too.
    pub(crate) fn vouched(&self, email: &str, known_only: bool) -> Vouched {
        if let Some(person) = self.by_email(email) {
            return Vouched::Person(person);
        }
        let email = email.trim().to_lowercase();
        let book = lock(&self.book);
        let former = book.people.iter().any(|p| p.emails.contains(&email))
            || book.former_emails.contains(&email);
        if former || ((known_only || self.former_lost) && !book.people.is_empty()) {
            Vouched::Stranger
        } else {
            Vouched::Household
        }
    }

    /// The person signed in by this request's cookie.
    pub(crate) fn signed_in(&self, headers: &HeaderMap) -> Option<PersonRef> {
        let token = cookie_token(headers)?;
        let session = lock(&self.sessions).get(&hash(token)).cloned()?;
        (now_ms().saturating_sub(session.created) < SESSION_MAX_AGE_S * 1000)
            .then(|| self.get(&session.person))
            .flatten()
    }

    fn find_login(&self, login: &str) -> Option<Person> {
        let login = login.trim().to_lowercase();
        lock(&self.book)
            .people
            .iter()
            .find(|p| p.id == login || p.name.to_lowercase() == login || p.emails.contains(&login))
            .cloned()
    }

    /// Signs in with a password, behind the same lockouts as the house's
    /// code (per client, and for its side of the house: from the Internet,
    /// a budget apart from the household's).
    pub(crate) async fn login(
        &self,
        guard: &Sessions,
        login: &str,
        password: &str,
        caller: &Caller,
    ) -> Result<(String, PersonRef), LoginError> {
        let person = self.find_login(login).filter(active);
        let stored = person
            .as_ref()
            .and_then(|p| self.hub.core_secret(&password_key(&p.id)));
        guard.attempt(caller, || {
            stored
                .as_deref()
                .is_some_and(|s| password_matches(s, password))
        })?;
        let person = person.ok_or(LoginError::Wrong)?;
        let token = self.open_session(&person.id).await?;
        Ok((token, Self::reference(&person)))
    }

    async fn open_session(&self, person: &str) -> Result<String, LoginError> {
        let token = token().ok_or(LoginError::Disabled)?;
        let max_age = SESSION_MAX_AGE_S * 1000;
        let json = {
            let mut sessions = lock(&self.sessions);
            sessions.retain(|_, s| now_ms().saturating_sub(s.created) < max_age);
            let mut mine: Vec<(String, u64)> = sessions
                .iter()
                .filter(|(_, s)| s.person == person)
                .map(|(k, s)| (k.clone(), s.created))
                .collect();
            mine.sort_by_key(|(_, c)| *c);
            while mine.len() >= MAX_SESSIONS_PER_PERSON {
                let (oldest, _) = mine.remove(0);
                sessions.remove(&oldest);
            }
            sessions.insert(
                hash(&token),
                PersonSession {
                    person: person.to_owned(),
                    created: now_ms(),
                },
            );
            serde_json::to_string(&*sessions).unwrap_or_default()
        };
        self.persist_sessions(json).await;
        Ok(token)
    }

    async fn persist_sessions(&self, json: String) {
        if let Err(e) = self.hub.store_core_secret(SESSIONS_KEY, &json).await {
            tracing::debug!(error = %e, "person sessions kept in memory only");
        }
    }

    pub(crate) async fn logout(&self, headers: &HeaderMap) {
        let Some(token) = cookie_token(headers) else {
            return;
        };
        let json = {
            let mut sessions = lock(&self.sessions);
            if sessions.remove(&hash(token)).is_none() {
                return;
            }
            serde_json::to_string(&*sessions).unwrap_or_default()
        };
        self.persist_sessions(json).await;
    }

    /// Ends every session of a person (password changed, person removed).
    async fn end_sessions(&self, person: &str) {
        let json = {
            let mut sessions = lock(&self.sessions);
            sessions.retain(|_, s| s.person != person);
            serde_json::to_string(&*sessions).unwrap_or_default()
        };
        self.persist_sessions(json).await;
    }

    pub(crate) fn cookie(token: &str) -> String {
        format!(
            "{COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SESSION_MAX_AGE_S}"
        )
    }

    pub(crate) fn clear_cookie() -> String {
        format!("{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
    }

    /// Whether this person has a password (else: Access, or an invitation).
    pub(crate) fn has_password(&self, id: &str) -> bool {
        self.hub.core_secret(&password_key(id)).is_some()
    }

    /// A new password: the person's sessions end, except the one that set it.
    pub(crate) async fn set_password(&self, id: &str, password: &str) -> Result<(), Refused> {
        let n = password.chars().count();
        if !(MIN_PASSWORD..=MAX_PASSWORD).contains(&n) {
            return Err(Refused::Invalid(moli_i18n::tr!(
                "serveur.personnes.mot_de_passe_court",
                min = MIN_PASSWORD
            )));
        }
        if self.get(id).is_none() {
            return Err(Refused::NotFound);
        }
        let stored = hash_password(password).ok_or(Refused::Store)?;
        self.hub
            .store_core_secret(&password_key(id), &stored)
            .await
            .map_err(|_| Refused::Store)?;
        self.end_sessions(id).await;
        Ok(())
    }

    /// An invitation for a person: a code to type, once, within 7 days.
    pub(crate) async fn invite(&self, id: &str) -> Result<(String, u64), Refused> {
        let code = invite_code().ok_or(Refused::Store)?;
        let expires = now_ms() + INVITE_TTL_MS;
        let digest = invite_digest(&self.new_invite_key().await?, &code);
        let person = id.to_owned();
        self.change(move |book| {
            if !book.people.iter().any(|p| p.id == person) {
                return Err(Refused::NotFound);
            }
            book.invites
                .retain(|i| i.person != person && i.expires > now_ms());
            book.invites.push(Invite {
                code_hmac: digest,
                code_sha256: None,
                person,
                expires,
            });
            Ok(())
        })
        .await?;
        Ok((code, expires))
    }

    /// The house's invitation key, from the encrypted store.
    fn invite_key(&self) -> Option<hmac::Key> {
        let key = unhex(&self.hub.core_secret(INVITE_KEY)?)?;
        Some(hmac::Key::new(hmac::HMAC_SHA256, &key))
    }

    /// The invitation key, made at the first invitation. Refused without a
    /// store (where no password could be kept either).
    async fn new_invite_key(&self) -> Result<hmac::Key, Refused> {
        // One at a time: two first invitations make one key.
        let _guard = self.write.lock().await;
        if let Some(key) = self.invite_key() {
            return Ok(key);
        }
        let mut raw = [0u8; 32];
        SystemRandom::new()
            .fill(&mut raw)
            .map_err(|_| Refused::Store)?;
        self.hub
            .store_core_secret(INVITE_KEY, &hex(&raw))
            .await
            .map_err(|_| Refused::Store)?;
        Ok(hmac::Key::new(hmac::HMAC_SHA256, &raw))
    }

    /// An invitation used: the person sets a password and is signed in.
    pub(crate) async fn redeem(
        &self,
        guard: &Sessions,
        code: &str,
        password: &str,
        caller: &Caller,
    ) -> Result<(String, PersonRef), Result<LoginError, Refused>> {
        // No key yet: no invitation was ever made.
        let typed = self
            .invite_key()
            .map(|house| invite_digest(&house, code))
            .unwrap_or_default();
        let found = lock(&self.book)
            .invites
            .iter()
            .find(|i| !typed.is_empty() && i.code_hmac == typed && i.expires > now_ms())
            .map(|i| i.person.clone());
        guard.attempt(caller, || found.is_some()).map_err(Ok)?;
        let person = found.ok_or(Ok(LoginError::Wrong))?;
        self.set_password(&person, password).await.map_err(Err)?;
        self.change(move |book| {
            book.invites.retain(|i| i.code_hmac != typed);
            Ok(())
        })
        .await
        .map_err(Err)?;
        let reference = self.get(&person).ok_or(Err(Refused::NotFound))?;
        let token = self.open_session(&person).await.map_err(Ok)?;
        Ok((token, reference))
    }

    /// A new person (an owner adds them).
    pub(crate) async fn create(&self, draft: Draft) -> Result<Person, Refused> {
        let draft = draft.checked()?;
        self.change(move |book| {
            if book.people.len() >= MAX_PEOPLE {
                return Err(Refused::Invalid(moli_i18n::tr!("serveur.personnes.trop")));
            }
            email_free(book, &draft.emails, None)?;
            let person = Person {
                id: unique_id(book, &slug(&draft.name)),
                name: draft.name,
                role: draft.role,
                emails: draft.emails,
                color: draft.color,
                rooms: draft.rooms,
                expires: draft.expires,
                macs: draft.macs,
                created: now_ms(),
            };
            book.people.push(person.clone());
            Ok(person)
        })
        .await
    }

    /// The people given a lesser role from now on.
    pub(crate) fn demotions(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.demoted.subscribe()
    }

    pub(crate) async fn update(&self, id: &str, draft: Draft) -> Result<Person, Refused> {
        let was = self.get(id).map(|p| p.role);
        let out = self.update_now(id, draft).await;
        if let (Ok(p), Some(was)) = (&out, was)
            && p.role.rank() < was.rank()
        {
            let _ = self.demoted.send(p.id.clone());
        }
        out
    }

    async fn update_now(&self, id: &str, draft: Draft) -> Result<Person, Refused> {
        let draft = draft.checked()?;
        let id = id.to_owned();
        let out = self
            .change(move |book| {
                email_free(book, &draft.emails, Some(&id))?;
                let owners_left = book
                    .people
                    .iter()
                    .filter(|p| p.role == Role::Owner && p.id != id)
                    .count();
                let p = book
                    .people
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or(Refused::NotFound)?;
                if p.role == Role::Owner && draft.role != Role::Owner && owners_left == 0 {
                    return Err(Refused::LastOwner);
                }
                let dropped: Vec<String> = p
                    .emails
                    .iter()
                    .filter(|e| !draft.emails.contains(e))
                    .cloned()
                    .collect();
                p.name = draft.name;
                p.role = draft.role;
                p.emails = draft.emails;
                p.color = draft.color;
                p.rooms = draft.rooms;
                p.expires = draft.expires;
                p.macs = draft.macs;
                let p = p.clone();
                retire(book, dropped);
                Ok(p)
            })
            .await?;
        Ok(out)
    }

    /// Takes back an addition nothing was built on: the same member, as named when
    /// added, with no e-mail, device address, room, colour, end, password or
    /// invitation. Checked and removed under the same lock, so a screen that sets
    /// them up at the same moment wins. Anything else is the owner's to remove.
    pub(crate) async fn remove_unused(&self, id: &str, name: &str) -> Result<(), Refused> {
        let (gone, named) = (id.to_owned(), name.to_owned());
        let has_password = self.has_password(id);
        self.change(move |book| {
            let unused = !has_password
                && !book.invites.iter().any(|i| i.person == gone)
                && book.people.iter().any(|p| {
                    p.id == gone
                        && p.name == named
                        && p.role == Role::Member
                        && p.emails.is_empty()
                        && p.macs.is_empty()
                        && p.rooms.is_empty()
                        && p.color.is_none()
                        && p.expires.is_none()
                });
            if !unused {
                return Err(Refused::Invalid(moli_i18n::tr!(
                    "serveur.personnes.deja_configuree"
                )));
            }
            book.people.retain(|p| p.id != gone);
            Ok(())
        })
        .await?;
        self.end_sessions(id).await;
        let _ = self.hub.forget_core_secret(&password_key(id)).await;
        Ok(())
    }

    /// Who lives here, by name.
    pub(crate) fn names(&self) -> Vec<String> {
        lock(&self.book)
            .people
            .iter()
            .map(|p| p.name.clone())
            .collect()
    }

    pub(crate) async fn remove(&self, id: &str) -> Result<(), Refused> {
        let gone = id.to_owned();
        self.change(move |book| {
            let p = book
                .people
                .iter()
                .find(|p| p.id == gone)
                .ok_or(Refused::NotFound)?;
            if p.role == Role::Owner
                && !book
                    .people
                    .iter()
                    .any(|o| o.role == Role::Owner && o.id != gone)
            {
                return Err(Refused::LastOwner);
            }
            let emails = p.emails.clone();
            book.people.retain(|p| p.id != gone);
            book.invites.retain(|i| i.person != gone);
            retire(book, emails);
            Ok(())
        })
        .await?;
        self.end_sessions(id).await;
        let _ = self.hub.forget_core_secret(&password_key(id)).await;
        Ok(())
    }

    pub(crate) async fn set_zones(&self, zones: Vec<Zone>) -> Result<Vec<Zone>, Refused> {
        if zones.len() > MAX_ZONES {
            return Err(Refused::Invalid(moli_i18n::tr!(
                "serveur.personnes.zones_trop"
            )));
        }
        let mut seen = std::collections::HashSet::new();
        for z in &zones {
            let ok = !z.id.is_empty()
                && z.id.len() <= 32
                && z.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && seen.insert(z.id.clone())
                && text_ok(&z.name, 40)
                && (-90.0..=90.0).contains(&z.latitude)
                && (-180.0..=180.0).contains(&z.longitude)
                && (20.0..=50_000.0).contains(&z.radius);
            if !ok {
                return Err(Refused::Invalid(moli_i18n::tr!(
                    "serveur.personnes.zone_invalide",
                    zone = z.name.clone()
                )));
            }
        }
        self.change(move |book| {
            book.zones.clone_from(&zones);
            Ok(zones)
        })
        .await
    }
}

fn unique_id(book: &Book, base: &str) -> String {
    let mut id = base.to_owned();
    let mut n = 2;
    while book.people.iter().any(|p| p.id == id) || id == "maison" {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn email_free(book: &Book, emails: &[String], except: Option<&str>) -> Result<(), Refused> {
    for e in emails {
        if book
            .people
            .iter()
            .any(|p| Some(p.id.as_str()) != except && p.emails.contains(e))
        {
            return Err(Refused::Invalid(moli_i18n::tr!(
                "serveur.personnes.email_pris",
                email = e.clone()
            )));
        }
    }
    Ok(())
}

/// A person as an owner writes it (`POST`/`PUT /api/people`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    pub(crate) name: String,
    pub(crate) role: Role,
    #[serde(default)]
    pub(crate) emails: Vec<String>,
    #[serde(default)]
    pub(crate) color: Option<String>,
    #[serde(default)]
    pub(crate) rooms: Vec<String>,
    #[serde(default)]
    pub(crate) expires: Option<u64>,
    #[serde(default)]
    pub(crate) macs: Vec<String>,
}

impl Draft {
    fn checked(mut self) -> Result<Self, Refused> {
        let bad = |what: &str| {
            Err(Refused::Invalid(moli_i18n::tr!(
                "serveur.personnes.champ",
                champ = what.to_owned()
            )))
        };
        self.name = self.name.trim().to_owned();
        if !text_ok(&self.name, 40) {
            return bad("name");
        }
        self.emails = self
            .emails
            .iter()
            .map(|e| e.trim().to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        if self.emails.len() > 5
            || self
                .emails
                .iter()
                .any(|e| e.len() > 120 || !e.contains('@') || e.chars().any(char::is_whitespace))
        {
            return bad("emails");
        }
        if self.color.as_deref().is_some_and(|c| {
            !(c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            return bad("color");
        }
        if self.rooms.len() > 30 || self.rooms.iter().any(|r| !text_ok(r, 60)) {
            return bad("rooms");
        }
        self.macs = self.macs.iter().map(|m| m.trim().to_lowercase()).collect();
        if self.macs.len() > 10
            || self.macs.iter().any(|m| {
                m.len() != 17
                    || !m
                        .split(':')
                        .all(|o| o.len() == 2 && o.bytes().all(|b| b.is_ascii_hexdigit()))
            })
        {
            return bad("macs");
        }
        if self.role != Role::Guest {
            self.rooms.clear();
            self.expires = None;
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moli_runtime::HubOptions;

    fn hub() -> Hub {
        Hub::new(HubOptions::default()).unwrap()
    }

    /// Someone on the Internet, where invitations and passwords come from.
    fn stranger(key: &str) -> Caller {
        Caller {
            remote: false,
            admin_agent: None,
            via: crate::caller::Via::Outside,
            key: key.to_owned(),
            person: None,
        }
    }

    /// A hub with an encrypted store (passwords need one), each its own
    /// (two tests in the same millisecond would share a file).
    fn hub_with_store() -> Hub {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "moli-people-secrets-{}-{}-{}.enc",
            std::process::id(),
            now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        Hub::new(HubOptions {
            secrets: Some((path, moli_runtime::MasterKey::generate().unwrap())),
            ..HubOptions::default()
        })
        .unwrap()
    }

    fn draft(name: &str, role: Role) -> Draft {
        Draft {
            name: name.into(),
            role,
            emails: Vec::new(),
            color: None,
            rooms: Vec::new(),
            expires: None,
            macs: Vec::new(),
        }
    }

    #[test]
    fn passwords_are_salted_and_checked() {
        let a = hash_password("correct horse battery").unwrap();
        let b = hash_password("correct horse battery").unwrap();
        assert_ne!(a, b, "salted");
        assert!(password_matches(&a, "correct horse battery"));
        assert!(!password_matches(&a, "correct horse batterY"));
        assert!(!password_matches("garbage", "x"));
    }

    #[test]
    fn ids_come_from_names() {
        assert_eq!(slug("Élodie"), "elodie");
        assert_eq!(slug("  Jean-Él ève "), "jean-el-eve");
        assert_eq!(slug("!!!"), "personne");
    }

    #[test]
    fn access_owners_become_owners_once() {
        let dir = std::env::temp_dir().join(format!("moli-people-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let owners = vec!["Moi@Example.org".to_owned()];
        let p = People::open(hub(), Some(&dir), &owners);
        let me = p.by_email("moi@example.org").unwrap();
        assert_eq!((me.id.as_str(), me.role), ("moi", Role::Owner));
        drop(p);
        let p = People::open(hub(), Some(&dir), &owners);
        assert_eq!(p.book().people.len(), 1, "not added twice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn only_an_addition_nobody_built_on_is_taken_back() {
        let p = People::open(hub_with_store(), None, &["a@example.org".to_owned()]);
        let lea = p.create(draft("Léa", Role::Member)).await.unwrap();
        assert!(
            p.remove_unused(&lea.id, "Léo").await.is_err(),
            "renamed since"
        );
        p.remove_unused(&lea.id, "Léa").await.unwrap();
        assert!(p.get(&lea.id).is_none());

        let mut with_mail = draft("Max", Role::Member);
        with_mail.emails = vec!["max@example.org".into()];
        let max = p.create(with_mail).await.unwrap();
        assert!(p.remove_unused(&max.id, "Max").await.is_err());

        let eve = p.create(draft("Ève", Role::Member)).await.unwrap();
        p.set_password(&eve.id, "correct horse battery")
            .await
            .unwrap();
        assert!(p.remove_unused(&eve.id, "Ève").await.is_err());

        let mut coloured = draft("Zoé", Role::Member);
        coloured.color = Some("#ff0000".into());
        let zoe = p.create(coloured).await.unwrap();
        assert!(p.remove_unused(&zoe.id, "Zoé").await.is_err());

        let boss = p.create(draft("Chef", Role::Owner)).await.unwrap();
        assert!(
            p.remove_unused(&boss.id, "Chef").await.is_err(),
            "an owner is never undone"
        );
        assert_eq!(p.names().len(), 5);
    }

    #[tokio::test]
    async fn the_last_owner_stays() {
        let p = People::open(hub(), None, &["a@example.org".to_owned()]);
        assert_eq!(p.remove("a").await, Err(Refused::LastOwner));
        assert_eq!(
            p.update("a", draft("A", Role::Member)).await.err(),
            Some(Refused::LastOwner)
        );
        let b = p.create(draft("B", Role::Owner)).await.unwrap();
        p.remove("a").await.unwrap();
        assert!(p.get(&b.id).is_some());
    }

    #[tokio::test]
    async fn an_owner_e_mail_opens_nothing_without_access() {
        let p = People::open(hub_with_store(), None, &[]);
        let mut d = draft("A", Role::Owner);
        d.emails = vec!["a@example.org".into()];
        let a = p.create(d).await.unwrap();
        assert!(!p.has_owner(), "the house's code may still invite them");
        assert_eq!(p.email_only_owners(), 1);
        p.set_behind_access(true);
        assert!(p.has_owner(), "Access vouches for the e-mail");
        p.set_behind_access(false);
        p.set_password(&a.id, "un mot de passe long").await.unwrap();
        assert!(p.has_owner(), "a password lets them in");
    }

    #[tokio::test]
    async fn an_invitation_sets_a_password_once() {
        let hub = hub_with_store();
        let guard = Sessions::new(hub.clone(), Some(crate::UiPin::new("123456")), &[]);
        let p = People::open(hub, None, &[]);
        let elodie = p.create(draft("Élodie", Role::Member)).await.unwrap();
        let (code, _) = p.invite(&elodie.id).await.unwrap();
        let typed = code.to_lowercase().replace('-', " ");
        let short = p.redeem(&guard, &typed, "court", &stranger("k")).await;
        assert!(
            matches!(short, Err(Err(Refused::Invalid(_)))),
            "password too short"
        );
        let (token, who) = p
            .redeem(&guard, &typed, "un mot de passe long", &stranger("k"))
            .await
            .unwrap();
        assert_eq!(who.id, "elodie");
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, format!("{COOKIE_NAME}={token}").parse().unwrap());
        assert_eq!(p.signed_in(&headers).unwrap().id, "elodie");
        assert!(
            p.redeem(&guard, &code, "un mot de passe long", &stranger("k"))
                .await
                .is_err(),
            "once"
        );
        let (_, again) = p
            .login(&guard, "ELODIE", "un mot de passe long", &stranger("k2"))
            .await
            .unwrap();
        assert_eq!(again.role, Role::Member);
        assert_eq!(
            p.login(&guard, "elodie", "faux mot de passe", &stranger("k3"))
                .await
                .err(),
            Some(LoginError::Wrong)
        );
    }

    #[tokio::test]
    async fn an_expired_guest_cannot_sign_in() {
        let hub = hub();
        let guard = Sessions::new(hub.clone(), None, &[]);
        let p = People::open(hub, None, &[]);
        let mut d = draft("Invité", Role::Guest);
        d.expires = Some(1);
        let g = p.create(d).await.unwrap();
        p.set_password(&g.id, "un mot de passe long")
            .await
            .unwrap_err();
        assert!(p.get(&g.id).is_none());
        assert!(
            p.login(&guard, &g.id, "un mot de passe long", &stranger("k"))
                .await
                .is_err()
        );
    }

    /// A data folder of its own.
    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "moli-people-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Access's rule may outlive a stay, a removal or an e-mail taken off a
    /// card: the house remembers whom it no longer has, across restarts.
    #[tokio::test]
    async fn an_e_mail_no_longer_of_the_house_is_a_stranger() {
        fn card(name: &str, role: Role, email: &str) -> Draft {
            Draft {
                emails: vec![email.to_owned()],
                ..draft(name, role)
            }
        }
        let dir = folder("former");
        let owners = ["moi@example.org".to_owned()];
        let p = People::open(hub(), Some(&dir), &owners);
        let mut passage = card("Passage", Role::Guest, "guest@example.com");
        passage.expires = Some(1);
        p.create(passage).await.unwrap();
        assert_eq!(p.vouched("Guest@Example.com ", false), Vouched::Stranger);

        let sam = p
            .create(card("Sam", Role::Member, "sam@example.com"))
            .await
            .unwrap();
        assert!(matches!(
            p.vouched("sam@example.com", false),
            Vouched::Person(r) if r.id == sam.id
        ));
        p.remove(&sam.id).await.unwrap();
        assert_eq!(p.vouched("sam@example.com", false), Vouched::Stranger);

        let lea = p
            .create(card("Léa", Role::Member, "lea@example.com"))
            .await
            .unwrap();
        p.update(&lea.id, card("Léa", Role::Member, "lea@example.org"))
            .await
            .unwrap();
        assert_eq!(p.vouched("lea@example.com", false), Vouched::Stranger);

        // An e-mail the house never had: as Access's rule says, unless the
        // house wants its people only.
        assert_eq!(p.vouched("ami@example.com", false), Vouched::Household);
        assert_eq!(p.vouched("ami@example.com", true), Vouched::Stranger);

        // An owner of the configuration, removed by another owner.
        p.create(card("Chef", Role::Owner, "chef@example.org"))
            .await
            .unwrap();
        p.remove("moi").await.unwrap();

        // Kept apart: `people.json` stays readable by an older version.
        let book = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!book.contains("former") && !book.contains("sam@"), "{book}");

        drop(p);
        let p = People::open(hub(), Some(&dir), &owners);
        assert_eq!(p.vouched("sam@example.com", false), Vouched::Stranger);
        assert_eq!(p.vouched("lea@example.com", false), Vouched::Stranger);
        // The configuration does not bring a removed owner back.
        assert!(p.get("moi").is_none());
        assert_eq!(p.vouched("moi@example.org", false), Vouched::Stranger);
        // Given back to someone: theirs again.
        let back = p
            .create(card("Sam", Role::Member, "sam@example.com"))
            .await
            .unwrap();
        assert!(matches!(
            p.vouched("sam@example.com", true),
            Vouched::Person(r) if r.id == back.id
        ));
        drop(p);

        // The former e-mails unreadable: nobody the house does not know gets
        // in, and the file is left for a person to mend.
        let former = dir.join(FORMER_FILE);
        std::fs::write(&former, "not json").unwrap();
        let p = People::open(hub(), Some(&dir), &owners);
        assert_eq!(p.vouched("ami@example.com", false), Vouched::Stranger);
        p.remove(&back.id).await.unwrap();
        assert_eq!(std::fs::read_to_string(&former).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(&dir);

        // A house nobody is in yet: `known_only` cannot lock its owner out.
        let empty = People::open(hub(), None, &[]);
        assert_eq!(empty.vouched("moi@example.org", true), Vouched::Household);
    }

    #[tokio::test]
    async fn an_invitation_code_cannot_be_tried_against_the_file() {
        let dir = folder("hmac");
        let hub = hub_with_store();
        let guard = Sessions::new(hub.clone(), Some(crate::UiPin::new("123456")), &[]);
        let p = People::open(hub.clone(), Some(&dir), &[]);
        let sam = p.create(draft("Sam", Role::Member)).await.unwrap();
        let (code, _) = p.invite(&sam.id).await.unwrap();
        let kept = std::fs::read_to_string(dir.join(FILE)).unwrap();
        // Neither the code nor its bare digest: the key is in the store.
        assert!(!kept.contains(&plain_code(&code)));
        assert!(!kept.contains(&hash(&plain_code(&code))), "{kept}");
        assert!(kept.contains("code_hmac"));
        assert!(hub.core_secret(INVITE_KEY).is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "for Moli's user alone");
        }
        // The code itself works, once.
        let long = "un mot de passe long";
        assert!(p.redeem(&guard, &code, long, &stranger("k")).await.is_ok());
        assert!(p.redeem(&guard, &code, long, &stranger("k")).await.is_err());
        // No store, no key: no invitation either.
        let bare = People::open(self::hub(), None, &[]);
        let alone = bare.create(draft("Seul", Role::Member)).await.unwrap();
        assert_eq!(bare.invite(&alone.id).await.err(), Some(Refused::Store));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_invitation_of_an_older_kind_opens_nothing() {
        let dir = folder("old-invite");
        let hub = hub_with_store();
        let guard = Sessions::new(hub.clone(), Some(crate::UiPin::new("123456")), &[]);
        // As an older version kept it: the code's bare SHA-256.
        let old = serde_json::json!({
            "people": [{ "id": "sam", "name": "Sam", "role": "member", "created": 1 }],
            "invites": [{
                "code_sha256": hash("ABCDEFGH"),
                "person": "sam",
                "expires": now_ms() + 3_600_000,
            }],
        });
        std::fs::write(dir.join(FILE), old.to_string()).unwrap();
        let p = People::open(hub, Some(&dir), &[]);
        assert!(p.get("sam").is_some(), "the people are still known");
        assert_eq!(
            p.redeem(&guard, "ABCD-EFGH", "un mot de passe long", &stranger("k"))
                .await
                .err(),
            Some(Ok(LoginError::Wrong)),
            "never taken unverified"
        );
        let kept = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!kept.contains("code_sha256"), "{kept}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
