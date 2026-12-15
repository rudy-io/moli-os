//! `moli-os backup <dir>` and `moli-os restore <dir>`: everything Moli knows
//! about the house, in one folder.
//!
//! - SQLite databases are copied with `VACUUM INTO`: a consistent snapshot,
//!   safe while Moli runs (WAL), compact, a standalone file.
//! - Small files are copied as they are (`secrets.enc` stays encrypted: the
//!   master key lives in a secrets manager, never in a backup).
//! - The house plan's images (`plan/`) go along with `plan.json`, and the
//!   Cellier's receipt photos (`receipts/`) with `pantry.db`.
//! - `manifest.json` says when, which version, and each file's size.
//!
//! Restoring is for a stopped Moli and never overwrites without `--force`.
//! Every file is checked against the manifest before anything is written:
//! a damaged backup restores nothing rather than half of the house.

use std::path::Path;

use anyhow::{Context as _, bail};

/// SQLite databases: copied through SQLite itself.
const DATABASES: [&str; 3] = ["history.db", "energy.db", "pantry.db"];
/// Whether a file name is one a folder of [`FOLDERS`] keeps.
type NameCheck = fn(&str) -> bool;
/// Folders of images, each with the check its file names pass: only those
/// are copied, and a manifest naming anything else is refused.
const FOLDERS: [(&str, NameCheck); 5] = [
    ("plan", moli_api::plan_image_name_ok),
    ("receipts", moli_pantry::receipt_photo_name_ok),
    // The people's photos, and those of the calendar's people without an
    // account (a child): one file per person, named by them.
    ("photos", plain_name_ok),
    ("photos-famille", plain_name_ok),
    // The calendars kept in the data folder (`calendars/<id>.ics`).
    ("calendars", calendar_name_ok),
];

/// A plain file name (`alex`, `p-1a2b`): letters, digits, `-` and `_`, no
/// dot, no slash.
fn plain_name_ok(name: &str) -> bool {
    (1..=80).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A calendar file: a plain name and `.ics`.
fn calendar_name_ok(name: &str) -> bool {
    name.strip_suffix(".ics").is_some_and(plain_name_ok)
}
/// The house's configuration, what an agent or a person sets (as opposed to
/// what the house records): a restore point copies these before an agent's
/// first write (`moli_runtime::changes`), and `moli-os restore` puts such a
/// point back like a backup.
pub const CONFIG_FILES: [&str; 11] = [
    "moli.toml",
    crate::managed_airzone::FILE,
    crate::managed_devices::FILE,
    "plan.json",
    "phones.json",
    "vehicles.json",
    "labels.toml",
    "home.json",
    "tuya.json",
    "automations.json",
    "trusted-profiles.toml",
];

/// Everything else worth keeping (missing ones are skipped).
const FILES: [&str; 24] = [
    "moli.toml",
    crate::managed_airzone::FILE,
    crate::managed_devices::FILE,
    "plan.json",
    "phones.json",
    "vehicles.json",
    "former-emails.json",
    // Chores, rewards, meals of the family's page (#410).
    "famille.json",
    "secrets.enc",
    "private-state.enc",
    "labels.toml",
    "home.json",
    "tuya.json",
    "automations.json",
    "automation-runs.jsonl",
    moli_runtime::changes::FILE,
    "journal.jsonl",
    "journal.jsonl.1",
    "state.json",
    "state.devices.json",
    "state.observations.json",
    "trusted-profiles.toml",
    "perf.jsonl",
    "bench.json",
];

pub fn backup(data_dir: &Path, dir: &Path) -> anyhow::Result<()> {
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        bail!(
            "{} is not empty: a backup goes into a new folder",
            dir.display()
        );
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut files = serde_json::Map::new();
    for name in DATABASES {
        let source = data_dir.join(name);
        if !source.exists() {
            continue;
        }
        let target = dir.join(name);
        let db = rusqlite::Connection::open_with_flags(
            &source,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("cannot open {name}"))?;
        db.execute("VACUUM INTO ?1", [target.to_string_lossy().as_ref()])
            .with_context(|| format!("cannot snapshot {name}"))?;
        files.insert(name.into(), std::fs::metadata(&target)?.len().into());
    }
    for name in FILES {
        let source = data_dir.join(name);
        if !source.exists() {
            continue;
        }
        let bytes = std::fs::copy(&source, dir.join(name))
            .with_context(|| format!("cannot copy {name}"))?;
        files.insert(name.into(), bytes.into());
    }
    for (folder, name_ok) in FOLDERS {
        let Ok(entries) = std::fs::read_dir(data_dir.join(folder)) else {
            continue;
        };
        std::fs::create_dir_all(dir.join(folder))?;
        for entry in entries.filter_map(Result::ok) {
            let Some(name) = entry
                .file_name()
                .to_str()
                .filter(|n| name_ok(n))
                .map(str::to_owned)
            else {
                continue;
            };
            let bytes = std::fs::copy(entry.path(), dir.join(folder).join(&name))
                .with_context(|| format!("cannot copy {folder}/{name}"))?;
            files.insert(format!("{folder}/{name}"), bytes.into());
        }
    }
    let manifest = serde_json::json!({
        "moli_os": env!("CARGO_PKG_VERSION"),
        "taken_ms": moli_core::now_ms(),
        "files": files,
    });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;
    println!(
        "backup: {} files in {} (secrets stay encrypted; the master key is not in it)",
        files.len(),
        dir.display()
    );
    Ok(())
}

pub fn restore(data_dir: &Path, dir: &Path, force: bool) -> anyhow::Result<()> {
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join("manifest.json"))
            .with_context(|| format!("{} has no manifest.json: not a backup", dir.display()))?,
    )?;
    let listed = manifest["files"]
        .as_object()
        .context("manifest without files")?;
    let names: Vec<String> = listed.keys().cloned().collect();
    // Only names this program writes: a manifest never chooses a path.
    if let Some(odd) = names.iter().find(|n| !known_name(n)) {
        bail!("unexpected file in the manifest: {odd:?}");
    }
    // The whole backup is checked before the first byte is written.
    for name in &names {
        let expected = listed[name.as_str()].as_u64();
        let found = std::fs::metadata(dir.join(name)).map(|m| m.len()).ok();
        if expected.is_none() || found != expected {
            bail!(
                "{name}: {} bytes in the backup, {} in its manifest: damaged backup, nothing restored",
                found.map_or_else(|| "no".to_owned(), |n| n.to_string()),
                expected.map_or_else(|| "?".to_owned(), |n| n.to_string()),
            );
        }
    }
    // An older backup has no authoritative cache. Keeping a newer sidecar
    // would resurrect devices/readings or a private catalogue from another
    // connection instead of restoring the old backup's actual state. A newer
    // Airzone registry would also resurrect gateways or permissions.
    // A restore point holds the configuration only: what it does not list
    // is not its to remove.
    let config_only = manifest["config_only"].as_bool() == Some(true);
    let obsolete: Vec<_> = [
        "state.devices.json",
        "state.observations.json",
        "private-state.enc",
        crate::managed_airzone::FILE,
        crate::managed_devices::FILE,
    ]
    .into_iter()
    .filter(|name| !config_only && !listed.contains_key(*name) && data_dir.join(name).exists())
    .collect();
    let existing = names.iter().filter(|n| data_dir.join(n).exists()).count() + obsolete.len();
    if existing != 0 && !force {
        bail!(
            "{} already holds {} of these files: stop moli-os, then restore with --force",
            data_dir.display(),
            existing
        );
    }
    std::fs::create_dir_all(data_dir)?;
    for (folder, _) in FOLDERS {
        let prefix = format!("{folder}/");
        if names.iter().any(|n| n.starts_with(&prefix)) {
            std::fs::create_dir_all(data_dir.join(folder))?;
        }
    }
    for name in &names {
        let target = data_dir.join(name);
        // A database restored next to a stale WAL would replay it.
        if DATABASES.contains(&name.as_str()) {
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(data_dir.join(format!("{name}{suffix}")));
            }
        }
        std::fs::copy(dir.join(name), &target).with_context(|| format!("cannot restore {name}"))?;
    }
    // Only after every manifest entry and the overwrite permission have been
    // checked, and all listed files copied. No unrelated data is removed.
    for name in obsolete {
        std::fs::remove_file(data_dir.join(name))
            .with_context(|| format!("cannot remove obsolete {name}"))?;
    }
    println!(
        "restored {} files into {} (taken {} ms since the epoch)",
        names.len(),
        data_dir.display(),
        manifest["taken_ms"]
    );
    Ok(())
}

fn known_name(name: &str) -> bool {
    DATABASES.contains(&name)
        || FILES.contains(&name)
        || FOLDERS.iter().any(|(folder, name_ok)| {
            name.strip_prefix(folder)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(name_ok)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_and_calendar_names_are_plain() {
        assert!(plain_name_ok("alex"));
        assert!(plain_name_ok("p-1a2b_c"));
        for wrong in ["", "..", "a/b", "a.jpg", r"x\y"] {
            assert!(!plain_name_ok(wrong), "{wrong}");
        }
        assert!(calendar_name_ok("sam-perso.ics"));
        assert!(!calendar_name_ok("../x.ics"));
        assert!(!calendar_name_ok("x.txt"));
    }

    #[test]
    fn a_backup_restores_into_an_empty_home() {
        let base = std::env::temp_dir().join(format!("moli-backup-{}", std::process::id()));
        let (data, saved, fresh) = (base.join("data"), base.join("saved"), base.join("fresh"));
        std::fs::create_dir_all(&data).unwrap();
        let db = rusqlite::Connection::open(data.join("history.db")).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode = WAL; CREATE TABLE t (v INTEGER); INSERT INTO t VALUES (42);",
        )
        .unwrap();
        let pantry = rusqlite::Connection::open(data.join("pantry.db")).unwrap();
        pantry
            .execute_batch(
                "PRAGMA journal_mode = WAL; CREATE TABLE items (text TEXT);
                 INSERT INTO items VALUES ('couches');",
            )
            .unwrap();
        std::fs::write(data.join("labels.toml"), "x = 1\n").unwrap();
        let definitions = br#"{"version":1,"devices":{},"unclaimed":{}}"#;
        std::fs::write(data.join("state.devices.json"), definitions).unwrap();
        let observations =
            br#"{"version":2,"generation":[1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"states":{}}"#;
        std::fs::write(data.join("state.observations.json"), observations).unwrap();
        let private_state = b"opaque encrypted private-state snapshot";
        std::fs::write(data.join("private-state.enc"), private_state).unwrap();
        for name in [
            "private-state.enc.lock",
            "private-state.enc.lease",
            "private-state.enc.tmp",
        ] {
            std::fs::write(data.join(name), b"not backed up").unwrap();
        }
        std::fs::create_dir_all(data.join("plan")).unwrap();
        std::fs::write(data.join("plan").join("0123456789abcdef.png"), b"png").unwrap();
        std::fs::write(data.join("plan").join("notes.txt"), b"not a plan").unwrap();

        backup(&data, &saved).unwrap();
        assert!(
            backup(&data, &saved).is_err(),
            "never into a non-empty folder"
        );
        restore(&fresh, &saved, false).unwrap();
        let back = rusqlite::Connection::open(fresh.join("history.db")).unwrap();
        let v: i64 = back.query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 42);
        let cellier = rusqlite::Connection::open(fresh.join("pantry.db")).unwrap();
        let text: String = cellier
            .query_row("SELECT text FROM items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(text, "couches", "the pantry comes back too");
        assert_eq!(
            std::fs::read(fresh.join("state.devices.json")).unwrap(),
            definitions
        );
        assert_eq!(
            std::fs::read(fresh.join("state.observations.json")).unwrap(),
            observations
        );
        assert_eq!(
            std::fs::read(fresh.join("private-state.enc")).unwrap(),
            private_state
        );
        for name in [
            "private-state.enc.lock",
            "private-state.enc.lease",
            "private-state.enc.tmp",
        ] {
            assert!(!saved.join(name).exists());
            assert!(!fresh.join(name).exists());
            assert!(!known_name(name));
        }
        assert_eq!(
            std::fs::read_to_string(fresh.join("labels.toml")).unwrap(),
            "x = 1\n"
        );
        assert_eq!(
            std::fs::read(fresh.join("plan").join("0123456789abcdef.png")).unwrap(),
            b"png",
            "the plan's images come back"
        );
        assert!(!fresh.join("plan").join("notes.txt").exists());
        assert!(
            restore(&fresh, &saved, false).is_err(),
            "no overwrite without --force"
        );
        restore(&fresh, &saved, true).unwrap();
        // A damaged backup restores nothing.
        std::fs::write(saved.join("labels.toml"), "x = 12345\n").unwrap();
        let other = base.join("other");
        assert!(restore(&other, &saved, false).is_err());
        assert!(!other.join("history.db").exists(), "nothing half-restored");
        drop((db, back, pantry, cellier));
        let _ = std::fs::remove_dir_all(base);
    }

    /// The Cellier's receipts come back with their photos: the draft in
    /// `pantry.db`, its shots in `receipts/` (a half-written one stays out).
    #[tokio::test]
    async fn receipt_photos_come_back_with_the_pantry() {
        let base =
            std::env::temp_dir().join(format!("moli-backup-receipts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, saved, fresh) = (base.join("data"), base.join("saved"), base.join("fresh"));
        std::fs::create_dir_all(&data).unwrap();
        let hub = moli_runtime::Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let pantry = moli_pantry::Pantry::open(&hub, &data).unwrap();
        let shots = vec![vec![0xFF, 0xD8, 1], vec![0xFF, 0xD8, 2]];
        let draft = moli_pantry::ReceiptDraft {
            provider: "enseigne-x".into(),
            store: "Ville-A".into(),
            at: None,
            total_cents: Some(250),
            lines: Vec::new(),
            unreadable: false,
            items_done: Vec::new(),
        };
        let receipt = pantry
            .add_receipt(
                shots.clone(),
                draft,
                serde_json::json!({}),
                "model-x".into(),
                "Sam".into(),
            )
            .await
            .unwrap();
        let half = data
            .join("receipts")
            .join(format!("{}-3.jpg.tmp", receipt.id));
        std::fs::write(&half, b"half").unwrap();
        drop(pantry);

        backup(&data, &saved).unwrap();
        restore(&fresh, &saved, false).unwrap();
        let back = moli_pantry::Pantry::open(&hub, &fresh).unwrap();
        assert_eq!(back.receipt(receipt.id).await.unwrap().photos, 2);
        for (n, shot) in shots.iter().enumerate() {
            assert_eq!(
                &std::fs::read(back.photo_path(receipt.id, n + 1)).unwrap(),
                shot,
                "shot {}",
                n + 1
            );
        }
        assert!(
            !fresh
                .join("receipts")
                .join(format!("{}-3.jpg.tmp", receipt.id))
                .exists()
        );
        assert!(!known_name("receipts/../moli.toml"));
        assert!(!known_name("receipts/1-1.jpg.tmp"));
        assert!(known_name("receipts/1-1.jpg"));
        drop(back);
        let _ = std::fs::remove_dir_all(base);
    }

    #[derive(Debug)]
    struct OfflineFixture;
    impl moli_runtime::Driver for OfflineFixture {
        fn kind(&self) -> &'static str {
            "synthetic"
        }
        fn run<'a>(
            &'a self,
            ctx: &'a mut moli_runtime::DriverCtx,
        ) -> moli_runtime::BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                ctx.cancelled().await;
                Ok(())
            })
        }
    }

    async fn assert_newer_cache(data_dir: &Path, expected: Option<bool>) {
        let hub = moli_runtime::Hub::new(moli_runtime::HubOptions {
            state_path: Some(data_dir.join("state.json")),
            ..moli_runtime::HubOptions::default()
        })
        .unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        let task = moli_runtime::spawn_driver(
            &hub,
            "synthetic".into(),
            std::sync::Arc::new(OfflineFixture),
            cancel.clone(),
        );
        assert_eq!(
            hub.device(&"synthetic:newer".into()).is_some(),
            expected.is_some(),
            "newer inventory must not resurrect"
        );
        assert_eq!(
            hub.state(&moli_core::PointId::from("synthetic:newer/on"))
                .map(|sample| sample.value),
            expected.map(moli_core::Value::Bool),
            "newer observations must not resurrect"
        );
        cancel.cancel();
        task.await.unwrap();
    }

    #[test]
    fn legacy_restore_clears_newer_airzone_registry_but_preserves_unrelated_omissions() {
        let base = std::env::temp_dir().join(format!("moli-airzone-legacy-{}", std::process::id()));
        let (data, saved, target) = (base.join("data"), base.join("saved"), base.join("target"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(data.join("labels.toml"), b"x = 1\n").unwrap();
        backup(&data, &saved).unwrap();
        let registry = target.join(crate::managed_airzone::FILE);
        std::fs::write(&registry, b"newer registry").unwrap();
        std::fs::write(target.join("secrets.enc"), b"keep unrelated omission").unwrap();
        assert!(restore(&target, &saved, false).is_err());
        assert!(registry.exists());
        std::fs::write(saved.join("labels.toml"), b"damaged").unwrap();
        assert!(restore(&target, &saved, true).is_err());
        assert!(registry.exists());
        std::fs::write(saved.join("labels.toml"), b"x = 1\n").unwrap();
        restore(&target, &saved, true).unwrap();
        assert!(
            !registry.exists(),
            "older backups must not revive newer gateway permissions"
        );
        assert_eq!(
            std::fs::read(target.join("secrets.enc")).unwrap(),
            b"keep unrelated omission"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn restoring_a_legacy_backup_removes_only_absent_state_sidecars_after_validation() {
        let base = std::env::temp_dir().join(format!("moli-legacy-backup-{}", std::process::id()));
        let (data, saved, target) = (base.join("data"), base.join("saved"), base.join("target"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        let old_state = br#"{"synthetic:older":{"on":{"value":false,"ts":1}}}"#;
        std::fs::write(data.join("state.json"), old_state).unwrap();
        std::fs::write(data.join("labels.toml"), "x = 1\n").unwrap();
        backup(&data, &saved).unwrap();
        // The sidecars are the only collisions: removing them also requires --force.
        let sample = serde_json::json!({"on":{"value":true,"ts":2}});
        let generation = [1_u8; 16];
        let definitions = serde_json::to_vec(&serde_json::json!({
            "version":2,"generation":generation,"unclaimed":{},
            "devices":{"synthetic:newer":{
                "kind":"synthetic","integration":"synthetic",
                "device":{"id":"synthetic:newer","instance":"synthetic","native_name":"Newer device",
                    "points":[{"key":"on","label":"On","kind":{"type":"binary"},
                        "access":{"read":true,"write":true},"semantic":"on_off"}]},
                "states":sample
            }}
        })).unwrap();
        let observations = serde_json::to_vec(&serde_json::json!({
            "version":2,"generation":generation,"states":{"synthetic:newer":sample}
        }))
        .unwrap();
        let sidecars = [
            ("state.devices.json", definitions),
            ("state.observations.json", observations),
            ("private-state.enc", b"newer private catalogue".to_vec()),
        ];
        for (name, content) in &sidecars {
            std::fs::write(target.join(name), content).unwrap();
        }
        assert_newer_cache(&target, Some(true)).await;
        std::fs::write(target.join("unrelated.txt"), b"keep me").unwrap();
        assert!(restore(&target, &saved, false).is_err());
        assert!(!target.join("state.json").exists());
        // Neither an unknown path nor a damaged late entry may erase the cache.
        let manifest_path = saved.join("manifest.json");
        let manifest_bytes = std::fs::read(&manifest_path).unwrap();
        let mut invalid: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
        invalid["files"]["unexpected.json"] = 0.into();
        std::fs::write(&manifest_path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(restore(&target, &saved, true).is_err());
        std::fs::write(&manifest_path, manifest_bytes).unwrap();
        std::fs::write(saved.join("state.json"), b"damaged").unwrap();
        assert!(restore(&target, &saved, true).is_err());
        for (name, content) in &sidecars {
            assert_eq!(std::fs::read(target.join(name)).unwrap(), *content);
        }
        assert!(!target.join("labels.toml").exists());
        std::fs::write(saved.join("state.json"), old_state).unwrap();
        restore(&target, &saved, true).unwrap();
        assert_eq!(std::fs::read(target.join("state.json")).unwrap(), old_state);
        assert!(!target.join("state.devices.json").exists());
        assert!(!target.join("state.observations.json").exists());
        assert!(!target.join("private-state.enc").exists());
        assert_newer_cache(&target, None).await;
        assert_eq!(
            std::fs::read(target.join("unrelated.txt")).unwrap(),
            b"keep me"
        );
        std::fs::remove_dir_all(base).unwrap();
    }
}
