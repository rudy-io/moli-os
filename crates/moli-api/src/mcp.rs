//! MCP server: the home, as tools any agent can call.
//!
//! Outputs are compact JSON meant to be read by a model: labels resolved,
//! current values inlined, units attached, writability explicit.

use std::collections::HashSet;
use std::sync::Arc;

use moli_core::{DeviceId, Origin, PointId, Value};
use moli_history::History;
use moli_pantry::{
    AgentReceipt, BasketStatus, Deviation, Offer, Pantry, PantryError, Product, Purchase, Reading,
};
use moli_runtime::guard::same_room;
use moli_runtime::{CommandError, DeviceView, Hub, LabelPatch};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Extensions};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use moli_runtime::changes as changes_rt;

use crate::caller::Caller;
use crate::changes::{Taker, Undo};

/// What a tool may do, from the least to the most: the scopes an agent is
/// given (`docs/superpowers/specs/2026-12-11-connecteur-distant-design.md`
/// § 4.5). They nest: `Control` includes `Read`, `Configure` both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// Reads only: nothing in the house changes.
    Read,
    /// Orders to devices and everyday gestures, under the guard.
    Control,
    /// Names, rooms, drafts: what the house is, never what protects it.
    Configure,
    /// What only a person, or a key created on the machine, may do: never
    /// given to an agent from outside.
    HomeOnly,
}

/// Every tool and its scope. A tool missing here fails a test: a new tool
/// is placed on purpose, never by default.
const SCOPES: [(&str, Scope); 41] = [
    ("system_status", Scope::Read),
    ("list_devices", Scope::Read),
    ("get_device", Scope::Read),
    ("camera_snapshot", Scope::Read),
    ("get_journal", Scope::Read),
    ("history", Scope::Read),
    ("energy", Scope::Read),
    ("list_automations", Scope::Read),
    ("get_automation", Scope::Read),
    ("test_automation", Scope::Read),
    ("history_sql", Scope::Read),
    ("list_changes", Scope::Read),
    ("list_rooms", Scope::Read),
    ("list_ambiances", Scope::Read),
    ("list_people", Scope::Read),
    ("list_cards", Scope::Read),
    ("list_calendar_events", Scope::Read),
    ("list_catalogue", Scope::Read),
    ("check_profile", Scope::Read),
    ("pantry_overview", Scope::Read),
    ("pantry_purchases", Scope::Read),
    ("send_command", Scope::Control),
    ("apply_ambiance", Scope::Control),
    ("pantry_add_item", Scope::Control),
    ("pantry_remove_item", Scope::Control),
    ("pantry_record_prices", Scope::Control),
    ("pantry_propose_basket", Scope::Control),
    ("pantry_choose_option", Scope::Control),
    ("pantry_set_basket_status", Scope::Control),
    ("pantry_record_purchases", Scope::Control),
    ("set_label", Scope::Configure),
    ("undo_change", Scope::Configure),
    ("undo_session", Scope::Configure),
    ("rename_room", Scope::Configure),
    ("save_card", Scope::Configure),
    ("delete_card", Scope::Configure),
    ("propose_calendar_event", Scope::Configure),
    ("save_automation_draft", Scope::Configure),
    ("pantry_save_product", Scope::Configure),
    ("approve_automation", Scope::HomeOnly),
    ("decide_request", Scope::HomeOnly),
];

/// The scope of a tool, `None` for a name that is no tool.
#[must_use]
pub fn scope_of(tool: &str) -> Option<Scope> {
    SCOPES.iter().find(|(name, _)| *name == tool).map(|t| t.1)
}

/// The pantry's tools (« Le Cellier »): absent from a house without
/// `[pantry]`.
const PANTRY: [&str; 10] = [
    "pantry_overview",
    "pantry_add_item",
    "pantry_remove_item",
    "pantry_save_product",
    "pantry_record_prices",
    "pantry_propose_basket",
    "pantry_choose_option",
    "pantry_set_basket_status",
    "pantry_purchases",
    "pantry_record_purchases",
];

/// Which MCP route: every tool, the reads only, or a remote connector's
/// grant (`/connector/mcp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Full,
    ReadOnly,
    /// The tools of `scope` and below, never a person's (`HomeOnly`), and
    /// the cameras and the raw history only when the house opened them.
    Connector {
        scope: Scope,
        cameras: bool,
        history_sql: bool,
    },
}

/// Every tool's name, for checking `[mcp] disabled_tools` at startup: a
/// misspelt name would switch nothing off.
#[must_use]
pub fn tool_names() -> Vec<String> {
    MoliMcp::tool_router()
        .list_all()
        .into_iter()
        .map(|t| t.name.into_owned())
        .collect()
}

pub(crate) fn service(
    hub: &Hub,
    options: &crate::Options,
    people: &Arc<crate::people::People>,
    family: &Arc<crate::family::Family>,
    route: Route,
) -> StreamableHttpService<MoliMcp, LocalSessionManager> {
    // Switched off = hidden from tools/list and refused by tools/call.
    let mut tools = MoliMcp::tool_router();
    for name in &options.mcp_disabled_tools {
        tools.disable_route(name.clone());
    }
    match route {
        Route::Full => {}
        Route::ReadOnly => {
            for (name, scope) in SCOPES {
                if scope != Scope::Read {
                    tools.disable_route(name);
                }
            }
        }
        Route::Connector {
            scope: granted,
            cameras,
            history_sql,
        } => {
            for (name, scope) in SCOPES {
                if scope > granted || scope == Scope::HomeOnly {
                    tools.disable_route(name);
                }
            }
            if !cameras {
                tools.disable_route("camera_snapshot");
            }
            if !history_sql {
                tools.disable_route("history_sql");
            }
            // A dry run reads any point for real, a draft's too: where the
            // people are would leave through it.
            tools.disable_route("test_automation");
        }
    }
    if options.pantry.is_none() {
        for name in PANTRY {
            tools.disable_route(name);
        }
    }
    let hub = hub.clone();
    let people = people.clone();
    let family = family.clone();
    let calendars = options.calendars.clone();
    let history = options.history.clone();
    let bench = options.bench_path.clone();
    let home = options.home_path.clone();
    let energy = options.energy.clone();
    let automations = options.automations.clone();
    let pantry = options.pantry.clone();
    let demo = options.demo;
    let admin_openings = options.mcp_admin_openings;
    let connector = matches!(route, Route::Connector { .. });
    // Host validation is done once, for every surface, by `guard`.
    let config = StreamableHttpServerConfig::default()
        .disable_allowed_hosts()
        .with_legacy_session_mode(false)
        .with_json_response(true);
    StreamableHttpService::new(
        move || {
            Ok(MoliMcp {
                hub: hub.clone(),
                people: people.clone(),
                family: family.clone(),
                calendars: calendars.clone(),
                history: history.clone(),
                bench: bench.clone(),
                home: home.clone(),
                energy: energy.clone(),
                automations: automations.clone(),
                pantry: pantry.clone(),
                demo,
                admin_openings,
                connector,
                tools: tools.clone(),
            })
        },
        Arc::new(LocalSessionManager::default()),
        config,
    )
}

#[derive(Clone, Debug)]
pub(crate) struct MoliMcp {
    hub: Hub,
    /// The house's people: names and roles only ever leave through MCP.
    people: Arc<crate::people::People>,
    /// The family book: its events, and those agents propose.
    family: Arc<crate::family::Family>,
    /// The house's `calendar` drivers (`list_calendar_events`).
    calendars: Vec<(moli_core::InstanceId, Arc<moli_calendar::Calendar>)>,
    history: Option<History>,
    bench: Option<std::path::PathBuf>,
    /// `home.json`: the house's own cards (`list_cards`, `save_card`).
    home: Option<std::path::PathBuf>,
    energy: Option<moli_energy::Energy>,
    automations: Option<moli_automation::Automations>,
    pantry: Option<moli_pantry::Pantry>,
    /// A demo house: what would stay for the next visitors (names, drafts)
    /// is not for anyone to write.
    demo: bool,
    /// `[mcp.admin] openings`: an admin key may approve opening a lock, a
    /// garage door or a gate.
    admin_openings: bool,
    /// A remote connector's route: where the people are (their whereabouts
    /// devices) does not leave the house.
    connector: bool,
    /// The tools this route offers (some switched off, see `service`).
    tools: ToolRouter<MoliMcp>,
}

/// Who acts through a remote connector, as the box names them (set by
/// connector_http.rs on the request, never what the agent declares).
#[derive(Clone, Debug)]
pub(crate) struct ConnectorActor(pub(crate) String);

/// `Who::name`, unless a remote connector acts: then the box's name for it.
fn who_of(request: &Extensions, who: &Who) -> String {
    actor_of(request, None).unwrap_or_else(|| who.name())
}

/// The actor to journal: the connector's, else the one the agent declares.
fn actor_of(request: &Extensions, declared: Option<String>) -> Option<String> {
    request
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<ConnectorActor>())
        .map_or(declared, |a| Some(a.0.clone()))
}

/// Points that say where something is, on any device (a car, a tracker),
/// or who a camera recognised (`face`): the connector never reads them (as
/// the house's assistant, house.rs).
const PRIVATE_KEYS: [&str; 5] = ["latitude", "longitude", "accuracy", "wifi", "face"];

/// Whether `id` (a device, or a point `<device>/<key>`) belongs to one of
/// `instances`, or is a private point.
fn hidden_in(instances: &HashSet<String>, id: &str) -> bool {
    let instance = id.split(':').next().unwrap_or(id);
    instances.contains(instance)
        || id
            .rsplit_once('/')
            .is_some_and(|(_, key)| PRIVATE_KEYS.contains(&key))
}

impl MoliMcp {
    /// On the connector's route, the instances whose devices say where the
    /// people are (their phones, their whereabouts, who is home: as for a
    /// guest, people.rs); nothing elsewhere.
    fn whereabouts(&self) -> Option<HashSet<String>> {
        if !self.connector {
            return None;
        }
        let mut instances: HashSet<String> = self
            .hub
            .snapshot()
            .drivers
            .iter()
            .filter(|d| crate::people::WHEREABOUTS.contains(&d.kind))
            .map(|d| d.instance.as_str().to_owned())
            .collect();
        instances.insert(crate::whereabouts::INSTANCE.to_owned());
        Some(instances)
    }

    /// The devices this agent sees (on the connector's route, not the
    /// people's whereabouts).
    fn visible_devices(&self) -> Vec<DeviceView> {
        let hide = self.whereabouts();
        self.hub
            .snapshot()
            .devices
            .into_iter()
            .filter(|v| {
                !hide
                    .as_ref()
                    .is_some_and(|h| hidden_in(h, v.device.id.as_str()))
            })
            .collect()
    }

    /// The cards' items this agent does not see (on the connector's route:
    /// the people's whereabouts, private points) are gone, never named; a
    /// `state` it does not see is dropped from its item.
    fn drop_unseen_items(&self, layout: &mut Json) {
        if !self.connector {
            return;
        }
        let Some(cards) = layout.get_mut("cards").and_then(Json::as_array_mut) else {
            return;
        };
        for card in cards {
            let Some(rows) = card.get_mut("rows").and_then(Json::as_array_mut) else {
                continue;
            };
            for row in rows {
                let Some(items) = row.as_array_mut() else {
                    continue;
                };
                items.retain(|item| {
                    !["point", "device", "camera"].iter().any(|k| {
                        item.get(*k)
                            .and_then(Json::as_str)
                            .is_some_and(|r| self.hidden(r))
                    })
                });
                for item in items.iter_mut() {
                    let unseen = item
                        .get("state")
                        .and_then(Json::as_str)
                        .is_some_and(|r| self.hidden(r));
                    if unseen && let Some(item) = item.as_object_mut() {
                        item.remove("state");
                    }
                }
            }
        }
    }

    /// `home.json` as it is (`{}` without a file yet); a refusal when the
    /// house has none or it cannot be read.
    async fn read_home(&self) -> Result<Json, CallToolResult> {
        let Some(path) = &self.home else {
            return Err(fail("this house has no home.json"));
        };
        match tokio::fs::read(path).await {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| fail(&format!("home.json is not valid JSON: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
            Err(e) => Err(fail(&format!("home.json: {e}"))),
        }
    }

    /// The journal's « who »: the agent, and why when it said so.
    fn described(actor: Option<&str>, reason: Option<&str>) -> String {
        let actor = actor
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .unwrap_or("agent");
        match reason.map(str::trim).filter(|r| !r.is_empty()) {
            Some(reason) => format!("{actor} ({reason})"),
            None => actor.to_owned(),
        }
    }

    /// A device or a point the connector does not see.
    fn hidden(&self, id: &str) -> bool {
        self.whereabouts()
            .is_some_and(|instances| hidden_in(&instances, id))
    }
}

/// A device's view without its private points (the connector's).
fn without_private(mut view: Json) -> Json {
    if let Some(points) = view["device"]["points"].as_array_mut() {
        points.retain(|p| !p["key"].as_str().is_some_and(|k| PRIVATE_KEYS.contains(&k)));
    }
    if let Some(points) = view["points"].as_array_mut() {
        points.retain(|p| !p["key"].as_str().is_some_and(|k| PRIVATE_KEYS.contains(&k)));
    }
    if let Some(state) = view["state"].as_object_mut() {
        state.retain(|k, _| !PRIVATE_KEYS.contains(&k.as_str()));
    }
    view
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct AutomationIdArgs {
    /// Automation id (from list_automations).
    id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ApproveArgs {
    /// Automation id (from list_automations or save_automation_draft).
    id: String,
    /// The version you checked and approve: `fingerprint` from
    /// get_automation or save_automation_draft. Required.
    fingerprint: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct DecideArgs {
    /// The held request's id (`request` in send_command's answer).
    id: u64,
    /// True: the order runs now. False: it is dropped.
    approve: bool,
}

/// Without an admin key: what to do instead.
const NEEDS_ADMIN: &str = "Refused: this needs a person in the Moli OS dashboard, or an admin key (Authorization: Bearer <key> on /mcp, created with `moli-os admin-key new <name>` on the machine).";

/// The caller `identify` established for this HTTP request.
fn caller_of(request: &Extensions) -> Option<&Caller> {
    request
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Caller>())
}

/// The admin key's name, when the request carries one (never on a demo).
fn admin_of(request: &Extensions) -> Option<String> {
    caller_of(request).and_then(|c| c.admin_agent.clone())
}

/// The agent's client, for the history's sessions: its MCP session when the
/// transport keeps one, else the connection it calls from.
fn client_of(request: &Extensions) -> Option<String> {
    let parts = request.get::<axum::http::request::Parts>()?;
    parts
        .headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| format!("mcp:{s}"))
        .or_else(|| parts.extensions.get::<Caller>().map(|c| c.key.clone()))
}

/// An agent on MCP taking back, as the history names it.
fn taker(request: &Extensions, actor: Option<String>, reason: Option<String>) -> Taker {
    Taker {
        origin: Origin::Mcp,
        actor,
        client: client_of(request),
        reason,
    }
}

/// What the history of changes keeps of an MCP write.
fn context_of(
    request: &Extensions,
    actor: Option<&String>,
    reason: Option<String>,
) -> changes_rt::Context {
    changes_rt::Context {
        reason,
        client: client_of(request),
        actor: actor.cloned(),
        origin: Some(Origin::Mcp),
        ..changes_rt::Context::default()
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct DraftArgs {
    /// The automation, as get_automation returns it: `{ "name", "mode"
    /// (restart|single|queued), "graph": { "nodes": [...], "edges": [...] } }`.
    /// Give an `id` to rework an existing one. Node `type`s: when_state
    /// (point, to, from, for_s), when_threshold (point, above, below, for_s),
    /// at_time (at "HH:MM", days 1=Monday..7), at_sun (event rise|set,
    /// offset_min, days), every (minutes), on_start, manual, if (rules, all →
    /// ports yes/no; rules: {kind: state, point, op eq|ne|gt|ge|lt|le, value}
    /// | {kind: time, after, before, days} | {kind: sun, is day|night}), set
    /// (point, value), toggle (point), wait (seconds), wait_for (rule,
    /// timeout_s → ports ok/timeout), notify (title, message, channels
    /// maison|telegram), write (prompt). Edges: {from, port (out by default),
    /// to}. A `value` (set, state rule) may be read from another point when
    /// the step runs instead of a constant: {"from": "<device>/<key>", "add":
    /// -0.5} (add optional, numbers only), e.g. a household setting such as a
    /// target temperature, tuned without editing the automation.
    #[schemars(with = "serde_json::Value")]
    automation: Json,
    /// Who is acting (your agent name), kept in the history of changes.
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence the household will read in « what the assistants
    /// did ».
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct EnergyArgs {
    /// Omit for the headline figures (live power, today, yesterday, this
    /// month and its projection, last month, per meter, unexplained part).
    /// `hour`, `day` or `month` for a series instead.
    #[serde(default)]
    step: Option<String>,
    /// Series length, current bucket included (default 24 hours, 30 days
    /// or 12 months).
    #[serde(default)]
    count: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct HistoryArgs {
    /// Point id: `<device_id>/<key>`.
    point: String,
    /// How far back, in hours (default 24).
    #[serde(default)]
    hours: Option<f64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SqlArgs {
    /// One read-only SQL statement (SQLite) over the view
    /// `history(point TEXT, ts INTEGER /* ms since epoch */, kind TEXT /* b i f t z */, num REAL, txt TEXT)`.
    /// Example: `SELECT COUNT(*) FROM history WHERE point LIKE '%/contact' AND num = 0 AND ts > strftime('%s','now','-7 days') * 1000`
    sql: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ListDevicesArgs {
    /// Only devices in this room (case and accents ignored).
    #[serde(default)]
    room: Option<String>,
    /// Only devices whose name, model or id contains this text (case-insensitive).
    #[serde(default)]
    search: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct DeviceArgs {
    /// Device id, e.g. `z2m:0x00124b0000000001`.
    // `device_id`, not `device`: some MCP gateways keep a `device` argument
    // for themselves and drop it (#161). The old name still reads.
    #[serde(alias = "device")]
    device_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct CommandArgs {
    /// Point id: `<device_id>/<key>`, e.g. `z2m:0x00124b0000000003/state`.
    point: String,
    /// New value: boolean for on/off points, number for numeric, string for enums.
    value: Json,
    /// Who is acting (your agent name). Recorded in the journal.
    #[serde(default)]
    actor: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct LabelArgs {
    /// Device id.
    #[serde(alias = "device")]
    device_id: String,
    /// Human name. Empty string clears it.
    #[serde(default)]
    name: Option<String>,
    /// Room. Empty string clears it.
    #[serde(default)]
    room: Option<String>,
    /// Who is acting (your agent name).
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence the household will read in « what the assistants
    /// did » (e.g. the user's request you are carrying out).
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ListChangesArgs {
    /// Maximum number of changes, most recent first (default 30).
    #[serde(default)]
    limit: Option<usize>,
    /// Only the changes of this session (as list_changes gives it).
    #[serde(default)]
    session: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct UndoChangeArgs {
    /// The change's id (from list_changes).
    id: u64,
    /// Who is acting (your agent name).
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence.
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct UndoSessionArgs {
    /// The session's id (from list_changes).
    session: String,
    /// Who is acting (your agent name).
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence.
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct JournalArgs {
    /// Maximum number of entries, most recent first (default 20).
    #[serde(default)]
    limit: Option<usize>,
}

/// Who acts, for every tool that writes in the pantry.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
struct Who {
    /// Who is acting (your agent name). Recorded with what you write.
    #[serde(default)]
    actor: Option<String>,
    /// The household member you act for (a first name), if there is one.
    #[serde(default)]
    on_behalf_of: Option<String>,
}

impl Who {
    /// `"{actor} (de la part de {on_behalf_of})"`, or the actor alone.
    fn name(&self) -> String {
        let actor = self
            .actor
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .unwrap_or("agent");
        match self.on_behalf_of.as_deref().map(str::trim) {
            Some(person) if !person.is_empty() => format!("{actor} (de la part de {person})"),
            _ => actor.to_owned(),
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct AddItemArgs {
    /// The need, in the household's words (e.g. "couches taille 4").
    text: String,
    /// Product id (from pantry_overview) when the need is a known product.
    #[serde(default)]
    product: Option<String>,
    /// Quantity (default 1). Asking again for an open need adds to it.
    #[serde(default)]
    qty: Option<f64>,
    #[serde(flatten)]
    who: Who,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct RemoveItemArgs {
    /// Item id (from pantry_overview).
    id: i64,
    #[serde(flatten)]
    who: Who,
}

/// A product as one chain sells it. Always saved as `pending`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct OfferArg {
    /// Chain id, one of the house's chains (`pantry_overview`).
    provider: String,
    /// The chain's own reference for the product.
    reference: String,
    /// The label on the chain's page.
    #[serde(default)]
    label: String,
    #[serde(default)]
    ean: Option<String>,
    /// Quantity in the pack, to compare unit prices.
    #[serde(default)]
    unit_qty: Option<f64>,
    #[serde(default)]
    unit: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SaveProductArgs {
    product: Product,
    /// The chains' sheets for this product (you cannot confirm them).
    #[serde(default)]
    offers: Vec<OfferArg>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ReadingArg {
    /// Offer (sheet) id, from pantry_overview or pantry_save_product.
    offer: i64,
    /// The store set for the chain (see `providers` in pantry_overview): read
    /// the price in that store, not in another.
    store: String,
    /// Price in cents.
    price_cents: i64,
    /// Unit price (per kg, per litre, per piece...) in cents.
    #[serde(default)]
    unit_price_cents: Option<i64>,
    /// Promotion label, when the price is a special offer.
    #[serde(default)]
    promo: Option<String>,
    /// False when the store has no stock: the product has no price there.
    available: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct RecordPricesArgs {
    readings: Vec<ReadingArg>,
    #[serde(flatten)]
    who: Who,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ProposeArgs {
    /// Ways the basket departs from the list as written (promo pack,
    /// substitute...). The household accepts or refuses each one.
    #[serde(default)]
    deviations: Vec<Deviation>,
    #[serde(flatten)]
    who: Who,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ChooseArgs {
    /// Basket id.
    basket: i64,
    /// Key of the option: a store id, or `split`.
    option: String,
    /// Indexes of the accepted deviations (default none).
    #[serde(default)]
    accepted: Vec<usize>,
    #[serde(flatten)]
    who: Who,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct BasketStatusArgs {
    /// Basket id.
    basket: i64,
    /// `filled` (the carts are filled), `ordered` (the human ordered) or
    /// `dropped`.
    status: String,
    #[serde(flatten)]
    who: Who,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct PurchasesArgs {
    /// The basket they belong to (required to confirm).
    #[serde(default)]
    basket: Option<i64>,
    lines: Vec<Purchase>,
    /// False (default): record the lines. True: at the pick-up, replace the
    /// basket's drive lines (provisional or confirmed) by these corrected ones.
    #[serde(default)]
    confirm: bool,
    /// A till receipt you read yourself: it is recorded as validated (no
    /// photo) and the lines are attached to it. The lines must then be
    /// source `ticket`. Not with `confirm`.
    #[serde(default)]
    receipt: Option<AgentReceipt>,
    #[serde(flatten)]
    who: Who,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct PeriodArgs {
    /// Start of the period, in ms (default: 30 days ago).
    #[serde(default)]
    from: Option<u64>,
    /// End of the period, in ms (default: now + 1 day).
    #[serde(default)]
    to: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct AmbianceArgs {
    /// The lights, by device id (a group stands for its members)...
    #[serde(default)]
    lights: Option<Vec<String>>,
    /// ...or a room: every light in it (case and accents ignored). Not both.
    #[serde(default)]
    room: Option<String>,
    /// An ambiance id (list_ambiances)...
    #[serde(default)]
    ambiance: Option<String>,
    /// ...or one colour, `#rrggbb`, for every colour lamp...
    #[serde(default)]
    color: Option<String>,
    /// ...or one white, in kelvins (1500 to 10000), for every lamp that has whites.
    #[serde(default)]
    white: Option<u32>,
    /// Who is acting (your agent name). Recorded in the journal.
    #[serde(default)]
    actor: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct RenameRoomArgs {
    /// The room as it is named now (case and accents ignored).
    from: String,
    /// Its new name.
    to: String,
    /// Who is acting (your agent name). Recorded in the journal.
    #[serde(default)]
    actor: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SaveCardArgs {
    /// The card, as list_cards shows them: `{ "id": "garage" (lowercase
    /// letters, digits, dashes), "title"?, "icon"?, "rows": [[item, ...],
    /// ...] }`; an item is `{ "device": "<id>" }` (drawn as the dashboard
    /// draws it: a light, a cover...), `{ "point": "<device>/<key>",
    /// "state"?: "<device>/<key>" (the contact that says whether what an
    /// impulse moves is open) }` or `{ "camera": "<id>" }`, each with an
    /// optional short `name` and `icon`. An existing `id` replaces that card.
    #[schemars(with = "serde_json::Value")]
    card: Json,
    /// Who is acting (your agent name). Recorded in the journal.
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence the household will read.
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct CardIdArgs {
    /// The card's `id` (from list_cards).
    id: String,
    /// Who is acting (your agent name). Recorded in the journal.
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence the household will read.
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct CalendarArgs {
    /// First day, `YYYY-MM-DD` (default: today).
    #[serde(default)]
    from: Option<String>,
    /// How many days (default 31, 62 at most).
    #[serde(default)]
    days: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ProposeEventArgs {
    /// The event's name, 80 characters at most.
    name: String,
    /// Its day, or its first one: `YYYY-MM-DD`.
    day: String,
    /// Its last day (included) when it lasts several, a year at most. It is
    /// then all day long: no `start` nor `end`.
    #[serde(default)]
    last: Option<String>,
    /// `HH:MM`, the house's time; none: all day long.
    #[serde(default)]
    start: Option<String>,
    /// `HH:MM`, after `start`.
    #[serde(default)]
    end: Option<String>,
    /// 160 characters at most.
    #[serde(default)]
    location: Option<String>,
    /// 160 characters at most.
    #[serde(default)]
    note: Option<String>,
    /// Whom it is for, as the calendar names them; none: the family.
    #[serde(default)]
    people: Vec<String>,
    /// A quiet day for the house: no wake-up, announcements later.
    #[serde(default)]
    quiet: bool,
    /// Who is acting (your agent name). Recorded in the journal.
    #[serde(default)]
    actor: Option<String>,
    /// Why, in one sentence the household will read (200 characters at most).
    #[serde(default)]
    reason: Option<String>,
}

/// The longest `reason` a request carries to the house.
const MAX_REASON: usize = 200;

/// The longest profile `check_profile` reads (the catalogue's are a few KiB).
const MAX_PROFILE: usize = 64 * 1024;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ProfileArgs {
    /// The whole `profile.toml`, as text (see docs/components/profils.md).
    profile: String,
}

#[tool_router]
impl MoliMcp {
    #[tool(
        annotations(read_only_hint = true),
        description = "Health of the system: uptime, memory, devices, points and driver statuses."
    )]
    async fn system_status(&self) -> Result<CallToolResult, McpError> {
        let snapshot = self.hub.snapshot();
        let bench = crate::rest::read_bench(self.bench.as_deref()).await;
        ok(&json!({
            "stats": self.hub.stats(),
            "drivers": snapshot.drivers,
            // So an agent knows beforehand where and when it needs a human.
            "guard": snapshot.guard,
            "pending_approvals": snapshot.approvals,
            // How far Moli OS covers the Home Assistant it runs beside.
            "comparison_with_home_assistant": bench.map(|b| json!({
                "coverage": b["coverage"],
                "ha_memory_bytes": b["ha"]["memory_bytes"],
                "moli_memory_bytes": b["moli"]["memory_bytes"],
                "measured_at": b["generated"],
            })),
        }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "List devices with their label, room, availability and every point's current value, unit and writability."
    )]
    async fn list_devices(
        &self,
        Parameters(args): Parameters<ListDevicesArgs>,
    ) -> Result<CallToolResult, McpError> {
        let room = args.room;
        let search = args.search.map(|s| s.to_lowercase());
        let hide = self.whereabouts();
        let devices: Vec<Json> = self
            .hub
            .snapshot()
            .devices
            .iter()
            .filter(|d| {
                !hide
                    .as_ref()
                    .is_some_and(|h| hidden_in(h, d.device.id.as_str()))
            })
            .filter(|d| {
                room.as_ref()
                    .is_none_or(|r| room_of(d).is_some_and(|dr| same_room(dr, r)))
            })
            .filter(|d| {
                search.as_ref().is_none_or(|s| {
                    [
                        Some(d.device.id.as_str()),
                        Some(&*d.device.native_name),
                        d.label.name.as_deref(),
                        d.device.model.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|field| field.to_lowercase().contains(s))
                })
            })
            .map(compact)
            .map(|d| {
                if hide.is_some() {
                    without_private(d)
                } else {
                    d
                }
            })
            .collect();
        ok(&json!({ "count": devices.len(), "devices": devices }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Full detail of one device: its points with kind, allowed values or range, unit, access, and current value."
    )]
    async fn get_device(
        &self,
        Parameters(args): Parameters<DeviceArgs>,
    ) -> Result<CallToolResult, McpError> {
        if self.hidden(&args.device_id) {
            return Ok(fail("unknown device"));
        }
        match self.hub.device(&DeviceId::from(args.device_id)) {
            Some(view) => {
                let view = serde_json::to_value(view).unwrap_or_default();
                ok(&if self.connector {
                    without_private(view)
                } else {
                    view
                })
            }
            None => Ok(fail("unknown device")),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "A fresh image from a camera (devices listed with `camera: true`). Cameras in protected rooms are refused: only a human in the dashboard may look into those rooms."
    )]
    async fn camera_snapshot(
        &self,
        Parameters(args): Parameters<DeviceArgs>,
    ) -> Result<CallToolResult, McpError> {
        let id = DeviceId::from(args.device_id);
        // An unknown id has no room: say it is unknown, not « protected »
        // (with `protect_unassigned`, a device without a room is).
        if self.hub.describe(&id).is_none() {
            return Ok(fail("unknown device"));
        }
        if let Some(room) = self.hub.protected_room(&id) {
            return Ok(fail(&format!(
                "protected room « {room} »: images are for humans in the dashboard only"
            )));
        }
        match self.hub.camera_image(&id).await {
            Ok(image) => Ok(CallToolResult::success(vec![ContentBlock::image(
                base64(&image.bytes),
                image.content_type,
            )])),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = true
        ),
        description = "Write a value to a writable point. The order is validated against the point's spec, sent to the device and journaled. The device confirms by reporting its new state."
    )]
    async fn send_command(
        &self,
        Parameters(args): Parameters<CommandArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.hidden(&args.point) {
            return Ok(fail("unknown point"));
        }
        let point = PointId::from(args.point);
        let value = Value::from_json(&args.value);
        // Who asks, as `identify` established it for this HTTP request (not
        // the `actor` the agent declares): a held order is theirs.
        let asker = caller_of(&request).map(Caller::asker);
        if asker.is_none() {
            // `identify` runs before `/mcp`: never seen unless a change of
            // route or of rmcp drops it. The held order would then be counted
            // with the house's own, and any agent's newer one replace it.
            // (Not the point: unchecked yet, it can be as long as the body.)
            tracing::warn!("MCP order without its caller");
        }
        match self
            .hub
            .command_from(
                &point,
                value,
                Origin::Mcp,
                actor_of(&request, args.actor),
                asker.as_deref(),
            )
            .await
        {
            Ok(()) => ok(&json!({ "ok": true, "point": point })),
            // Not an error: the order exists, a human decides. Say it plainly
            // so the agent relays it instead of retrying.
            Err(CommandError::NeedsApproval { id, reason }) => ok(&json!({
                "ok": false,
                "status": "awaiting_human_approval",
                "request": id,
                "reason": reason,
                "message": "Not executed. A human must approve this request from the Moli OS dashboard (it expires in 10 minutes). Do not retry; tell the user.",
            })),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Set the human name and/or room of a device. Labels never change identities. The change is kept in the house's history (list_changes) and can be undone (undo_change); give a `reason`."
    )]
    async fn set_label(
        &self,
        Parameters(args): Parameters<LabelArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        if self.hidden(&args.device_id) {
            return Ok(fail("unknown device"));
        }
        let device = DeviceId::from(args.device_id);
        let patch = LabelPatch {
            name: args.name,
            room: args.room,
        };
        let actor = actor_of(&request, args.actor);
        let context = context_of(&request, actor.as_ref(), args.reason);
        let write = self.hub.set_label(&device, patch, Origin::Mcp, actor);
        match changes_rt::within(context, write).await {
            Ok(label) => ok(&json!({ "ok": true, "device": device, "label": label })),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The rooms of the house (a device's room: its label's, else the one its system gives), each with its devices, whether the room is protected (every order an agent gives there waits for a person) or keeps quiet hours of its own. Each device says `protected` when an agent's orders to it wait for a person whatever its room says (another room of its own, a group member, a protected device). Devices in no room are listed apart."
    )]
    async fn list_rooms(&self) -> Result<CallToolResult, McpError> {
        let snapshot = self.hub.snapshot();
        let guard = &snapshot.guard;
        let mut rooms: Vec<(String, Vec<Json>)> = Vec::new();
        let mut unassigned = Vec::new();
        let hide = self.whereabouts();
        for view in snapshot.devices.iter().filter(|v| {
            !hide
                .as_ref()
                .is_some_and(|h| hidden_in(h, v.device.id.as_str()))
        }) {
            // What the guard does with an agent's order to it: its every room
            // counts (label, native, a group's members), and protected devices.
            let id = &view.device.id;
            let held =
                self.hub.protected_room(id).is_some() || self.hub.protected_device(id).is_some();
            let device = json!({
                "id": id,
                "name": view.label.name.as_deref().unwrap_or(&view.device.native_name),
                "protected": held,
            });
            let Some(room) = room_of(view) else {
                unassigned.push(device);
                continue;
            };
            match rooms.iter_mut().find(|(name, _)| same_room(name, room)) {
                Some((_, devices)) => devices.push(device),
                None => rooms.push((room.to_owned(), vec![device])),
            }
        }
        rooms.sort_by_key(|(name, _)| name.to_lowercase());
        let quiet: &[String] = guard.quiet_hours.as_ref().map_or(&[], |q| &q.rooms);
        let rooms: Vec<Json> = rooms
            .into_iter()
            .map(|(name, devices)| {
                let held = devices.iter().any(|d| d["protected"] == json!(true));
                json!({
                    "protected": guard.protected_rooms.iter().any(|p| same_room(p, &name)),
                    "some_devices_protected": held,
                    "quiet_hours": quiet.iter().any(|q| same_room(q, &name)),
                    "name": name,
                    "devices": devices,
                })
            })
            .collect();
        ok(&json!({
            "rooms": rooms,
            "unassigned": unassigned,
            "unassigned_protected": guard.protect_unassigned,
        }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The ambiances apply_ambiance knows: id, name in the house's language, colours, white and brightness."
    )]
    async fn list_ambiances(&self) -> Result<CallToolResult, McpError> {
        ok(&json!({ "ambiances": moli_ambiance::AMBIANCES }))
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Put lights in a look in one gesture: an ambiance (list_ambiances), one colour or one white, for some lights or for every light of a room. Each order goes through the guard: in a protected room or in quiet hours the lamp waits for a person (`held`); a plain switch is skipped. Do not retry held lamps; tell the user."
    )]
    async fn apply_ambiance(
        &self,
        Parameters(args): Parameters<AmbianceArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let look =
            match crate::rest::look(args.ambiance.as_deref(), args.color.as_deref(), args.white) {
                Ok(look) => look,
                Err((_, message)) => return Ok(fail(message)),
            };
        let lights: Vec<DeviceId> = match (args.lights, args.room) {
            (Some(lights), None) => lights.into_iter().map(DeviceId::from).collect(),
            (None, Some(room)) => self
                .hub
                .snapshot()
                .devices
                .iter()
                .filter(|v| room_of(v).is_some_and(|r| same_room(r, &room)))
                // The lights only: a room's sockets and sensors are no lamps.
                .filter(|v| moli_ambiance::Lamp::of(v).is_some())
                .map(|v| v.device.id.clone())
                .collect(),
            _ => return Ok(fail("give `lights` or `room`, not both")),
        };
        if lights.is_empty() {
            return Ok(fail(
                "no light in that room (list_rooms; a socket is no light)",
            ));
        }
        let max = crate::rest::MAX_AMBIANCE_LIGHTS;
        if lights.is_empty() || lights.len() > max {
            return Ok(fail(&format!("between 1 and {max} lights")));
        }
        let asker = caller_of(&request).map(Caller::asker);
        let report = moli_ambiance::apply(
            &self.hub,
            look,
            &lights,
            Origin::Mcp,
            actor_of(&request, args.actor),
            asker.as_deref(),
        )
        .await;
        let mut answer = serde_json::to_value(&report).unwrap_or_default();
        if !report.held.is_empty() {
            answer["status"] = json!("awaiting_human_approval");
            answer["message"] = json!(
                "Some lamps were not changed: a human must approve each held one from the Moli OS dashboard (it expires in 10 minutes). Do not retry; tell the user."
            );
        }
        ok(&answer)
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The history of configuration changes (device names and rooms, automations), most recent first: who (`actor`, `origin`), when (`ts`, ms), why (`reason`), what it was (`before`) and became (`after`), its `session` (an agent's writes close together) and whether it was undone (`undone_by`). Also the sessions and the restore points taken before each agent session's first write. Use it to answer « what did you change? » and before undo_change or undo_session."
    )]
    async fn list_changes(
        &self,
        Parameters(args): Parameters<ListChangesArgs>,
    ) -> Result<CallToolResult, McpError> {
        ok(&crate::changes::listing(
            &self.hub,
            args.limit.unwrap_or(30),
            args.session.as_deref(),
        ))
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Rename a room: every device in it gets the new room, as set_label would do one by one. A device in a protected room (or in quiet hours of its own, or in no room when such devices are protected) is not moved: an agent never takes a device out of the guard; those are listed in `refused`."
    )]
    async fn rename_room(
        &self,
        Parameters(args): Parameters<RenameRoomArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let actor = actor_of(&request, args.actor.clone());
        let hide = self.whereabouts();
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let to = args.to.trim();
        if to.is_empty() {
            return Ok(fail(
                "`to`: the new name (use set_label to take a device out of its room)",
            ));
        }
        let devices: Vec<DeviceId> = self
            .hub
            .snapshot()
            .devices
            .iter()
            .filter(|v| room_of(v).is_some_and(|r| same_room(r, &args.from)))
            .filter(|v| {
                !hide
                    .as_ref()
                    .is_some_and(|h| hidden_in(h, v.device.id.as_str()))
            })
            .map(|v| v.device.id.clone())
            .collect();
        if devices.is_empty() {
            return Ok(fail(&format!("no device in room {:?}", args.from)));
        }
        let mut moved = Vec::new();
        let mut refused = Vec::new();
        for device in devices {
            let patch = LabelPatch {
                name: None,
                room: Some(to.to_owned()),
            };
            let context = context_of(&request, actor.as_ref(), None);
            let write = self
                .hub
                .set_label(&device, patch, Origin::Mcp, actor.clone());
            match changes_rt::within(context, write).await {
                Ok(_) => moved.push(device),
                Err(e) => refused.push(json!({ "device": device, "reason": e.to_string() })),
            }
        }
        let answer = json!({ "room": to, "moved": moved, "refused": refused });
        if moved.is_empty() {
            // Nothing changed: never let an agent tell the user it is done.
            return Ok(fail(&format!(
                "nothing moved, a person must move these devices from the dashboard: {answer}"
            )));
        }
        ok(&answer)
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Undo one configuration change (its id from list_changes): what it changed goes back to what it was. Refused if someone changed it since, if it was already undone, or if a person made it (only a person takes back a person's change). Writes under the same guard as any change (a device's room in a protected room stays a person's). The undo is itself a change of the history."
    )]
    async fn undo_change(
        &self,
        Parameters(args): Parameters<UndoChangeArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let who = taker(&request, actor_of(&request, args.actor), args.reason);
        let undo = Undo {
            hub: &self.hub,
            autos: self.automations.as_ref(),
        };
        match undo.change(args.id, &who).await {
            Ok(report) => ok(&json!({ "ok": true, "undone": report.undone })),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Undo everything an agent session changed (its id from list_changes): each thing goes back to what it was before the session first touched it. What someone outside the session changed since is left as it is and listed in `skipped` with why. Same guard as any change."
    )]
    async fn undo_session(
        &self,
        Parameters(args): Parameters<UndoSessionArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let who = taker(&request, actor_of(&request, args.actor), args.reason);
        let undo = Undo {
            hub: &self.hub,
            autos: self.automations.as_ref(),
        };
        match undo.session(&args.session, &who).await {
            Ok(report) => {
                ok(&json!({ "ok": true, "undone": report.undone, "skipped": report.skipped }))
            }
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The Accueil's cards. `home`: the list of cards the Accueil shows, in its order (null: every card is shown). `core`: the dashboard's own cards (lights, energy...) and whether each is shown. `cards`: the house's own cards (home.json `cards`), as they are drawn, each saying whether it is `on_accueil` and, when an agent asked, `delete_asked`; an item the house no longer has is `missing`. `warnings`: what the dashboard leaves out of the file. `limits` and `icons`: what save_card accepts."
    )]
    async fn list_cards(&self) -> Result<CallToolResult, McpError> {
        let mut layout = match self.read_home().await {
            Ok(layout) => layout,
            Err(refused) => return Ok(refused),
        };
        self.drop_unseen_items(&mut layout);
        let list: Option<Vec<String>> = layout.get("home").and_then(Json::as_array).map(|l| {
            l.iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect()
        });
        let shown = |name: &str| list.as_ref().is_none_or(|l| l.iter().any(|n| n == name));
        let warnings = crate::home_layout::warnings(&layout);
        let mut served = layout.as_object().cloned().unwrap_or_default();
        crate::home_layout::cards(&mut served, &self.visible_devices(), false);
        let cards: Vec<Json> = served
            .get("cards")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|card| {
                let mut card = card.clone();
                let id = card["id"].as_str().unwrap_or_default().to_owned();
                card["on_accueil"] = json!(shown(&format!("custom:{id}")));
                card
            })
            .collect();
        let core: Vec<Json> = crate::home_layout::HOME_CARDS
            .iter()
            .map(|name| json!({ "name": name, "on_accueil": shown(name) }))
            .collect();
        ok(&json!({
            "home": list,
            "core": core,
            "cards": cards,
            "warnings": warnings,
            "limits": {
                "cards": crate::home_layout::MAX_CARDS,
                "rows": crate::home_layout::MAX_ROWS,
                "items_per_row": crate::home_layout::MAX_ITEMS,
                "text": crate::home_layout::MAX_TEXT,
            },
            "icons": crate::home_layout::icon_names(),
        }))
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Write one of the house's cards (home.json `cards`): a new one, or the one of the same `id` replaced (a pending delete request is gone). Refused, with every reason, when the card breaks the house's rules or names a device, point or camera the house does not have. What you write is NEVER on the Accueil: a new card is not, and a card replaced while on the Accueil leaves it. A person puts it there: tell them to ask Moli to show the card (« montre la carte … ») and to press « Ajouter à l'accueil »."
    )]
    async fn save_card(
        &self,
        Parameters(args): Parameters<SaveCardArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let Some(path) = self.home.clone() else {
            return Ok(fail("this house has no home.json: no card can be written"));
        };
        let mut card = args.card;
        // A delete request is a person's to clear (or a new card's to drop).
        if let Some(object) = card.as_object_mut() {
            object.remove("delete_asked");
        }
        // What this agent does not see is « not in the house », never named
        // otherwise (the connector: the people's whereabouts, private points).
        let mut errors: Vec<String> = crate::home_layout::item_refs(&card)
            .into_iter()
            .filter(|r| self.hidden(r))
            .map(|r| format!("« {r} » is not in the house"))
            .collect();
        if errors.is_empty() {
            errors = crate::home_layout::card_errors(&card, &self.visible_devices());
        }
        let card = crate::home_layout::known_fields(&card);
        if !errors.is_empty() {
            return Ok(fail(&format!(
                "card not written, fix: {}",
                errors.join(" ; ")
            )));
        }
        let id = card["id"].as_str().unwrap_or_default().to_owned();
        let before = self.read_home().await.ok().and_then(|l| {
            l.get("cards")?
                .as_array()?
                .iter()
                .find(|c| c.get("id").and_then(Json::as_str) == Some(id.as_str()))
                .cloned()
        });
        let written = card.clone();
        let saved = tokio::task::spawn_blocking(move || {
            moli_assistant::save_custom_card(
                &path,
                &written,
                crate::home_layout::MAX_CARDS,
                crate::home_layout::HOME_CARDS,
            )
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(std::convert::identity);
        let saved = match saved {
            Ok(saved) => saved,
            Err(e) => return Ok(fail(&format!("home.json not written: {e}"))),
        };
        let actor = actor_of(&request, args.actor);
        let answer = match saved {
            moli_assistant::SavedCard::Full => {
                return Ok(fail(&format!(
                    "the house has {} cards already: replace one, or ask for one to be deleted (delete_card)",
                    crate::home_layout::MAX_CARDS
                )));
            }
            moli_assistant::SavedCard::Added => json!({
                "ok": true,
                "id": id,
                "added": true,
                "on_accueil": false,
                "next": "A person puts it on the Accueil: ask Moli to show this card, then « Ajouter à l'accueil ».",
            }),
            moli_assistant::SavedCard::Replaced { taken_off } => {
                let mut answer = json!({
                    "ok": true,
                    "id": id,
                    "added": false,
                    "on_accueil": false,
                    "taken_off_the_accueil": taken_off,
                });
                if taken_off {
                    answer["next"] = json!(
                        "The card left the Accueil: a person puts it back, having seen it (ask Moli to show this card, then « Ajouter à l'accueil »)."
                    );
                }
                answer
            }
        };
        self.hub.layout_changed();
        self.hub.record_setting(
            Origin::Mcp,
            Some(Self::described(actor.as_deref(), args.reason.as_deref())),
            &format!("home.cards.{id}"),
            before.map(|b| Value::Text(b.to_string().into())),
            Value::Text(card.to_string().into()),
        );
        ok(&answer)
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Ask that one of the house's cards be deleted. Nothing is deleted here: the card says that you asked, the house is told (once: asking again changes nothing), and a person deletes it or keeps it from the dashboard. Saving the card again (save_card) withdraws the request. `reason`: 200 characters at most."
    )]
    async fn delete_card(
        &self,
        Parameters(args): Parameters<CardIdArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let Some(path) = self.home.clone() else {
            return Ok(fail("this house has no home.json: it has no card"));
        };
        let actor = actor_of(&request, args.actor);
        let by: String = actor
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .unwrap_or("agent")
            .chars()
            .take(crate::home_layout::MAX_TEXT)
            .collect();
        let title = self.read_home().await.ok().and_then(|l| {
            let card = l
                .get("cards")?
                .as_array()?
                .iter()
                .find(|c| c.get("id").and_then(Json::as_str) == Some(args.id.as_str()))?
                .clone();
            Some(
                card.get("title")
                    .and_then(Json::as_str)
                    .unwrap_or(&args.id)
                    .to_owned(),
            )
        });
        let id = args.id.clone();
        let who = by.clone();
        let asked = tokio::task::spawn_blocking(move || {
            moli_assistant::ask_delete_custom_card(&path, &id, Some(&who))
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(std::convert::identity);
        match asked {
            Ok(Some(None)) => {}
            // Asked already: the house was told once, it is not told again.
            Ok(Some(Some(asked))) => {
                return ok(&json!({
                    "ok": true,
                    "id": args.id,
                    "deleted": false,
                    "already_asked_by": asked,
                    "next": "A person deletes the card or keeps it from the dashboard.",
                }));
            }
            Ok(None) => return Ok(fail("unknown card (see list_cards)")),
            Err(e) => return Ok(fail(&format!("home.json not written: {e}"))),
        }
        self.hub.layout_changed();
        let reason: Option<String> = args
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(MAX_REASON).collect());
        self.hub.record_setting(
            Origin::Mcp,
            Some(Self::described(Some(&by), reason.as_deref())),
            &format!("home.cards.{}.delete_asked", args.id),
            None,
            Value::Text(by.clone().into()),
        );
        let carte = title.unwrap_or_else(|| args.id.clone());
        let mut message = moli_i18n::tr!(
            "serveur.accueil.suppression_demandee",
            carte = carte,
            qui = by
        );
        if let Some(reason) = &reason {
            message = format!("{message} {reason}");
        }
        self.hub.notice(moli_core::Notice {
            to: None,
            title: Some(moli_i18n::tr!("serveur.accueil.suppression_demandee_titre")),
            message,
            from: Some(by),
            ts: moli_core::now_ms(),
        });
        ok(&json!({
            "ok": true,
            "id": args.id,
            "deleted": false,
            "next": "A person deletes the card or keeps it from the dashboard.",
        }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The house's calendar, from `from` for `days` days. `events`: the family's own (`calendar`: famille, with `people` and `quiet`) and those of the declared calendars; `start` and `end` are days (`end` included) when `all_day`, else local times. `holidays`: public holidays (null: this house does not work them out). `school_holidays`: those of the family's zone. `quiet_days`: weekends, holidays and events that make the house quiet. `proposals`: events agents proposed, waiting for a person, in no calendar yet. Through a remote connector, only the public and school holidays are given."
    )]
    async fn list_calendar_events(
        &self,
        Parameters(args): Parameters<CalendarArgs>,
    ) -> Result<CallToolResult, McpError> {
        match crate::calendar_tools::listing(
            &self.calendars,
            &self.family,
            args.from.as_deref(),
            args.days,
            self.connector,
        )
        .await
        {
            Ok(answer) => ok(&answer),
            Err(why) => Ok(fail(&why)),
        }
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Propose an event for the family's calendar. It is NOT in the calendar: the house is told, and a person adds it or refuses it from the Calendrier or Famille page. Refused, with the reason, when it breaks a rule (nothing is cut in silence), when it is over or more than two years away, or when 20 events wait already. The same event proposed again, or in the family's calendar already, changes nothing. Through a remote connector, the answer does not tell these cases apart."
    )]
    async fn propose_calendar_event(
        &self,
        Parameters(args): Parameters<ProposeEventArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        const NEXT: &str = "A person adds it or refuses it, on the Calendrier or Famille page.";
        // Neither what the calendar holds nor what others proposed is said
        // through the connector: the same answer, known or not.
        let unsaid = || {
            ok(&json!({
                "ok": true,
                "next": "Unless the house knows it already, a person adds it or refuses it, on the Calendrier or Famille page.",
            }))
        };
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let by = actor_of(&request, args.actor)
            .map(|a| a.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "agent".to_owned())
            .chars()
            .take(crate::home_layout::MAX_TEXT)
            .collect::<String>();
        let reason: Option<String> = args
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(MAX_REASON).collect());
        let event = crate::family::Event {
            id: String::new(),
            name: args.name,
            day: args.day,
            last: args.last,
            start: args.start,
            end: args.end,
            location: args.location,
            note: args.note,
            people: args.people,
            quiet: args.quiet,
        };
        let event = match self.family.propose(event, by.clone(), reason).await {
            Ok(crate::family::Proposed::Kept(event)) => event,
            Ok(_) if self.connector => return unsaid(),
            Ok(crate::family::Proposed::InCalendar(id)) => {
                return ok(&json!({
                    "ok": true,
                    "id": id,
                    "in_calendar": true,
                    "next": "Nothing to do: the family's calendar has it already.",
                }));
            }
            // Waiting already: the house was told once, it is not told again.
            Ok(crate::family::Proposed::Waiting(id)) => {
                return ok(&json!({
                    "ok": true,
                    "id": id,
                    "in_calendar": false,
                    "already_proposed": true,
                    "next": NEXT,
                }));
            }
            Err(why) => return Ok(fail(&format!("event not proposed: {why}"))),
        };
        // Neither the event nor the reason: a remote agent reads the journal.
        self.hub.record_setting(
            Origin::Mcp,
            Some(by.clone()),
            &crate::family::proposal_setting(&event.id),
            None,
            Value::Text(moli_i18n::tr!("serveur.famille.proposition.proposee").into()),
        );
        self.hub.layout_changed();
        self.hub.notice(moli_core::Notice {
            to: None,
            title: Some(moli_i18n::tr!("serveur.famille.proposition.titre")),
            message: moli_i18n::tr!(
                "serveur.famille.proposition.message",
                qui = by,
                nom = event.name
            ),
            from: Some(by),
            ts: moli_core::now_ms(),
        });
        if self.connector {
            return unsaid();
        }
        ok(&json!({
            "ok": true,
            "id": event.id,
            "in_calendar": false,
            "event": event,
            "next": NEXT,
        }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The people of the house: id, name and role (owner, member, guest). Nothing of where they are nor of how they sign in."
    )]
    async fn list_people(&self) -> Result<CallToolResult, McpError> {
        let now = moli_core::now_ms();
        let people: Vec<Json> = self
            .people
            .book()
            .people
            .iter()
            // A guest whose stay is over is no longer of the house.
            .filter(|p| p.expires.is_none_or(|e| e > now))
            .map(|p| {
                // Neither the id nor a name drawn from an e-mail (an owner of
                // `[server.access]` is first named after it): nothing of how
                // a person signs in.
                let from_email = p.emails.iter().any(|e| {
                    let local: String =
                        e.split('@').next().unwrap_or("").chars().take(30).collect();
                    !local.is_empty() && p.name.to_lowercase() == local.to_lowercase()
                });
                json!({ "name": (!from_email).then_some(&p.name), "role": p.role })
            })
            .collect();
        ok(&json!({ "people": people }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The declarative device profiles shipped with Moli OS (integrations/<id>/profile.toml): id, name, maker and model, the models a device found on the home network is recognized by, and its points (writable or not). Rust drivers (Zigbee, Hue, Sonos...) are not listed. A profile that recognizes devices is added by a person from the dashboard when one is found; the others are set in moli.toml by a person."
    )]
    async fn list_catalogue(&self) -> Result<CallToolResult, McpError> {
        let profiles: Vec<Json> = moli_profile::BUILTIN
            .iter()
            .filter_map(|(id, text)| {
                let compiled = moli_profile::Profile::parse(text)
                    .and_then(|p| p.compile(moli_profile::Source::Builtin))
                    .ok()?;
                let mut entry = summary_of(&compiled);
                // The package's id (`integrations/<id>/`), what a person picks.
                entry["id"] = json!(id);
                Some(entry)
            })
            .collect();
        ok(&json!({ "profiles": profiles }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Check a declarative device profile you wrote (the text of a profile.toml, rules in docs/components/profils.md), as `moli-os profile check` does, without any request on the network. Answers {ok: true, ...what it declares} or {ok: false, error}. Nothing is saved or loaded: a profile file runs only once a person trusted it on the machine (`moli-os profile trust`)."
    )]
    async fn check_profile(
        &self,
        Parameters(args): Parameters<ProfileArgs>,
    ) -> Result<CallToolResult, McpError> {
        if args.profile.len() > MAX_PROFILE {
            return ok(
                &json!({ "ok": false, "error": format!("a profile is at most {MAX_PROFILE} bytes") }),
            );
        }
        match moli_profile::Profile::parse(&args.profile)
            .and_then(|p| p.compile(moli_profile::Source::File))
        {
            Ok(compiled) => {
                let mut answer = summary_of(&compiled);
                answer["ok"] = json!(true);
                ok(&answer)
            }
            Err(e) => ok(&json!({ "ok": false, "error": e.to_string() })),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Recent writes (commands and label changes): who, through which surface, what, and the outcome."
    )]
    async fn get_journal(
        &self,
        Parameters(args): Parameters<JournalArgs>,
    ) -> Result<CallToolResult, McpError> {
        ok(&serde_json::to_value(self.hub.journal(args.limit.unwrap_or(20))).unwrap_or_default())
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "History of one point: number of changes, min/max/average, first and last values, and a compact series (≤ 60 points) over the last N hours."
    )]
    async fn history(
        &self,
        Parameters(args): Parameters<HistoryArgs>,
    ) -> Result<CallToolResult, McpError> {
        let Some(history) = &self.history else {
            return Ok(fail("history is disabled on this instance"));
        };
        if self.hidden(&args.point) {
            return Ok(fail("unknown point"));
        }
        let to = moli_core::now_ms();
        let from = to.saturating_sub(crate::rest::window_ms(args.hours.unwrap_or(24.0)));
        match history.series(&args.point, from, to, 60).await {
            Ok(series) => ok(&summarize(&series)),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Electricity consumption and cost. Without arguments: live power, today, yesterday, this month (with projection) and last month, in kWh and money, per meter (Linky tariffs, circuits) and what no circuit explains. With `step` (hour/day/month): a series of kWh and cost per meter. Days and months are local time."
    )]
    async fn energy(
        &self,
        Parameters(args): Parameters<EnergyArgs>,
    ) -> Result<CallToolResult, McpError> {
        let Some(energy) = &self.energy else {
            return Ok(fail("no energy meters are configured on this instance"));
        };
        let result = match args.step.as_deref() {
            None => energy
                .summary()
                .await
                .map(|s| serde_json::to_value(s).unwrap_or_default()),
            Some(step) => {
                let step = match step {
                    "hour" => moli_energy::Step::Hour,
                    "day" => moli_energy::Step::Day,
                    "month" => moli_energy::Step::Month,
                    other => return Ok(fail(&format!("step {other:?}: use hour, day or month"))),
                };
                let count = args
                    .count
                    .unwrap_or_else(|| crate::rest::default_count(step));
                energy
                    .recent(step, count)
                    .await
                    .map(|r| serde_json::to_value(r).unwrap_or_default())
            }
        };
        match result {
            Ok(value) => ok(&value),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Automations of the house (graphs of triggers, conditions, actions): id, name, what it does in French, whether it is live (switched on AND approved by a person)."
    )]
    async fn list_automations(&self) -> Result<CallToolResult, McpError> {
        let Some(autos) = &self.automations else {
            return Ok(fail("automations are not running"));
        };
        let list: Vec<Json> = autos
            .list()
            .iter()
            .map(|a| {
                json!({
                    "id": a.id,
                    "name": a.name,
                    "summary": autos.check(&a.graph).summary,
                    "enabled": a.enabled,
                    "approved": a.is_approved(),
                    "live": a.is_live(),
                    "author": a.author,
                })
            })
            .collect();
        ok(&json!({ "automations": list }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "One automation: its graph, the checker's problems, protected rooms it reaches, and its last runs (step by step)."
    )]
    async fn get_automation(
        &self,
        Parameters(args): Parameters<AutomationIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let Some(autos) = &self.automations else {
            return Ok(fail("automations are not running"));
        };
        match autos.get(&args.id) {
            // Its runs read the house step by step (who is home): not
            // through the connector.
            Some(a) => ok(&json!({
                "fingerprint": a.fingerprint(),
                "automation": a,
                "check": autos.check(&a.graph),
                "runs": if self.connector { json!([]) } else { json!(autos.runs(Some(&a.id), 5)) },
            })),
            None => Ok(fail("unknown automation")),
        }
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Save an automation as a DRAFT. Nothing runs until a person approves it in the Moli OS dashboard (any change you make to an approved one needs their approval again). Returns the checker's verdict and the French summary: fix the errors it lists."
    )]
    async fn save_automation_draft(
        &self,
        Parameters(args): Parameters<DraftArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let Some(autos) = &self.automations else {
            return Ok(fail("automations are not running"));
        };
        let mut value = args.automation;
        let Some(fields) = value.as_object_mut() else {
            return Ok(fail("automation must be a JSON object"));
        };
        fields.entry("id").or_insert(json!(""));
        fields.entry("enabled").or_insert(json!(false));
        let a: moli_automation::Automation = match serde_json::from_value(value) {
            Ok(a) => a,
            Err(e) => return Ok(fail(&format!("not an automation: {e}"))),
        };
        let by = moli_automation::Actor {
            human: false,
            admin: false,
            author: moli_automation::Author::Agent,
        };
        // Saving never approves, an admin's draft neither: it says how.
        let status = if admin_of(&request).is_some() {
            "draft: you hold an admin key, call approve_automation to switch it on (or a person approves it in the dashboard)"
        } else {
            "draft: a person must approve it in the dashboard"
        };
        let actor = actor_of(&request, args.actor);
        let context = context_of(&request, actor.as_ref(), args.reason);
        match changes_rt::within(context, autos.save(a, by)).await {
            Ok(saved) => ok(&json!({
                "id": saved.id,
                "fingerprint": saved.fingerprint(),
                "status": status,
                "check": autos.check(&saved.graph),
            })),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = true),
        description = "Approve an automation and switch it on (admin key only: `Authorization: Bearer <key>`; without one a person approves it in the dashboard). Give the `fingerprint` of the version you checked (get_automation or save_automation_draft): another version in between is refused. Refused when one of its orders wants the house's code each time (disarming the alarm), or goes to a lock, a garage door or a gate (unless the house set `[mcp.admin] openings = true`): a person approves those. The house is told, and the journal names you."
    )]
    async fn approve_automation(
        &self,
        Parameters(args): Parameters<ApproveArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        if self.demo {
            return Ok(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        let Some(admin) = admin_of(&request) else {
            return Ok(fail(NEEDS_ADMIN));
        };
        let Some(autos) = &self.automations else {
            return Ok(fail("automations are not running"));
        };
        let fingerprint = args.fingerprint;
        match autos
            .approve_as_admin(&args.id, &fingerprint, &admin, self.admin_openings)
            .await
        {
            Ok(a) => ok(&json!({
                "ok": true,
                "id": a.id,
                "fingerprint": fingerprint,
                "live": a.is_live(),
            })),
            Err(moli_automation::AutomationError::OpeningNeedsPerson) => Ok(fail(
                "Refused: one of its orders goes to a lock, a garage door or a gate; a person approves it in the dashboard (or the house sets [mcp.admin] openings = true).",
            )),
            Err(moli_automation::AutomationError::CodeNeeded) => Ok(fail(
                "Refused: one of its orders wants the house's code each time; an admin key never typed it. A person approves it in the dashboard, with the code.",
            )),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = true
        ),
        description = "Approve (the order runs now) or deny an order the guard held for a human (`request` in send_command's answer, or the dashboard's cards). Admin key only (`Authorization: Bearer <key>`). An order that wants the house's code each time, or that opens a lock, a garage door or a gate (unless the house set `[mcp.admin] openings = true`), stays a person's to approve; denying is always allowed. The house is told, and the journal names you."
    )]
    async fn decide_request(
        &self,
        Parameters(args): Parameters<DecideArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let Some(admin) = admin_of(&request) else {
            return Ok(fail(NEEDS_ADMIN));
        };
        let held = self.hub.approvals().into_iter().find(|r| r.id == args.id);
        let who = moli_i18n::tr!("moteur.qui.admin_nomme", nom = admin);
        match self
            .hub
            .resolve_approval_as_admin(args.id, args.approve, who.clone(), self.admin_openings)
            .await
        {
            Ok(()) => {
                if let Some(held) = held {
                    let title = if args.approve {
                        moli_i18n::tr!(
                            "serveur.admin.demande_acceptee_titre",
                            id = held.id,
                            qui = who
                        )
                    } else {
                        moli_i18n::tr!(
                            "serveur.admin.demande_refusee_titre",
                            id = held.id,
                            qui = who
                        )
                    };
                    self.hub.notice(moli_core::Notice {
                        to: None,
                        title: Some(title),
                        message: moli_i18n::tr!(
                            "serveur.admin.demande",
                            point = held.device_name,
                            valeur = held.value.to_json()
                        ),
                        from: Some(who),
                        ts: moli_core::now_ms(),
                    });
                }
                ok(&json!({ "ok": true, "request": args.id, "approved": args.approve }))
            }
            Err(moli_runtime::ApprovalError::CodeNeeded) => Ok(fail(
                "Refused: this order wants the house's code each time; an admin key never typed it. A person approves it in the dashboard, with the code.",
            )),
            Err(moli_runtime::ApprovalError::OpeningNeedsPerson) => Ok(fail(
                "Refused: this order opens a lock, a garage door or a gate; a person approves it in the dashboard (or the house sets [mcp.admin] openings = true). You may deny it.",
            )),
            Err(e @ moli_runtime::ApprovalError::Command(_)) => {
                // Approved, and the order failed: a person should know.
                if let Some(held) = held {
                    self.hub.notice(moli_core::Notice {
                        to: None,
                        title: Some(moli_i18n::tr!(
                            "serveur.admin.demande_echec_titre",
                            id = held.id,
                            qui = who
                        )),
                        message: e.to_string(),
                        from: Some(who),
                        ts: moli_core::now_ms(),
                    });
                }
                Ok(fail(&e.to_string()))
            }
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Dry run of an automation: conditions are read for real, nothing acts, nothing waits. Shows the path it would take, step by step."
    )]
    async fn test_automation(
        &self,
        Parameters(args): Parameters<AutomationIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        let Some(autos) = &self.automations else {
            return Ok(fail("automations are not running"));
        };
        let by = moli_automation::Actor {
            human: false,
            admin: false,
            author: moli_automation::Author::Agent,
        };
        match autos.run_now(&args.id, true, None, by).await {
            Ok(run) => ok(&serde_json::to_value(run).unwrap_or_default()),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Run ONE read-only SQL query (SQLite) over the recorded history. Views: history(point, ts ms, kind b/i/f/t/z, num, txt), every change of the last weeks; hourly(point, hour ms, avg, min, max), hourly statistics kept for ever for a few points (the outside temperature). Writes, ATTACH and PRAGMA are refused; 2 s and 200 rows max. Use it for questions the other tools cannot answer (counts, durations, comparisons)."
    )]
    async fn history_sql(
        &self,
        Parameters(args): Parameters<SqlArgs>,
    ) -> Result<CallToolResult, McpError> {
        let Some(history) = &self.history else {
            return Ok(fail("history is disabled on this instance"));
        };
        match history.sql(&args.sql, 200).await {
            Ok(result) => ok(&serde_json::to_value(result).unwrap_or_default()),
            Err(e) => Ok(fail(&e.to_string())),
        }
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The whole Cellier (household pantry) at once: the open shopping list, the products, every chain's sheets (with their status, pending or confirmed), each chain with its settings (enabled, the store set for it, minimum order, fee), the split threshold and the open basket with its options."
    )]
    async fn pantry_overview(&self) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(false) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        reply(pantry.overview(moli_core::now_ms()).await)
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Add a need to the household shopping list. Asking again for a need that is already open raises its quantity instead of adding a second line."
    )]
    async fn pantry_add_item(
        &self,
        Parameters(args): Parameters<AddItemArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        reply(
            pantry
                .add_item(
                    &args.text,
                    args.product.as_deref(),
                    args.qty.unwrap_or(1.0),
                    &who_of(&request, &args.who),
                    CHANNEL,
                )
                .await,
        )
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = true),
        description = "Remove a line from the open shopping list."
    )]
    async fn pantry_remove_item(
        &self,
        Parameters(args): Parameters<RemoveItemArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        reply(
            pantry
                .remove_item(args.id, &who_of(&request, &args.who))
                .await
                .map(|()| json!({ "ok": true, "id": args.id })),
        )
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Create or change a product and, with it, the sheets (one per chain: reference, label, pack size) where it is sold. A sheet you create stays `pending` until a human confirms it in the dashboard: you can never confirm one, and re-saving a confirmed sheet with a different label, EAN, pack size or unit sends it back to `pending` (the same data keeps its status). No author is recorded, so there is no `actor`. Returns the product's sheets with their ids."
    )]
    async fn pantry_save_product(
        &self,
        Parameters(args): Parameters<SaveProductArgs>,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        let id = args.product.id.clone();
        let saved = async {
            pantry.save_product(&args.product).await?;
            for offer in args.offers {
                pantry
                    .save_offer(&Offer {
                        product: id.clone(),
                        provider: offer.provider,
                        reference: offer.reference,
                        label: offer.label,
                        ean: offer.ean,
                        unit_qty: offer.unit_qty,
                        unit: offer.unit,
                        ..Offer::default()
                    })
                    .await?;
            }
            pantry.offers(Some(&id)).await
        }
        .await;
        reply(saved.map(|offers| json!({ "ok": true, "product": id, "offers": offers })))
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Record prices read on the chains' sites, one reading per sheet and store (read_at is now). Read each price in the store set for the chain (see `providers` in pantry_overview), never in another store. Set `available` to false when the store has no stock. A reading older than 12 hours no longer counts for a basket, so read right before pantry_propose_basket."
    )]
    async fn pantry_record_prices(
        &self,
        Parameters(args): Parameters<RecordPricesArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        if args.readings.is_empty() {
            return ok(&json!({ "ok": true, "recorded": 0 }));
        }
        let (read_at, read_by) = (moli_core::now_ms(), who_of(&request, &args.who));
        let readings: Vec<Reading> = args
            .readings
            .into_iter()
            .map(|r| Reading {
                offer: r.offer,
                store: r.store,
                price_cents: r.price_cents,
                unit_price_cents: r.unit_price_cents,
                promo: r.promo,
                available: r.available,
                read_at,
                read_by: read_by.clone(),
            })
            .collect();
        let count = readings.len();
        reply(
            pantry
                .record_readings(&readings)
                .await
                .map(|()| json!({ "ok": true, "recorded": count })),
        )
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Compare the open shopping list across the enabled drives and propose a basket: one option per store and a split one, with totals and the recommended one (`options.recommended`). Only prices read less than 12 hours ago count; a product without a fresh price is listed apart (`nowhere`). Nothing is bought: the household chooses, and a basket is never paid by an agent."
    )]
    async fn pantry_propose_basket(
        &self,
        Parameters(args): Parameters<ProposeArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        reply(
            pantry
                .propose(
                    &who_of(&request, &args.who),
                    args.deviations,
                    moli_core::now_ms(),
                )
                .await,
        )
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Choose an option of a proposed basket (a store id, or `split`), with the indexes of the accepted deviations. It confirms the sheets that option relies on, so only call it once the household has told you which option it wants."
    )]
    async fn pantry_choose_option(
        &self,
        Parameters(args): Parameters<ChooseArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        reply(
            pantry
                .choose(
                    args.basket,
                    &args.option,
                    &args.accepted,
                    &who_of(&request, &args.who),
                )
                .await,
        )
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Move a chosen basket on: `filled` once the drive carts are filled, `ordered` once the human has ordered, `dropped` to give up. An agent stops at the filled carts: a basket is never paid by an agent, the human pays."
    )]
    async fn pantry_set_basket_status(
        &self,
        Parameters(args): Parameters<BasketStatusArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        let status = match args.status.as_str() {
            "filled" => BasketStatus::Filled,
            "ordered" => BasketStatus::Ordered,
            "dropped" => BasketStatus::Dropped,
            other => {
                return Ok(fail(&format!(
                    "status {other:?}: use filled, ordered or dropped"
                )));
            }
        };
        reply(
            pantry
                .set_status(args.basket, status, &who_of(&request, &args.who))
                .await,
        )
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "What was bought over a period (`from`/`to` in ms, default the last 30 days), oldest first, as `{purchases, receipts}`: the receipts the purchases come from and the drafts still waiting for a human to check them. Amounts are in cents; `line_cents` is what a line really cost, discount deducted."
    )]
    async fn pantry_purchases(
        &self,
        Parameters(args): Parameters<PeriodArgs>,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(false) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        let now = moli_core::now_ms();
        let to = args
            .to
            .unwrap_or_else(|| now.saturating_add(crate::pantry::DAY_MS));
        let from = args
            .from
            .unwrap_or_else(|| now.saturating_sub(30 * crate::pantry::DAY_MS));
        reply(crate::pantry::purchases_with_receipts(pantry, from, to).await)
    }

    #[tool(
        annotations(read_only_hint = false, destructive_hint = false),
        description = "Record what was bought, from an order confirmation (source `drive`, status `provisional`) or a receipt (source `ticket`, status `confirmed`). Amounts are in cents: `price_cents` is the unit price and `line_cents` what the line really cost, discount deducted (default `qty` x price - `discount_cents`). With `confirm: true` (and the `basket`), at the pick-up, the basket's drive lines (provisional, or already confirmed) are replaced by `lines`, the corrected ones, always kept as source `drive` and status `confirmed` whatever they say: sending the same confirmation twice records it once. With `receipt` ({provider, store, at, total_cents}), a till receipt you read yourself: it is recorded as a validated receipt and the `lines` (all source `ticket`) are attached to it; never send photos to Moli, you read them yourself; a receipt with the same chain, minute and total as a recorded one is refused (so a retry is not counted twice). You record what a human paid; a basket is never paid by an agent. `actor` and `on_behalf_of` are kept on a receipt only."
    )]
    async fn pantry_record_purchases(
        &self,
        Parameters(args): Parameters<PurchasesArgs>,
        request: Extensions,
    ) -> Result<CallToolResult, McpError> {
        let pantry = match self.pantry(true) {
            Ok(p) => p,
            Err(refused) => return Ok(refused),
        };
        let count = args.lines.len();
        if args.confirm {
            if args.receipt.is_some() {
                return Ok(fail("receipt cannot be used with confirm"));
            }
            let Some(basket) = args.basket else {
                return Ok(fail("basket is required to confirm purchases"));
            };
            let lines: Vec<Purchase> = args.lines.into_iter().map(unattached).collect();
            return reply(
                pantry
                    .confirm_purchases(basket, &lines)
                    .await
                    .map(|()| json!({ "ok": true, "confirmed": count })),
            );
        }
        let lines: Vec<Purchase> = args
            .lines
            .into_iter()
            .map(|l| Purchase {
                basket: l.basket.or(args.basket),
                ..l
            })
            .collect();
        if let Some(header) = args.receipt {
            return reply(
                pantry
                    .record_receipt(&header, &lines, &who_of(&request, &args.who))
                    .await
                    .map(|r| json!({ "ok": true, "recorded": count, "receipt": r.id })),
            );
        }
        // Only a receipt recorded here holds lines: a line cannot attach
        // itself to an existing one.
        let lines: Vec<Purchase> = lines.into_iter().map(unattached).collect();
        reply(
            pantry
                .record_purchases(&lines)
                .await
                .map(|()| json!({ "ok": true, "recorded": count })),
        )
    }
}

/// A line as an agent may record it outside a receipt: no row id, no
/// receipt.
fn unattached(line: Purchase) -> Purchase {
    Purchase {
        id: None,
        receipt: None,
        ..line
    }
}

/// Statistics a model can read at a glance, plus the series itself.
fn summarize(series: &moli_history::Series) -> Json {
    // (value, weight): raw changes weigh 1, buckets weigh their sample count.
    // A value held since before the window counts too: a stable point still
    // has statistics.
    let before = series.before.as_ref().and_then(|(_, v)| v.as_f64());
    #[allow(clippy::cast_precision_loss)]
    let weighted: Vec<(f64, f64, f64, f64)> = if series.buckets.is_empty() {
        series
            .raw
            .iter()
            .filter_map(|(_, v)| v.as_f64())
            .chain(before)
            .map(|n| (n, n, n, 1.0))
            .collect()
    } else {
        series
            .buckets
            .iter()
            .map(|b| (b.avg, b.min, b.max, b.count as f64))
            .chain(before.map(|n| (n, n, n, 1.0)))
            .collect()
    };
    let stats = (!weighted.is_empty()).then(|| {
        let min = weighted.iter().map(|w| w.1).fold(f64::INFINITY, f64::min);
        let max = weighted
            .iter()
            .map(|w| w.2)
            .fold(f64::NEG_INFINITY, f64::max);
        let total: f64 = weighted.iter().map(|w| w.3).sum();
        let avg = weighted.iter().map(|w| w.0 * w.3).sum::<f64>() / total;
        json!({ "min": min, "max": max, "avg": avg })
    });
    json!({
        "point": series.point,
        "from": series.from,
        "to": series.to,
        "changes": series.total,
        "value_before_window": series.before.as_ref().map(|(_, v)| v),
        "stats": stats,
        "first": series.first,
        "last": series.last,
        "series": if series.buckets.is_empty() { json!(series.raw) } else { json!(series.buckets) },
        "truncated": series.truncated,
    })
}

// Macro arguments must be literals; the version comes from this crate.
#[allow(unknown_lints, clippy::unused_async_trait_impl)] // generated by the macro
#[tool_handler(
    router = self.tools,
    name = "moli-os",
    instructions = "Moli OS controls a real home. Point ids look like `<device_id>/<key>`. Call list_devices first; only points marked writable accept send_command. Every write is journaled with your actor name. Prefer harmless points when testing and restore the previous value."
)]
impl ServerHandler for MoliMcp {}

/// The user's room, else the one the underlying system knows.
fn room_of(view: &DeviceView) -> Option<&str> {
    view.label
        .room
        .as_deref()
        .or(view.device.native_room.as_deref())
}

/// What a compiled profile declares, for an agent: never a secret's value
/// (a profile only names its secret).
fn summary_of(compiled: &moli_profile::Compiled) -> Json {
    let meta = &compiled.meta;
    let points: Vec<Json> = compiled
        .points
        .iter()
        .map(|p| {
            json!({
                "key": p.spec.key,
                "writable": compiled.writes.iter().any(|w| w.key == p.spec.key),
            })
        })
        .collect();
    json!({
        "id": meta.id,
        "name": meta.name,
        "manufacturer": meta.manufacturer,
        "model": meta.model,
        "recognize": meta.recognize,
        "host": meta.host,
        "https": meta.https,
        "secret": meta.secret,
        "requests": compiled.requests.iter().map(|r| json!({ "id": r.id, "path": r.path })).collect::<Vec<_>>(),
        "points": points,
    })
}

/// One device, condensed for a model's context window.
fn compact(view: &DeviceView) -> Json {
    let points: Vec<Json> = view
        .device
        .points
        .iter()
        .map(|p| {
            let mut point = json!({
                "key": p.key,
                "value": view.state.get(&p.key).map(|s| &s.value),
            });
            if let Some(unit) = &p.unit {
                point["unit"] = json!(unit);
            }
            if p.access.write {
                point["writable"] = json!(true);
            }
            point
        })
        .collect();
    json!({
        "id": view.device.id,
        "name": view.label.name.as_deref().unwrap_or(&view.device.native_name),
        "room": room_of(view),
        "model": view.device.model,
        "description": view.device.description,
        "online": view.online,
        "points": points,
    })
}

/// Everything done through MCP comes from an agent.
const CHANNEL: &str = "agent";

impl MoliMcp {
    /// The pantry, or the reason an agent cannot use it: a demo house keeps
    /// what would stay for the next visitors, and the brick may be off.
    fn pantry(&self, write: bool) -> Result<&Pantry, CallToolResult> {
        if write && self.demo {
            return Err(fail(&moli_i18n::tr!("serveur.demo.reserve")));
        }
        self.pantry
            .as_ref()
            .ok_or_else(|| fail("Le Cellier n'est pas activé sur cette instance"))
    }
}

/// A pantry result as a tool answer: the JSON, or the store's own words.
fn reply<T: serde::Serialize>(result: Result<T, PantryError>) -> Result<CallToolResult, McpError> {
    match result {
        Ok(value) => ok(&serde_json::to_value(value).unwrap_or_default()),
        Err(e) => Ok(fail(&e.to_string())),
    }
}

#[allow(clippy::unnecessary_wraps)]
fn ok(value: &Json) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::success(vec![ContentBlock::text(
        value.to_string(),
    )]))
}

fn fail(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.to_owned())])
}

/// Standard base64 (MCP images travel as text).
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{SCOPES, Scope};

    /// Every tool has a scope, placed on purpose; no scope names a tool
    /// that does not exist; a tool reads only exactly when its scope says
    /// so (what the client shows, and what `/mcp/readonly` keeps).
    #[test]
    fn every_tool_has_its_scope_and_says_whether_it_reads_only() {
        let tools = super::MoliMcp::tool_router().list_all();
        for tool in &tools {
            let scope = super::scope_of(&tool.name)
                .unwrap_or_else(|| panic!("{} has no scope in SCOPES", tool.name));
            let read_only = tool
                .annotations
                .as_ref()
                .and_then(|a| a.read_only_hint)
                .unwrap_or(false);
            assert_eq!(read_only, scope == Scope::Read, "{}", tool.name);
        }
        for (name, _) in SCOPES {
            assert!(
                tools.iter().any(|t| t.name == name),
                "{name} is in SCOPES but is no tool"
            );
            assert_eq!(
                SCOPES.iter().filter(|(n, _)| *n == name).count(),
                1,
                "{name} twice"
            );
        }
    }

    #[test]
    fn a_device_reads_as_device_id_or_device() {
        for args in [
            serde_json::json!({ "device_id": "z2m:lamp" }),
            serde_json::json!({ "device": "z2m:lamp" }),
        ] {
            let read: super::DeviceArgs = serde_json::from_value(args.clone()).unwrap();
            assert_eq!(read.device_id, "z2m:lamp", "{args}");
            let label: super::LabelArgs = serde_json::from_value(args.clone()).unwrap();
            assert_eq!(label.device_id, "z2m:lamp", "{args}");
        }
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(super::base64(&[0xFF, 0xD8, 0xFF]), "/9j/");
    }
}
