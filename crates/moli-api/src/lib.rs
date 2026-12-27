//! Moli OS surfaces, all served by one router:
//!
//! - `/api/*`    REST (snapshot, commands, labels, journal, approvals, health)
//! - `/api/energy` consumption and cost (headline figures, series)
//! - `/api/weather` the forecast and the clouds seen from space
//! - `/api/cellier` the pantry: shopping list, products, price comparison
//! - `/api/assistant` Moli, the conversation that acts and picks what to show
//! - `/api/automations` automations (graphs), their runs and Moli's drafts
//! - `/api/changes` what agents and people changed in the configuration, and « Défaire »
//! - `/api/events` server-sent events: a snapshot, then every change
//! - `/api/session` human sessions (PIN) — what makes a click a human's
//! - `/mcp`      Model Context Protocol (streamable HTTP) for any agent
//! - `/`         the dashboard, embedded in the binary
//!
//! Every route sits behind the same `Host` allowlist (DNS-rebinding guard),
//! then knows who is calling (`caller`: home network, this machine, or a
//! person Cloudflare Access let in through the tunnel).

mod access;
pub mod admin_key;
mod assets;
mod assistant;
mod automations;
mod calendar_tools;
mod calendars;
mod caller;
mod changes;
pub mod connector;
mod connector_http;
mod directory;
mod family;
mod guard;
mod integrations;
mod limit;
mod machines;
mod mcp;
mod overkiz;
mod pantry;
mod people;
mod people_api;
mod photos;
mod whereabouts;

pub use whereabouts::INSTANCE as PEOPLE_INSTANCE;
pub mod airzone_setup;
mod appli;
mod bricks;
pub mod device_setup;
mod home_edit;
pub mod home_layout;
mod matter_admin;
mod matter_pairing;
mod outside;
mod phones;
mod plan;
mod remote;
mod rest;
mod review;
mod session;
pub mod settings;
mod sse;
mod system;
mod tesla_setup;
mod vehicles;
mod visibility;
mod weather;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{MethodRouter, delete, get, post, put};
use axum::{Extension, Router, middleware};
use moli_history::History;
use moli_runtime::Hub;
use tokio_util::sync::CancellationToken;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

pub use access::AccessConfig;
pub use connector::ConnectorOptions;
pub use plan::image_name_ok as plan_image_name_ok;
pub use remote::{Net, RemoteConfig, home_only};

/// A JSON request is small: orders, labels, a graph, a conversation turn.
const BODY: usize = 256 * 1024;
/// Recorded speech, a Home Assistant export.
const BIG_BODY: usize = 4 * 1024 * 1024;
pub use mcp::tool_names as mcp_tool_names;
pub use mcp::{Scope as McpScope, scope_of as mcp_scope_of};
pub use session::UiPin;

/// The household's people (`data/people.json`, their sessions), shared by
/// the surfaces and the driver that says where each one is.
#[derive(Clone, Debug)]
pub struct Household(Arc<people::People>);

impl Household {
    /// `owners`: the Access e-mails of `[server.access]` (owners at once).
    #[must_use]
    pub fn open(hub: &Hub, data_dir: Option<&std::path::Path>, owners: &[String]) -> Self {
        Self(Arc::new(people::People::open(
            hub.clone(),
            data_dir,
            owners,
        )))
    }

    /// The door the assistant adds people through (a name, a member, nothing else).
    #[must_use]
    pub fn directory(&self) -> Arc<dyn moli_assistant::Directory> {
        Arc::new(directory::PeopleDirectory(self.0.clone()))
    }

    /// The driver of `personnes:*` (where each person is, from their phones).
    #[must_use]
    pub fn whereabouts(
        &self,
        hub: &Hub,
        phones: Option<moli_phones::Gateway>,
    ) -> Arc<dyn moli_runtime::Driver> {
        Arc::new(whereabouts::Whereabouts {
            people: self.0.clone(),
            hub: hub.clone(),
            phones,
        })
    }
}

/// Surface settings.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Bounded human-only Airzone onboarding, owned by the executable.
    pub airzone_setup: Option<Arc<dyn airzone_setup::AirzoneSetup>>,
    /// A device added by its address from the dashboard, owned by the executable.
    pub device_setup: Option<Arc<dyn device_setup::DeviceSetup>>,
    /// Host names (or IPs) this instance is reached by, besides localhost.
    pub allowed_hosts: Vec<String>,
    /// PIN that opens a human session in the dashboard. `None`: nobody is
    /// recognized as human, so guarded orders can only wait (safe default).
    pub ui_pin: Option<UiPin>,
    /// Recorded history, when enabled.
    pub history: Option<History>,
    /// Comparison with Home Assistant, written by a host script
    /// (`bench.json` in the data directory), served as-is when present.
    pub bench_path: Option<std::path::PathBuf>,
    /// Energy meters, when `[energy]` is configured.
    pub energy: Option<moli_energy::Energy>,
    /// The family dashboard's layout (rooms, favourites…), a JSON file
    /// served as-is.
    pub home_path: Option<std::path::PathBuf>,
    /// The home's own assistant, when `[assistant]` is configured.
    pub assistant: Option<moli_assistant::Assistant>,
    /// The automations engine.
    pub automations: Option<moli_automation::Automations>,
    /// The Cloudflare Access application in front of the tunnel, whose
    /// signed assertions name the person (`[server.access]`).
    pub access: Option<AccessConfig>,
    /// The ways in from outside the house the installation declares
    /// (`[server.remote]`: VPN subnets, reverse proxies).
    pub remote: RemoteConfig,
    /// A demo house (no real devices): anyone is let in, as a visitor
    /// (`[server] demo = true`).
    pub demo: bool,
    /// MCP tools the house switched off (`[mcp] disabled_tools`): neither
    /// listed nor callable, on `/mcp` as on `/mcp/readonly`.
    pub mcp_disabled_tools: Vec<String>,
    /// `[mcp.admin] openings`: an admin key may approve a held order that
    /// opens a lock, a garage door or a gate (off: a person does).
    pub mcp_admin_openings: bool,
    /// `[mcp.remote]`: an assistant reaches the house from the Internet with
    /// a grant a person gave (connector.rs). None: no such route answers.
    pub connector: Option<ConnectorOptions>,
    /// The household's people; none: opened from `home_path`'s folder.
    pub household: Option<Household>,
    /// The household's phones (the Moli app), when a `phones` driver runs.
    pub phones: Option<moli_phones::Gateway>,
    /// The household's vehicles (Torque uploads, garage book), when a
    /// `vehicles` driver runs.
    pub vehicles: Option<moli_vehicles::Gateway>,
    /// The house's computers' Moli agents, when a host driver runs.
    pub machines: Option<moli_host::agents::Agents>,
    /// The sky over the house (forecast, satellite), when its position is
    /// known.
    pub weather: Option<moli_weather::Weather>,
    /// The household's pantry (« Le Cellier »), when `[pantry]` is configured.
    pub pantry: Option<moli_pantry::Pantry>,
    /// The house's time zone (IANA), as resolved at start: shown in
    /// `/api/system`, and the family book's « today ».
    pub timezone: Option<String>,
    /// Explicit enabled cloud observers; no credentials.
    pub overkiz_cloud:
        std::collections::BTreeMap<moli_core::InstanceId, moli_overkiz::cloud::Config>,
    /// The house's `calendar` drivers, read by `/api/calendars`.
    pub calendars: Vec<(moli_core::InstanceId, Arc<moli_calendar::Calendar>)>,
}

/// Builds the complete HTTP application. Live streams end when `shutdown`
/// fires, so a graceful shutdown never waits on an open dashboard.
/// A big upload: its own body limit, and only a person sends one (checked
/// before the body is read).
fn upload(
    route: MethodRouter<Hub>,
    max: usize,
    humans: &Arc<session::Sessions>,
) -> MethodRouter<Hub> {
    human_only(route.layer(DefaultBodyLimit::max(max)), humans)
}

/// An order only a person gives (checked before the body is read): a script
/// or an agent is refused, whatever it claims.
fn human_only(route: MethodRouter<Hub>, humans: &Arc<session::Sessions>) -> MethodRouter<Hub> {
    route.layer(middleware::from_fn_with_state(
        Arc::clone(humans),
        session::human_first,
    ))
}

/// The devices, their images, their printing.
fn device_routes() -> Router<Hub> {
    Router::new()
        .route("/api/devices", get(rest::devices))
        .route("/api/devices/{id}", get(rest::device))
        .route(
            "/api/devices/{id}/visibility",
            put(visibility::put).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/bricks/{id}",
            put(bricks::put).layer(DefaultBodyLimit::max(256)),
        )
        .route("/api/devices/{id}/snapshot", get(rest::snapshot))
        .route("/api/devices/{id}/live", post(rest::live))
        .route("/api/devices/{id}/review", get(review::timeline))
        .route("/api/devices/{id}/review/zones", get(review::zones))
        .route(
            "/api/devices/{id}/review/events/{event}/{what}",
            get(review::event),
        )
        .route("/api/devices/{id}/review/recording", get(review::recording))
        .route(
            "/api/devices/{id}/print",
            post(rest::print).layer(DefaultBodyLimit::max(rest::MAX_PAGE)),
        )
}

/// The house's plan, its phones, its machines, the sky over it, its
/// calendars.
fn house_routes(
    humans: &Arc<session::Sessions>,
    options: &Options,
    family: &Arc<family::Family>,
) -> Router<Hub> {
    // The host script writes it next to `home.json`.
    let infra = options
        .home_path
        .as_deref()
        .and_then(std::path::Path::parent)
        .map(|dir| dir.join("infra.json"));
    Router::new()
        // Which of the house's cards the Accueil shows (home.json `home`).
        .route(
            "/api/home/cards/{name}",
            human_only(post(home_edit::add).delete(home_edit::remove), humans),
        )
        // One of the house's cards deleted, or kept when an agent asked
        // that it be deleted (`delete_card`): a person's decision.
        .route(
            "/api/home/custom/{id}",
            human_only(delete(home_edit::delete_card), humans),
        )
        .route(
            "/api/home/custom/{id}/keep",
            human_only(post(home_edit::keep_card), humans),
        )
        .merge(weather::routes(options.weather.clone()))
        .merge(pantry::routes(options.pantry.clone(), humans))
        // The family's chores, routines, meals, countdowns and own events.
        .merge(family::routes(family.clone(), humans))
        .route("/api/infra", get(rest::infra))
        .layer(Extension(rest::InfraFile(infra)))
        .route("/api/calendars", get(calendars::list))
        .route(
            "/api/calendars/online",
            human_only(put(calendars::set_online), humans).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/api/agenda", get(calendars::agenda))
        .layer(Extension(calendars::Calendars(Arc::new(
            options.calendars.clone(),
        ))))
        .route("/api/plan", get(plan::get).put(plan::put))
        .route(
            "/api/plan/images",
            upload(post(plan::upload), plan::MAX_IMAGE, humans),
        )
        .route("/api/plan/images/{name}", get(plan::image))
        .route("/api/mobile/register", post(phones::register))
        .route("/api/phones/{id}/report", post(phones::report))
        // The app's own update, and its Google sign-in handoff (appli.rs).
        .route("/api/phones/{id}/app", get(appli::latest))
        .route("/api/phones/{id}/app.apk", get(appli::apk))
        .route("/api/phones/handoff", post(appli::trade))
        .route("/api/mobile/handoff", get(appli::start))
        // Under /api/mobile: behind Cloudflare Access like the dashboard
        // (/api/phones is the phones' own way in, Access lets it through).
        .route("/api/mobile/phones", get(phones::list))
        // Torque's uploads carry the vehicle's token (Access lets
        // /api/torque through, like /api/phones).
        .route(
            "/api/torque/{token}",
            get(vehicles::torque)
                .post(vehicles::torque)
                .layer(DefaultBodyLimit::max(moli_vehicles::torque::MAX_LEN)),
        )
        .route("/api/vehicles", get(vehicles::list))
        // The car's own screen (same token, same Access bypass as Torque).
        .route("/api/car/{token}/dashboard", get(vehicles::dashboard))
        .route("/api/car/{token}/action/{id}", post(vehicles::action))
        .route("/api/mobile/phones/{id}", put(phones::assign))
        .route("/api/phones/{id}", axum::routing::delete(phones::remove))
        .route(
            "/api/integrations/tuya-cloud",
            get(integrations::tuya_cloud).put(integrations::set_tuya_cloud),
        )
        .route("/api/session/pin", put(rest::set_pin))
        .route(
            "/api/people",
            get(people_api::list).post(people_api::create),
        )
        .route(
            "/api/people/{id}",
            put(people_api::update).delete(people_api::remove),
        )
        .route(
            "/api/people/{id}/photo",
            get(photos::get)
                .put(photos::put)
                .delete(photos::delete)
                .layer(DefaultBodyLimit::max(photos::MAX)),
        )
        .route("/api/people/{id}/invite", post(people_api::invite))
        .route("/api/people/{id}/password", put(people_api::password))
        .route("/api/zones", put(people_api::zones))
        .route("/api/invitation", post(people_api::redeem))
        .route("/api/session/setup", post(rest::setup))
        .route("/api/machines/{id}", get(machines::view))
        .route("/api/machines/{id}/report", post(machines::report))
        .route("/api/machines/{id}/remote", post(machines::remote))
        .layer(Extension(machines::MachinesGate(options.machines.clone())))
        .layer(Extension(rest::SettingsFile(
            options
                .home_path
                .as_deref()
                .and_then(std::path::Path::parent)
                .map(|dir| dir.join("settings.json")),
        )))
}

/// Who is who: the human sessions (the code, its owners) and the Cloudflare
/// Access check.
fn people(
    hub: &Hub,
    options: &Options,
) -> (Arc<session::Sessions>, caller::Gate, Arc<people::People>) {
    let owners = options
        .access
        .as_ref()
        .map(|a| a.owners.as_slice())
        .unwrap_or_default();
    let humans = session::Sessions::new(hub.clone(), options.ui_pin.clone(), owners);
    let access = options.access.as_ref().map(access::Verifier::new);
    let persons = options.household.as_ref().map_or_else(
        || {
            let data_dir = options
                .home_path
                .as_deref()
                .and_then(std::path::Path::parent);
            Arc::new(people::People::open(hub.clone(), data_dir, owners))
        },
        |h| h.0.clone(),
    );
    persons.set_behind_access(options.access.is_some());
    let unreachable = persons.email_only_owners();
    if options.access.is_none() && unreachable > 0 {
        tracing::warn!(
            owners = unreachable,
            "owners with an e-mail but no password cannot sign in without [server.access]:              the house's code manages the people (invite them so they set a password)"
        );
    }
    // The phone of someone no longer of the house hears nothing more of it.
    if let Some(phones) = &options.phones {
        let persons = Arc::clone(&persons);
        phones.members(move |person| persons.get(person).is_some());
    }
    let gate = caller::Gate {
        access: access.map(Arc::new),
        demo: options.demo,
        people: persons.clone(),
        known_only: options.access.as_ref().is_some_and(|a| a.known_only),
        remote: Arc::new(options.remote.clone()),
        admin: (!options.demo).then(|| caller::AdminKeys {
            hub: hub.clone(),
            tries: Arc::new(limit::Limits::default()),
        }),
    };
    (Arc::new(humans), gate, persons)
}

/// The energy: its readings, its prices, its series.
fn energy_routes() -> Router<Hub> {
    Router::new()
        .route("/api/energy", get(rest::energy))
        .route("/api/energy/price", put(rest::set_energy_price))
        .route("/api/energy/prices", put(rest::set_energy_prices))
        .route("/api/energy/series", get(rest::energy_series))
}

/// The history of configuration changes and « Défaire » (`changes`).
fn changes_routes() -> Router<Hub> {
    Router::new()
        .route("/api/changes", get(changes::list))
        .route("/api/changes/{id}/undo", post(changes::undo_change))
        .route(
            "/api/changes/sessions/{session}/undo",
            post(changes::undo_session),
        )
        .route(
            "/api/changes/points/{id}/restore",
            post(changes::restore_point),
        )
}

/// Moli: the conversation, the voice, its history and its settings.
fn assistant_routes() -> Router<Hub> {
    Router::new()
        .route(
            "/api/assistant",
            get(assistant::status).post(assistant::turn),
        )
        // Voice (audio) and Home Assistant imports are the only big bodies.
        .route(
            "/api/assistant/listen",
            post(assistant::listen).layer(DefaultBodyLimit::max(BIG_BODY)),
        )
        .route("/api/assistant/stop", post(assistant::stop))
        .route("/api/assistant/speak", post(assistant::speak))
        .route("/api/assistant/exchanges", get(assistant::exchanges))
        .route("/api/assistant/recap", post(assistant::recap))
        .route(
            "/api/assistant/proposals/{id}",
            post(assistant::decide_proposal),
        )
        .route("/api/assistant/turns/{id}/undo", post(assistant::undo_turn))
        .route(
            "/api/assistant/turns/{id}/choices",
            get(assistant::turn_choices),
        )
        .route(
            "/api/assistant/turns/{id}/correct",
            post(assistant::correct_turn),
        )
        .route("/api/assistant/rules", get(assistant::list_rules))
        .route(
            "/api/assistant/rules/{id}",
            put(assistant::switch_rule).delete(assistant::delete_rule),
        )
        .route("/api/assistant/recording", put(assistant::set_recording))
        .route(
            "/api/assistant/recordings/{name}",
            get(assistant::recording),
        )
        .route("/api/voice/{name}", get(assistant::satellite_voice))
        .route(
            "/api/assistant/settings",
            get(assistant::settings).put(assistant::set_settings),
        )
        .route("/api/assistant/key", put(assistant::set_key))
        .route(
            "/api/assistant/mascot",
            get(assistant::mascot_appearance).put(assistant::set_mascot_appearance),
        )
        .route(
            "/api/assistant/mascot/action",
            post(assistant::mascot_action),
        )
}

fn integration_routes(humans: &Arc<session::Sessions>, options: &Options) -> Router<Hub> {
    Router::new()
        .route(
            "/api/integrations/airzone/discover",
            upload(post(airzone_setup::discover), 1024, humans),
        )
        .route(
            "/api/integrations/airzone/probe",
            upload(post(airzone_setup::probe), 2048, humans),
        )
        .route(
            "/api/integrations/airzone",
            upload(post(airzone_setup::install), 2048, humans).get(airzone_setup::list),
        )
        .route(
            "/api/integrations/airzone/{instance}/probe",
            upload(post(airzone_setup::probe_update), 2048, humans),
        )
        .route(
            "/api/integrations/airzone/{instance}",
            upload(put(airzone_setup::update), 2048, humans),
        )
        .route(
            "/api/integrations/airzone/{instance}/withdraw",
            upload(post(airzone_setup::withdraw), 1024, humans),
        )
        .route(
            "/api/integrations/airzone/{instance}/mode",
            upload(post(airzone_setup::set_mode), 1024, humans),
        )
        .route(
            "/api/integrations/devices/probe",
            upload(post(device_setup::probe), 1024, humans),
        )
        .route(
            "/api/integrations/devices",
            upload(post(device_setup::install), 2048, humans),
        )
        .route(
            "/api/integrations/matter/pairings",
            upload(post(matter_pairing::start), 4096, humans),
        )
        .route(
            "/api/integrations/matter/pairings/{id}",
            upload(
                post(matter_pairing::round).delete(matter_pairing::cancel),
                64 * 1024,
                humans,
            ),
        )
        .route(
            "/api/integrations/tesla/{instance}",
            get(tesla_setup::status),
        )
        .route(
            "/api/integrations/tesla/{instance}/sign-in",
            // The pasted callback address can be long (percent-encoded URL,
            // capped at the point's 4000-char text limit).
            upload(post(tesla_setup::sign_in), 4096, humans),
        )
        .route(
            "/api/integrations/tesla/{instance}/sign-out",
            upload(post(tesla_setup::sign_out), 1024, humans),
        )
        .route("/api/integrations/matter/nodes", get(matter_admin::nodes))
        .route(
            "/api/integrations/matter/nodes/{node_id}/fabrics",
            get(matter_admin::fabrics),
        )
        .route(
            "/api/integrations/matter/nodes/{node_id}/forget",
            upload(post(matter_admin::forget), 1024, humans),
        )
        .route(
            "/api/integrations/matter/nodes/{node_id}/fabrics/{fabric_index}/remove",
            upload(post(matter_admin::remove_fabric), 1024, humans),
        )
        .merge(overkiz::routes())
        .layer(Extension(Arc::new(matter_pairing::Pairings::default())))
        .layer(Extension(device_setup::Setup(options.device_setup.clone())))
        .layer(Extension(airzone_setup::Setup(
            options.airzone_setup.clone(),
        )))
        .layer(Extension(overkiz::Configured(Arc::new(
            options.overkiz_cloud.clone(),
        ))))
}

/// One book for the pages and the agents: two would lose each other's
/// changes.
fn family_book(data_dir: Option<&std::path::Path>, options: &Options) -> Arc<family::Family> {
    Arc::new(family::Family::open(data_dir, options.timezone.as_deref()))
}

pub fn router(hub: Hub, shutdown: CancellationToken, options: &Options) -> Router {
    // The house's data folder, next to home.json.
    let data_dir = options
        .home_path
        .as_deref()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf);
    let allowed = allowed_hosts(options);
    let (humans, gate, persons) = people(&hub, options);
    let family = family_book(data_dir.as_deref(), options);
    // Moli adds people through the same household the screens use.
    if let (Some(moli), Some(household)) = (&options.assistant, &options.household) {
        moli.set_directory(household.directory());
    }
    Router::new()
        .route("/api/health", get(rest::health))
        .merge(integration_routes(&humans, options))
        .merge(device_routes())
        .route("/api/media/{name}", get(rest::media))
        .route("/api/command", post(rest::command))
        .route("/api/ambiances", get(rest::ambiances))
        .route("/api/ambiance", post(rest::ambiance))
        .route("/api/labels/{id}", put(rest::set_label))
        .route("/api/labels/{id}/points/{key}", put(rest::set_point_label))
        .route("/api/journal", get(rest::journal))
        .route("/api/approvals", get(rest::approvals))
        .route("/api/approvals/{id}", post(rest::decide))
        .route(
            "/api/session",
            get(rest::session).post(rest::login).delete(rest::logout),
        )
        .route("/api/history", get(rest::history))
        .route("/api/bench", get(rest::bench))
        .route("/api/home", get(rest::home))
        .merge(house_routes(&humans, options, &family))
        .route("/api/system", get(system::system))
        .merge(energy_routes())
        .merge(assistant_routes())
        .route(
            "/api/automations",
            get(automations::list).post(automations::create),
        )
        .route("/api/automations/check", post(automations::check))
        .route("/api/automations/draft", post(automations::draft))
        .route(
            "/api/automations/import",
            upload(post(automations::import), BIG_BODY, &humans),
        )
        .route("/api/automations/runs", get(automations::runs))
        .route("/api/automations/live", get(automations::live))
        .route(
            "/api/automations/{id}",
            get(automations::get)
                .put(automations::update)
                .delete(automations::delete),
        )
        .route("/api/automations/{id}/approve", post(automations::approve))
        .route("/api/automations/{id}/enabled", post(automations::enabled))
        .route("/api/automations/{id}/run", post(automations::run))
        .route("/api/automations/{id}/test", post(automations::test))
        .route("/api/automations/{id}/restore", post(automations::restore))
        .merge(changes_routes())
        .route("/api/events", get(sse::events))
        .merge(connector_routes(&hub, options, &persons, &family, &humans))
        .nest_service(
            "/mcp",
            mcp::service(&hub, options, &persons, &family, mcp::Route::Full),
        )
        // Reads only: what an agent plugged in to look cannot change.
        .nest_service(
            "/mcp/readonly",
            mcp::service(&hub, options, &persons, &family, mcp::Route::ReadOnly),
        )
        .fallback(assets::serve)
        .layer(Extension(shutdown))
        .layer(Extension(sse::Streams::default()))
        .layer(Extension(rest::Recorded(options.history.clone())))
        .layer(Extension(rest::BenchFile(options.bench_path.clone())))
        .layer(Extension(system::HouseZone(options.timezone.clone())))
        .layer(Extension(rest::HomeFile(options.home_path.clone())))
        .layer(Extension(plan::PlanDir(data_dir.clone())))
        .layer(Extension(rest::Metered(options.energy.clone())))
        .layer(Extension(assistant::Moli(options.assistant.clone())))
        .layer(Extension(automations::Autos(options.automations.clone())))
        .layer(Extension(phones::PhonesGate(options.phones.clone())))
        .layer(Extension(vehicles::VehiclesGate(
            options.vehicles.clone(),
            Arc::default(),
        )))
        .layer(Extension(appli::AppDir(data_dir)))
        .layer(Extension(Arc::new(appli::Handoffs::default())))
        .layer(Extension(humans))
        .layer(Extension(persons))
        .layer(DefaultBodyLimit::max(BODY))
        .layer(middleware::from_fn_with_state(
            Arc::new(limit::Limits::default()),
            limit::check,
        ))
        .layer(middleware::from_fn_with_state(gate, caller::identify))
        .layer(middleware::from_fn_with_state(allowed, guard::check))
        .layer(compression())
        .layer(middleware::from_fn(guard::headers))
        .with_state(hub)
}

/// The hosts the house is called by; the assistants call it by the
/// connector's own.
fn allowed_hosts(options: &Options) -> guard::AllowedHosts {
    let mut hosts = options.allowed_hosts.clone();
    hosts.extend(options.connector.as_ref().and_then(ConnectorOptions::host));
    guard::AllowedHosts::new(&hosts)
}

/// The remote connector (`[mcp.remote]`, connector.rs): its OAuth, its MCP
/// (one service per scope), its page. Without the section, each answers 404.
fn connector_routes(
    hub: &Hub,
    options: &Options,
    persons: &Arc<people::People>,
    family: &Arc<family::Family>,
    humans: &Arc<session::Sessions>,
) -> Router<Hub> {
    // A demo house has no remote connector: nothing of it is anyone's.
    let remote = options
        .connector
        .clone()
        .filter(|_| !options.demo)
        .and_then(|o| connector::Connectors::open(hub.clone(), persons.clone(), o))
        .map(Arc::new);
    if let Some(c) = &remote {
        c.watch();
    }
    let connector_mcp = remote.as_ref().map(|c| {
        Arc::new(connector::Level::ALL.map(|level| {
            mcp::service(
                hub,
                options,
                persons,
                family,
                mcp::Route::Connector {
                    scope: level.scope(),
                    cameras: c.options.cameras,
                    history_sql: c.options.history_sql,
                },
            )
        }))
    });
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(connector_http::resource_metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource/connector/mcp",
            get(connector_http::resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(connector_http::server_metadata),
        )
        .route("/oauth/register", post(connector_http::register))
        .route("/oauth/authorize", get(connector_http::authorize))
        .route("/oauth/token", post(connector_http::token))
        .route("/connector/mcp", post(connector_http::mcp))
        .route(
            "/api/connectors",
            get(connector_http::list).delete(connector_http::revoke_all),
        )
        .route(
            "/api/connectors/claim",
            human_only(post(connector_http::claim), humans),
        )
        .route("/api/connectors/suspended", put(connector_http::suspend))
        .route("/api/connectors/{id}", delete(connector_http::revoke))
        .layer(Extension(connector_http::Remote(remote)))
        .layer(Extension(connector_http::Mcp(connector_mcp)))
}

/// Answers compressed, never audio: it hardly shrinks, and a voice streamed
/// while it is made would wait for the compressor's buffer.
fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::const_new("audio/")))
}
