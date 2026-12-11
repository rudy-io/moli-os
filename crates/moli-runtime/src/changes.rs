//! The history of configuration changes: what a person or an agent changed
//! in the house's configuration (a device's name or room, an automation),
//! what it was before, what it became, who did it, through what, when, why,
//! and in which session. It is what « Défaire » puts back.
//!
//! - **Sessions.** An agent's writes are grouped: the same origin, the same
//!   name and the same client, with less than [`SESSION_GAP_MS`] between two
//!   writes, are one session. A person's changes carry no session.
//! - **Restore points.** Before the first write of an agent's session, the
//!   configuration files are copied into `restore-points/<id>/`, with a
//!   manifest in the format of `moli-os backup` (marked `config_only`): small
//!   files, an instant copy. The live « back to this point » puts back, through
//!   the same guarded paths, what the history says each target was at that
//!   moment; the copy is the safety net for everything else (Moli stopped,
//!   `moli-os restore <folder> --force`).
//! - **Context.** Who calls (an MCP tool, the dashboard) knows the reason and
//!   the client; the code that writes knows the before and the after. The
//!   first hands the second a [`Context`] through [`within`], without
//!   threading it through every signature.
//!
//! Written as JSON Lines (`changes.jsonl`), the last [`KEEP`] changes are
//! read back at start; past twice that, the file is rewritten with them.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use moli_core::{DeviceId, Origin, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

/// Two writes of the same agent further apart than this are two sessions.
pub const SESSION_GAP_MS: u64 = 30 * 60 * 1000;
/// Changes kept in memory and on disk.
pub const KEEP: usize = 5_000;
/// Restore points kept; the oldest go first.
pub const POINTS_KEPT: usize = 30;
/// The file of the history, in the data folder.
pub const FILE: &str = "changes.jsonl";
/// The folder of the restore points, in the data folder.
pub const POINTS_DIR: &str = "restore-points";
/// Longest reason kept (the agent's sentence).
const MAX_REASON: usize = 300;
/// Longest name of an actor or a client kept.
const MAX_NAME: usize = 120;

/// What a change is about: one thing an undo puts back as a whole.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// A device's label: its name, its room, the names of its points.
    Label { device: DeviceId },
    /// An automation: its name, its mode, its graph, its note.
    Automation { id: String },
}

/// One change of the configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub id: u64,
    pub ts: u64,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// The agent's session (none for a person).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Why, in the agent's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub target: Target,
    /// What it was (`null`: it did not exist).
    pub before: Json,
    /// What it became (`null`: it is gone).
    pub after: Json,
    /// The changes this one takes back (an undo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undoes: Vec<u64>,
    /// The restore point this one goes back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<String>,
}

/// A copy of the configuration files, taken before an agent's first write.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RestorePoint {
    pub id: String,
    pub ts: u64,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The last change before it: going back to it puts back what every
    /// later change touched.
    pub after_change: u64,
    /// The files copied (those that existed).
    pub files: Vec<String>,
}

/// What the caller knows and the writer does not.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// Why, in the agent's words.
    pub reason: Option<String>,
    /// Which client (an MCP session, a connection): two clients of the same
    /// agent are two sessions.
    pub client: Option<String>,
    /// The agent's own name, when the writer only knows a generic one.
    pub actor: Option<String>,
    /// The changes the write takes back.
    pub undoes: Vec<u64>,
    /// The restore point the write goes back to.
    pub point: Option<String>,
    /// The surface the agent came through, when the writer only knows that
    /// an agent writes (an automation saved through MCP): one client, one
    /// session, whatever it changes.
    pub origin: Option<Origin>,
}

tokio::task_local! {
    static CONTEXT: Context;
}

/// Runs `f` with `context`: the changes it records carry it.
pub async fn within<F: std::future::Future>(context: Context, f: F) -> F::Output {
    CONTEXT.scope(context, f).await
}

fn context() -> Context {
    CONTEXT.try_with(Clone::clone).unwrap_or_default()
}

/// Where the history and its restore points live.
#[derive(Clone, Debug)]
pub struct ChangesOptions {
    /// The data folder: `changes.jsonl` and `restore-points/` go there.
    pub data_dir: PathBuf,
    /// The configuration files a restore point copies (names in `data_dir`).
    pub config_files: Vec<String>,
}

/// An agent writes; a person changes; the house itself (a driver naming a
/// device it found, an approved automation) is not in this history.
#[must_use]
pub fn is_agent(origin: Origin) -> bool {
    matches!(origin, Origin::Api | Origin::Mcp | Origin::Assistant)
}

/// A person's hand: the dashboard with or without a code, this machine's CLI.
#[must_use]
pub fn is_person(origin: Origin) -> bool {
    matches!(origin, Origin::Ui | Origin::Household | Origin::Cli)
}

/// A write about to happen, as [`Changes::begin`] saw it.
#[derive(Clone, Debug)]
pub struct Begun {
    recorded: bool,
    origin: Origin,
    actor: Option<String>,
    session: Option<String>,
    context: Context,
}

#[derive(Debug, Default)]
struct State {
    list: VecDeque<Arc<Change>>,
    next_id: u64,
    /// Open sessions: key → (id, last write).
    sessions: HashMap<String, (String, u64)>,
    points: Vec<RestorePoint>,
}

#[derive(Debug)]
pub struct Changes {
    opts: Option<ChangesOptions>,
    state: Mutex<State>,
    /// One restore point at a time, and a session's first write waits for it.
    opening: tokio::sync::Mutex<()>,
}

impl Changes {
    pub(crate) fn open(opts: Option<ChangesOptions>) -> Self {
        let mut state = State {
            next_id: 1,
            ..State::default()
        };
        if let Some(o) = &opts {
            let path = o.data_dir.join(FILE);
            let (list, rewrite) = load(&path);
            if rewrite && let Err(e) = rewrite_file(&path, &list) {
                tracing::warn!(error = %e, "cannot trim the history of changes");
            }
            state.next_id = list.back().map_or(1, |c| c.id + 1);
            state.list = list;
            state.points = load_points(&o.data_dir.join(POINTS_DIR));
        }
        Self {
            opts,
            state: Mutex::new(state),
            opening: tokio::sync::Mutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Before a write: the agent's session (opened, with its restore point,
    /// if this is its first write). Call [`Changes::record`] once written.
    pub async fn begin(&self, origin: Origin, actor: Option<&str>) -> Begun {
        let context = context();
        let actor = context
            .actor
            .clone()
            .or_else(|| actor.map(str::to_owned))
            .map(|a| bounded(&a, MAX_NAME))
            .filter(|a| !a.is_empty());
        let origin = match context.origin {
            Some(surface) if is_agent(origin) && is_agent(surface) => surface,
            _ => origin,
        };
        let recorded = is_agent(origin) || is_person(origin);
        if !is_agent(origin) {
            return Begun {
                recorded,
                origin,
                actor,
                session: None,
                context,
            };
        }
        let _opening = self.opening.lock().await;
        let now = now_ms();
        // One MCP session is one agent, whatever name it gives each call;
        // without one, the name tells two agents of the same machine apart.
        let key = match context.client.as_deref() {
            Some(client) if client.starts_with("mcp:") => format!("{origin:?}|{client}"),
            client => format!(
                "{origin:?}|{}|{}",
                actor.as_deref().unwrap_or(""),
                client.unwrap_or("")
            ),
        };
        let (session, new) = {
            let mut state = self.lock();
            match state.sessions.get_mut(&key) {
                Some((id, last)) if now.saturating_sub(*last) < SESSION_GAP_MS => {
                    *last = now;
                    (id.clone(), false)
                }
                _ => {
                    // Unique even for two sessions opened in the same millisecond.
                    let base = format!("{}-{now}", origin_name(origin));
                    let taken = |id: &str| {
                        state.sessions.values().any(|(s, _)| s == id)
                            || state.list.iter().any(|c| c.session.as_deref() == Some(id))
                    };
                    let mut id = base.clone();
                    let mut n = 1;
                    while taken(&id) {
                        id = format!("{base}-{n}");
                        n += 1;
                    }
                    state.sessions.insert(key, (id.clone(), now));
                    state
                        .sessions
                        .retain(|_, (_, last)| now.saturating_sub(*last) < SESSION_GAP_MS);
                    (id, true)
                }
            }
        };
        if new && let Err(e) = self.take_point(origin, actor.clone(), &session).await {
            tracing::warn!(error = %e, session, "no restore point for this session");
        }
        Begun {
            recorded,
            origin,
            actor,
            session: Some(session),
            context,
        }
    }

    /// After a write: what `target` was and what it became. Nothing is
    /// recorded when they are the same (a refused or empty change).
    pub fn record(
        &self,
        begun: &Begun,
        target: Target,
        before: Json,
        after: Json,
    ) -> Option<Arc<Change>> {
        if !begun.recorded || before == after {
            return None;
        }
        let change = {
            let mut state = self.lock();
            let change = Arc::new(Change {
                id: state.next_id,
                ts: now_ms(),
                origin: begun.origin,
                actor: begun.actor.clone(),
                session: begun.session.clone(),
                reason: begun
                    .context
                    .reason
                    .as_deref()
                    .map(|r| bounded(r, MAX_REASON))
                    .filter(|r| !r.is_empty()),
                target,
                before,
                after,
                undoes: begun.context.undoes.clone(),
                point: begun.context.point.clone(),
            });
            state.next_id += 1;
            state.list.push_back(Arc::clone(&change));
            while state.list.len() > KEEP {
                state.list.pop_front();
            }
            change
        };
        if let Some(o) = &self.opts
            && let Err(e) = append(&o.data_dir.join(FILE), &change)
        {
            tracing::warn!(error = %e, id = change.id, "cannot write the change to disk");
        }
        tracing::info!(id = change.id, origin = ?change.origin, "configuration change");
        Some(change)
    }

    /// The most recent changes first, at most `limit`, of `session` only if
    /// given.
    #[must_use]
    pub fn list(&self, limit: usize, session: Option<&str>) -> Vec<Arc<Change>> {
        self.lock()
            .list
            .iter()
            .rev()
            .filter(|c| session.is_none_or(|s| c.session.as_deref() == Some(s)))
            .take(limit)
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn get(&self, id: u64) -> Option<Arc<Change>> {
        self.lock().list.iter().find(|c| c.id == id).cloned()
    }

    /// Every change after `id`, oldest first.
    #[must_use]
    pub fn after(&self, id: u64) -> Vec<Arc<Change>> {
        self.lock()
            .list
            .iter()
            .filter(|c| c.id > id)
            .cloned()
            .collect()
    }

    /// Every change of `session`, oldest first.
    #[must_use]
    pub fn of_session(&self, session: &str) -> Vec<Arc<Change>> {
        self.lock()
            .list
            .iter()
            .filter(|c| c.session.as_deref() == Some(session))
            .cloned()
            .collect()
    }

    /// The changes some later change took back.
    #[must_use]
    pub fn undone(&self) -> BTreeSet<u64> {
        self.lock()
            .list
            .iter()
            .flat_map(|c| c.undoes.iter().copied())
            .collect()
    }

    /// The restore points, the most recent first.
    #[must_use]
    pub fn points(&self) -> Vec<RestorePoint> {
        self.lock().points.iter().rev().cloned().collect()
    }

    #[must_use]
    pub fn point(&self, id: &str) -> Option<RestorePoint> {
        self.lock().points.iter().find(|p| p.id == id).cloned()
    }

    /// Copies the configuration files into a new restore point.
    async fn take_point(
        &self,
        origin: Origin,
        actor: Option<String>,
        session: &str,
    ) -> std::io::Result<()> {
        let Some(o) = self.opts.clone() else {
            return Ok(());
        };
        let ts = now_ms();
        // Two sessions opened in the same millisecond each get their own
        // point (`begin` serializes the openings, so no race here).
        let (after_change, id) = {
            let state = self.lock();
            let taken = |id: &str| {
                state.points.iter().any(|p| p.id == id)
                    || o.data_dir.join(POINTS_DIR).join(id).exists()
            };
            let mut id = ts.to_string();
            let mut n = 1;
            while taken(&id) {
                id = format!("{ts}-{n}");
                n += 1;
            }
            (state.next_id - 1, id)
        };
        let point = RestorePoint {
            id: id.clone(),
            ts,
            origin,
            actor,
            session: Some(session.to_owned()),
            after_change,
            files: Vec::new(),
        };
        let point = tokio::task::spawn_blocking(move || write_point(&o, point))
            .await
            .map_err(std::io::Error::other)??;
        let gone: Vec<String> = {
            let mut state = self.lock();
            state.points.retain(|p| p.id != point.id);
            state.points.push(point);
            let extra = state.points.len().saturating_sub(POINTS_KEPT);
            state.points.drain(..extra).map(|p| p.id).collect()
        };
        if let Some(o) = &self.opts {
            for old in gone {
                let dir = o.data_dir.join(POINTS_DIR).join(&old);
                if let Err(e) = std::fs::remove_dir_all(&dir) {
                    tracing::warn!(error = %e, point = old, "cannot remove an old restore point");
                }
            }
        }
        tracing::info!(point = id, session, "restore point taken");
        Ok(())
    }
}

fn origin_name(origin: Origin) -> &'static str {
    match origin {
        Origin::Mcp => "mcp",
        Origin::Assistant => "moli",
        _ => "api",
    }
}

/// One line, no control characters, at most `max` characters.
fn bounded(text: &str, max: usize) -> String {
    let line: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect();
    line
}

fn load(path: &Path) -> (VecDeque<Arc<Change>>, bool) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (VecDeque::new(), false);
    };
    let mut list: VecDeque<Arc<Change>> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .map(Arc::new)
        .collect();
    let lines = text.lines().count();
    while list.len() > KEEP {
        list.pop_front();
    }
    (list, lines > 2 * KEEP)
}

fn rewrite_file(path: &Path, list: &VecDeque<Arc<Change>>) -> std::io::Result<()> {
    let mut text = String::new();
    for change in list {
        text.push_str(&serde_json::to_string(&**change).map_err(std::io::Error::other)?);
        text.push('\n');
    }
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

fn append(path: &Path, change: &Change) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut line = serde_json::to_vec(change).map_err(std::io::Error::other)?;
    line.push(b'\n');
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(&line)
}

/// A restore point's folder name: digits only (a manifest never chooses a path).
fn point_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 20 && name.bytes().all(|b| b.is_ascii_digit())
}

fn load_points(dir: &Path) -> Vec<RestorePoint> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut points: Vec<RestorePoint> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_str().is_some_and(point_name_ok))
        .filter_map(|e| {
            let manifest: Json =
                serde_json::from_slice(&std::fs::read(e.path().join("manifest.json")).ok()?)
                    .ok()?;
            let mut point: RestorePoint = serde_json::from_value(manifest["point"].clone()).ok()?;
            (point.id == e.file_name().to_str()?).then_some(())?;
            point.files = manifest["files"]
                .as_object()
                .map(|f| f.keys().cloned().collect())
                .unwrap_or_default();
            Some(point)
        })
        .collect();
    points.sort_by(|a, b| (a.ts, a.id.len(), &a.id).cmp(&(b.ts, b.id.len(), &b.id)));
    points
}

/// Copies the configuration files, then writes the manifest (last: a folder
/// without one is no restore point).
fn write_point(o: &ChangesOptions, mut point: RestorePoint) -> std::io::Result<RestorePoint> {
    let dir = o.data_dir.join(POINTS_DIR).join(&point.id);
    std::fs::create_dir_all(&dir)?;
    let mut files = serde_json::Map::new();
    for name in &o.config_files {
        let source = o.data_dir.join(name);
        if !source.is_file() {
            continue;
        }
        let bytes = std::fs::copy(&source, dir.join(name))?;
        files.insert(name.clone(), bytes.into());
        point.files.push(name.clone());
    }
    let manifest = serde_json::json!({
        "moli_os": env!("CARGO_PKG_VERSION"),
        "taken_ms": point.ts,
        "config_only": true,
        "files": files,
        "point": point,
    });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).map_err(std::io::Error::other)? + "\n",
    )?;
    Ok(point)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("moli-changes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn opts(dir: &Path) -> ChangesOptions {
        ChangesOptions {
            data_dir: dir.to_owned(),
            config_files: vec!["labels.toml".into(), "automations.json".into()],
        }
    }

    fn label(device: &str) -> Target {
        Target::Label {
            device: DeviceId::from(device),
        }
    }

    #[tokio::test]
    async fn an_agents_first_write_takes_a_restore_point_and_opens_a_session() {
        let dir = folder("point");
        std::fs::write(dir.join("labels.toml"), "[lampe]\nname = \"Lampe\"\n").unwrap();
        let changes = Changes::open(Some(opts(&dir)));
        let context = Context {
            reason: Some("ranger le salon".into()),
            client: Some("client-a".into()),
            ..Context::default()
        };
        let begun = within(context.clone(), changes.begin(Origin::Mcp, Some("agent"))).await;
        let first = changes
            .record(
                &begun,
                label("lampe"),
                Json::Null,
                serde_json::json!({"name": "Lampe"}),
            )
            .unwrap();
        assert_eq!(first.reason.as_deref(), Some("ranger le salon"));
        let session = first.session.clone().unwrap();
        // The same agent, the same client: the same session, no new point.
        let again = within(context, changes.begin(Origin::Mcp, Some("agent"))).await;
        changes.record(
            &again,
            label("prise"),
            Json::Null,
            serde_json::json!({"name": "Prise"}),
        );
        assert_eq!(changes.of_session(&session).len(), 2);
        let points = changes.points();
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].session.as_deref(), Some(session.as_str()));
        assert_eq!(points[0].after_change, 0);
        assert_eq!(points[0].files, vec!["labels.toml".to_owned()]);
        let copied = dir.join(POINTS_DIR).join(&points[0].id).join("labels.toml");
        assert!(std::fs::read_to_string(copied).unwrap().contains("Lampe"));
        // Another client of the same agent: another session, another point.
        let other = within(
            Context {
                client: Some("client-b".into()),
                ..Context::default()
            },
            changes.begin(Origin::Mcp, Some("agent")),
        )
        .await;
        assert_ne!(other.session, Some(session));
        assert_eq!(changes.points().len(), 2);
    }

    #[tokio::test]
    async fn a_person_has_no_session_and_the_house_is_not_recorded() {
        let changes = Changes::open(None);
        let person = changes.begin(Origin::Ui, Some("tableau de bord")).await;
        let change = changes
            .record(
                &person,
                label("lampe"),
                Json::Null,
                serde_json::json!({"room": "Salon"}),
            )
            .unwrap();
        assert_eq!(change.session, None);
        let house = changes.begin(Origin::System, None).await;
        assert!(
            changes
                .record(&house, label("lampe"), Json::Null, serde_json::json!({}))
                .is_none()
        );
        // Nothing changed, nothing recorded.
        assert!(
            changes
                .record(&person, label("x"), Json::Null, Json::Null)
                .is_none()
        );
        assert!(changes.points().is_empty(), "no point without a folder");
    }

    #[tokio::test]
    async fn the_history_and_the_points_survive_a_restart() {
        let dir = folder("restart");
        std::fs::write(dir.join("automations.json"), "[]").unwrap();
        {
            let changes = Changes::open(Some(opts(&dir)));
            let begun = changes.begin(Origin::Assistant, Some("Moli")).await;
            changes.record(
                &begun,
                label("lampe"),
                Json::Null,
                serde_json::json!({"name": "A"}),
            );
            let undo = within(
                Context {
                    undoes: vec![1],
                    ..Context::default()
                },
                changes.begin(Origin::Ui, None),
            )
            .await;
            changes.record(
                &undo,
                label("lampe"),
                serde_json::json!({"name": "A"}),
                Json::Null,
            );
        }
        let changes = Changes::open(Some(opts(&dir)));
        let list = changes.list(10, None);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].undoes, vec![1]);
        assert_eq!(changes.undone(), BTreeSet::from([1]));
        assert_eq!(changes.points().len(), 1);
        let begun = changes.begin(Origin::Ui, None).await;
        let next = changes
            .record(
                &begun,
                label("b"),
                Json::Null,
                serde_json::json!({"name": "B"}),
            )
            .unwrap();
        assert_eq!(next.id, 3, "numbers go on after a restart");
    }

    #[test]
    fn a_reason_is_one_bounded_line() {
        let long = format!("a\nb\t{}", "x".repeat(1000));
        let line = bounded(&long, MAX_REASON);
        assert!(line.starts_with("a b "));
        assert_eq!(line.chars().count(), MAX_REASON);
    }
}
