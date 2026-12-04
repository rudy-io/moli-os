//! Admin keys: the owner's own administration agent, recognised on `/mcp`.
//!
//! Off by default: none exists until the owner creates one on the machine
//! (`moli-os admin-key new <name>`). The key is shown once; the vault keeps
//! only its SHA-256, under `core/admin_key/<name>`. An agent that sends it
//! (`Authorization: Bearer <key>`) may approve automations and decide on
//! held orders like a person, never what wants the house's code (it never
//! typed it). A key opens no door: the caller must already be let in (the
//! home network, this machine, Cloudflare Access). A demo house has none.

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};

/// Where the fingerprints live in the hub's own secrets (`core/…`).
pub const PREFIX: &str = "admin_key/";

/// What every key starts with: recognisable in a configuration file or a
/// leak scanner.
const KEY_PREFIX: &str = "moli_admin_";

/// A name a person reads in the journal: 1 to 40 of `a-z 0-9 - _`.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// A new key: 256 random bits, in hexadecimal after [`KEY_PREFIX`].
///
/// # Errors
/// When the system's random source fails.
pub fn generate() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("no random source"))?;
    Ok(format!("{KEY_PREFIX}{}", hex(&bytes)))
}

/// What the vault keeps of a key: its SHA-256, in hexadecimal.
#[must_use]
pub fn fingerprint(key: &str) -> String {
    hex(digest(&SHA256, key.trim().as_bytes()).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Equal, in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// The name of the key whose fingerprint is `presented`'s, among
/// `(vault name, fingerprint)` pairs. Every pair is compared.
#[must_use]
pub fn matching(stored: &[(String, String)], presented: &str) -> Option<String> {
    let wanted = fingerprint(presented);
    let mut found = None;
    for (name, held) in stored {
        if same(held, &wanted) && found.is_none() {
            found = name.strip_prefix(PREFIX).map(str::to_owned);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_long_random_and_known_by_its_fingerprint_only() {
        let a = generate().unwrap();
        let b = generate().unwrap();
        assert_ne!(a, b);
        assert!(a.starts_with(KEY_PREFIX) && a.len() == KEY_PREFIX.len() + 64);
        let stored = vec![
            ("admin_key/other".to_owned(), fingerprint(&b)),
            ("admin_key/claude-code".to_owned(), fingerprint(&a)),
        ];
        assert_eq!(matching(&stored, &a).as_deref(), Some("claude-code"));
        assert_eq!(
            matching(&stored, &format!(" {a}\n")).as_deref(),
            Some("claude-code")
        );
        assert_eq!(matching(&stored, "moli_admin_0000"), None);
        assert_eq!(matching(&[], &a), None);
        assert_eq!(fingerprint("abc").len(), 64);
    }

    #[test]
    fn names_are_plain() {
        assert!(valid_name("claude-code"));
        assert!(valid_name("agent_2"));
        for bad in ["", "Claude", "a b", "a/b", &"x".repeat(41)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
