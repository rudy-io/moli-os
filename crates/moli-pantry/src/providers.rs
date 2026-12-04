//! The store chains the Cellier compares. Moli names none: a house lists
//! its own in `[[pantry.chains]]` (moli.toml), and the agent skill that
//! reads their prices has one adapter per chain, written for that house.

use crate::model::ProviderInfo;

/// Refuses a list a house could not use: an empty or odd id, the same id
/// twice, a site that is not an `https://` address.
pub fn check(chains: &[ProviderInfo]) -> Result<(), String> {
    for (i, chain) in chains.iter().enumerate() {
        let id = chain.id.as_str();
        if id.is_empty()
            || id.len() > 32
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(format!(
                "pantry chain id « {id} »: 1 to 32 characters among a-z, 0-9, - and _"
            ));
        }
        if chain.name.trim().is_empty() {
            return Err(format!("pantry chain {id}: a name is needed"));
        }
        if !chain.site.is_empty() && !chain.site.starts_with("https://") {
            return Err(format!(
                "pantry chain {id}: the site must start with https://"
            ));
        }
        if chains[..i].iter().any(|other| other.id == chain.id) {
            return Err(format!("pantry chain {id} is listed twice"));
        }
    }
    Ok(())
}

/// Two drives and two online shops, for the tests.
#[cfg(test)]
pub(crate) fn sample() -> Vec<ProviderInfo> {
    use crate::model::ProviderKind::{Drive, Online};
    [
        ("drive-a", "Drive A", Drive),
        ("drive-b", "Drive B", Drive),
        ("online-a", "Online A", Online),
        ("online-b", "Online B", Online),
    ]
    .into_iter()
    .map(|(id, name, kind)| ProviderInfo {
        id: id.into(),
        name: name.into(),
        kind,
        site: format!("https://{id}.example"),
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_house_list_is_checked_before_use() {
        assert!(check(&sample()).is_ok());
        assert!(check(&[]).is_ok(), "no chain: a list without comparison");
        let mut twice = sample();
        twice.push(twice[0].clone());
        assert!(check(&twice).is_err());
        for bad in ["", "Drive A", "a/b", &"x".repeat(33)] {
            let mut list = sample();
            list[0].id = bad.into();
            assert!(check(&list).is_err(), "{bad}");
        }
        let mut plain = sample();
        plain[0].site = "http://drive-a.example".into();
        assert!(check(&plain).is_err());
    }
}
