//! `moli.toml`. Contains no secret: credentials are referenced by the name of
//! the environment variable that holds them.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use moli_runtime::guard::{GuardPolicy, QuietHours};
use serde::Deserialize;

/// The configuration written at a new house's first start.
const STARTER: &str = r#"# Moli OS : la configuration de cette maison, créée au premier démarrage.
# Aucun secret ici, jamais : ils vont dans le coffre chiffré (`moli-os secrets set`).
# Exemple complet et commenté : moli.example.toml ; guide : docs/components/installation.md.

[server]
data_dir = {data_dir}
# Les noms par lesquels on joint Moli (garde contre le rebinding DNS) ; une
# adresse IP tapée telle quelle marche toujours.
# allowed_hosts = ["moli.local"]
# Le fuseau de la maison (automatismes, énergie, heures calmes, Moli). Sans lui,
# celui du système, souvent UTC dans un conteneur.
# timezone = "Europe/Paris"

# Les appareils : un bloc [[driver]] par intégration (integrations/<nom>/onboarding.md),
# puis redémarrer Moli. Par exemple, Zigbee par un Zigbee2MQTT existant :
# [[driver]]
# id = "z2m"
# kind = "z2m"
#
# [driver.options]
# host = "192.168.1.x"
# port = 1883
# base_topic = "zigbee2mqtt"
"#;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Startup provenance: only accepted registry entries may become managed.
    #[serde(skip)]
    pub(crate) managed_airzone: Option<crate::managed_airzone::Registry>,
    #[serde(default)]
    pub server: Server,
    #[serde(default, rename = "driver")]
    pub drivers: Vec<DriverConfig>,
    #[serde(default)]
    pub guard: GuardConfig,
    /// What agents reach over MCP. Edited by humans only, like `[guard]`.
    #[serde(default)]
    pub mcp: McpConfig,
    /// Energy meters and tariff (absent: no energy tracking).
    #[serde(default)]
    pub energy: Option<moli_energy::Config>,
    /// Light fixtures: bulbs and the relay that feeds them, as one light
    /// (D12). Moli runs them as instance `lumieres`.
    #[serde(default, rename = "fixture")]
    pub fixtures: Vec<moli_lights::Fixture>,
    /// The weather outside (#210): the stations, then the forecast, as one
    /// device. Moli runs it as instance `dehors` (absent: nothing changes).
    #[serde(default)]
    pub outdoor: Option<moli_outdoor::Config>,
    /// The façades the sun may be on (#258), on `dehors:soleil`: their
    /// incidence and whether the sun is on each (absent: the sun only).
    #[serde(default)]
    pub sun: Option<moli_outdoor::sun::Config>,
    /// Scenes: lights of several rooms set to a look in one gesture. Moli
    /// runs them (and the rhythm) as instance `scenes`.
    #[serde(default, rename = "scene")]
    pub scenes: Vec<moli_scenes::Scene>,
    /// The rhythm of the day: the white and the level lights take by the hour.
    #[serde(default)]
    pub rhythm: Option<moli_scenes::Rhythm>,
    /// Heating: a room's own thermostat on the room's sensor, correcting its
    /// valves' setpoints, with a weekly schedule. Moli runs the rooms as
    /// instance `chauffage`.
    #[serde(default)]
    pub heating: Vec<moli_heating::Room>,
    /// The house's heating programmes, `chauffage:maison` (absent: one week
    /// per room, no house device).
    #[serde(default)]
    pub heating_house: Option<moli_heating::House>,
    /// The heat sources (a boiler's relay…) the rooms start, each its
    /// device `chauffage:<id>`.
    #[serde(default, rename = "heating_source")]
    pub heating_sources: Vec<moli_heating::Source>,
    /// The home's own assistant (absent: no conversation in the dashboard).
    /// Its API key: `moli-os secrets set assistant api_key`.
    #[serde(default)]
    pub assistant: Option<moli_assistant::Config>,
    /// Automations: the house's position (sunrise, sunset).
    #[serde(default)]
    pub automations: moli_automation::Config,
    /// The pantry, « Le Cellier » (absent: no shopping list). `[pantry]`,
    /// even empty, switches it on; never in a demo house.
    #[serde(default)]
    pub pantry: Option<moli_pantry::Config>,
    /// The house's time zone, resolved once and given to every section.
    #[serde(skip)]
    pub zone: crate::timezone::Zone,
}

/// What agents reach over MCP. Edited by humans only: no surface can
/// change it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    /// Tools switched off, on `/mcp` as on `/mcp/readonly`: neither listed
    /// nor callable (e.g. `["camera_snapshot"]`: no camera image leaves
    /// through an agent).
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    /// What an admin key (`moli-os admin-key`) may do beyond the default.
    #[serde(default)]
    pub admin: McpAdminConfig,
    /// The remote connector: an assistant (Claude, ChatGPT…) reaches the
    /// house from the Internet with a grant a person gives in the dashboard.
    /// Absent: off.
    #[serde(default)]
    pub remote: Option<McpRemoteConfig>,
}

/// `[mcp.remote]` (docs/components/connecteur.md).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpRemoteConfig {
    /// The connector's public address, `https://<host>/connector/mcp`,
    /// behind the house's tunnel or proxy. Its host is allowed.
    pub url: String,
    /// The longest grant a person may give, in days.
    #[serde(default = "McpRemoteConfig::default_max_days")]
    pub max_days: u32,
    /// More hosts an assistant may be sent back to after a grant
    /// (`claude.ai` and `chatgpt.com` always may).
    #[serde(default)]
    pub redirect_hosts: Vec<String>,
    /// `camera_snapshot` on the connector: the image leaves for the
    /// assistant's provider (protected rooms stay refused).
    #[serde(default)]
    pub cameras: bool,
    /// `history_sql` on the connector: all the history, without the rooms'
    /// filter.
    #[serde(default)]
    pub history_sql: bool,
}

impl McpRemoteConfig {
    fn default_max_days() -> u32 {
        365
    }

    /// As the API takes it.
    #[must_use]
    pub fn options(&self) -> moli_api::ConnectorOptions {
        moli_api::ConnectorOptions {
            url: self.url.trim().to_owned(),
            max_days: self.max_days,
            redirect_hosts: self.redirect_hosts.clone(),
            cameras: self.cameras,
            history_sql: self.history_sql,
        }
    }
}

/// `[mcp.admin]`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpAdminConfig {
    /// The admin agent may approve a held order that opens a lock, a
    /// garage door or a gate. Off by default: a person approves those.
    #[serde(default)]
    pub openings: bool,
}

impl McpConfig {
    /// The tools to switch off, each one checked: a misspelt name would
    /// switch nothing off and look like a guard.
    pub fn disabled_tools(&self) -> anyhow::Result<Vec<String>> {
        let known = moli_api::mcp_tool_names();
        for name in &self.disabled_tools {
            if !known.contains(name) {
                bail!(
                    "[mcp] disabled_tools: no tool {name:?} (tools: {})",
                    known.join(", ")
                );
            }
        }
        Ok(self.disabled_tools.clone())
    }

    /// `[mcp.remote]`, as the API takes it.
    pub fn connector(&self) -> Option<moli_api::ConnectorOptions> {
        self.remote.as_ref().map(McpRemoteConfig::options)
    }
}

/// Where and when agents need a human's approval. Edited by humans only:
/// no surface can change it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuardConfig {
    #[serde(default)]
    pub protected_rooms: Vec<String>,
    /// Devices (ids) needing approval whatever their room.
    #[serde(default)]
    pub protected_devices: Vec<String>,
    /// Values (`"<device>/<key>"`) only a person with the code writes: an
    /// agent, Moli or the dashboard without a code asks.
    #[serde(default)]
    pub protected_points: Vec<String>,
    #[serde(default)]
    pub quiet_hours: Option<QuietHoursConfig>,
    /// Devices with no known room need approval too.
    #[serde(default)]
    pub protect_unassigned: bool,
    /// `"trusted"` (default): the household commands from the dashboard
    /// without a code; `"pin"`: only a PIN session does, and every other
    /// order (agents, scripts, the CLI) waits for one.
    #[serde(default)]
    pub dashboard: moli_runtime::guard::Dashboard,
    /// Orders that want the code each time, even from an open session:
    /// `[[guard.code_each_time]] point = "alarme:maison/mode", values = ["off"]`.
    #[serde(default)]
    pub code_each_time: Vec<moli_runtime::guard::CodeEachTime>,
    /// Orders agents may give themselves on a point kept for a person:
    /// `[[guard.agents_may]] point = "alarme:maison/mode", values = ["home", "night"]`.
    #[serde(default)]
    pub agents_may: Vec<moli_runtime::guard::PointValues>,
    /// A light switched on or off by voice, from a physical satellite, is
    /// judged as the household's: quiet hours no longer hold it (protected
    /// rooms and devices, `pin` and the code each time still do). Off by default.
    #[serde(default)]
    pub voice_lights: bool,
    /// Cameras of protected rooms (or protected devices) whose image an
    /// automation may attach to a message: `notify_images = ["frigate:garage"]`.
    /// Written here only, by a person.
    #[serde(default)]
    pub notify_images: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuietHoursConfig {
    /// `"21:00"`
    pub from: String,
    /// `"07:30"` (may be earlier than `from`: the window crosses midnight)
    pub to: String,
    /// The house's (`[server] timezone`). Written here, it must agree.
    #[serde(default)]
    pub timezone: Option<String>,
    /// Rooms concerned; empty or absent = the whole home.
    #[serde(default)]
    pub rooms: Vec<String>,
}

impl GuardConfig {
    pub fn policy(&self) -> anyhow::Result<GuardPolicy> {
        let quiet_hours = match &self.quiet_hours {
            Some(q) => {
                // Given the house's when the configuration is read: never guessed here.
                let timezone = q
                    .timezone
                    .as_deref()
                    .context("[guard.quiet_hours] no time zone: write [server] timezone")?;
                Some(
                    QuietHours::parse(&q.from, &q.to, timezone, q.rooms.clone())
                        .map_err(|e| anyhow::anyhow!("[guard.quiet_hours] {e}"))?,
                )
            }
            None => None,
        };
        for camera in &self.notify_images {
            let camera = camera.trim();
            anyhow::ensure!(
                camera
                    .split_once(':')
                    .is_some_and(|(i, d)| !i.is_empty() && !d.is_empty())
                    && !camera.contains('/'),
                "[guard] notify_images: {camera:?} is not a device id (\"<instance>:<id>\", a camera)"
            );
        }
        for point in &self.protected_points {
            anyhow::ensure!(
                moli_core::PointId::from(point.trim()).split().is_some(),
                "[guard] protected_points: {point:?} is not \"<device>/<key>\""
            );
        }
        Ok(GuardPolicy {
            protected_rooms: self.protected_rooms.clone(),
            protected_devices: self.protected_devices.clone(),
            protected_points: self
                .protected_points
                .iter()
                .map(|p| p.trim().to_owned())
                .collect(),
            quiet_hours,
            protect_unassigned: self.protect_unassigned,
            dashboard: self.dashboard,
            code_each_time: self.code_each_time.clone(),
            agents_may: self.agents_may.clone(),
            voice_lights: self.voice_lights,
            notify_images: self
                .notify_images
                .iter()
                .map(|c| c.trim().to_owned())
                .collect(),
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default = "default_workers")]
    pub worker_threads: usize,
    /// Names/IPs this instance is reached by, besides localhost
    /// (DNS-rebinding guard on every surface).
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Days of history kept (0 = no history).
    #[serde(default = "default_history_days")]
    pub history_days: u32,
    /// Points kept for ever as hourly statistics (average, lowest,
    /// highest), long after their changes are pruned: the outside
    /// temperature, to compare a winter with the last ones.
    #[serde(default)]
    pub history_hourly: Vec<String>,
    /// The Cloudflare Access application in front of the tunnel (absent:
    /// nobody coming through Cloudflare is recognized).
    #[serde(default)]
    pub access: Option<moli_api::AccessConfig>,
    /// The ways in from outside the house: VPN subnets, reverse proxies
    /// (docs/SECURITY-MODEL.md). Nothing declared: as before.
    #[serde(default)]
    pub remote: moli_api::RemoteConfig,
    /// The house's time zone (IANA): when automations fire, where energy
    /// days are cut, the assistant's clock, the quiet hours. Absent: the
    /// system's, named at start (in a container, usually UTC).
    #[serde(default)]
    pub timezone: Option<String>,
    /// The house's language (`locales/<language>/`): its words, its
    /// assistant, its dashboard. The one chosen at the installation wins.
    #[serde(default = "default_language")]
    pub language: String,
    /// A demo house, with demo devices only (`kind = "demo"`): anyone who
    /// reaches it is let in. Refused with any real driver.
    #[serde(default)]
    pub demo: bool,
    /// A demo house's starting point (home, plan, automations…): at every
    /// start, its data directory is emptied and filled from here, and a
    /// made-up energy past is filed. Only with `demo = true`.
    #[serde(default)]
    pub demo_seed: Option<PathBuf>,
    /// A mirror of a house that runs elsewhere: it reads every device, keeps
    /// its history and runs its automations, but sends no order, so that
    /// both can be compared without the house acting twice. Each order is
    /// journaled, refused as « mirror ». Drivers that hold the only
    /// connection a device allows, or a bot's only listener (Telegram), are
    /// left out of its configuration.
    #[serde(default)]
    pub mirror: bool,
    /// Devices (ids) a mirror still commands, on purpose (one speaker to try
    /// announcements on): `mirror_except = ["alexa:G0…"]`.
    #[serde(default)]
    pub mirror_except: Vec<String>,
}

fn default_language() -> String {
    moli_i18n::FALLBACK.to_owned()
}

fn default_history_days() -> u32 {
    30
}

impl Default for Server {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            data_dir: default_data_dir(),
            worker_threads: default_workers(),
            allowed_hosts: Vec::new(),
            history_days: default_history_days(),
            history_hourly: Vec::new(),
            access: None,
            remote: moli_api::RemoteConfig::default(),
            timezone: None,
            language: default_language(),
            demo: false,
            demo_seed: None,
            mirror: false,
            mirror_except: Vec::new(),
        }
    }
}

fn default_listen() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 8790))
}
fn default_data_dir() -> PathBuf {
    PathBuf::from("data")
}
fn default_workers() -> usize {
    2
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriverConfig {
    /// Instance id: prefix of every device id it publishes. Never rename it.
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default = "empty_table")]
    pub options: toml::Value,
}

fn empty_table() -> toml::Value {
    toml::Value::Table(toml::Table::new())
}

/// Names owned by built-in services, never available to a configured driver.
pub(crate) fn reserved_instance(id: &str) -> bool {
    [
        moli_runtime::CORE_NAMESPACE,
        "assistant",
        "automations",
        moli_energy::points::INSTANCE,
        moli_energy::load::INSTANCE,
        moli_lights::INSTANCE,
        moli_outdoor::INSTANCE,
        moli_scenes::INSTANCE,
        moli_heating::INSTANCE,
        moli_api::PEOPLE_INSTANCE,
    ]
    .contains(&id)
}

impl Config {
    /// A new house has no configuration yet: a minimal one (no driver, data
    /// next to it) is written there and used. When it cannot be written, the
    /// same settings are used anyway, in memory.
    pub fn starter(path: &Path) -> anyhow::Result<Self> {
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let data_dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let text = STARTER.replace(
            "{data_dir}",
            &toml::Value::String(data_dir.display().to_string()).to_string(),
        );
        let written = std::fs::create_dir_all(dir).and_then(|()| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        });
        match written {
            Ok(()) => {
                tracing::info!(
                    path = %path.display(),
                    "{}",
                    moli_i18n::tr!("serveur.config.depart_ecrite")
                );
            }
            Err(e) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "{}",
                    moli_i18n::tr!("serveur.config.depart_non_ecrite")
                );
            }
        }
        let mut config = Self::parse(&text).context("starter configuration")?;
        crate::managed_airzone::load_into(&mut config)?;
        config.check()?;
        Ok(config)
    }

    /// Backup/restore must remain usable when the managed registry is damaged.
    /// Load the hand-written configuration without reading that registry.
    pub fn load_for_recovery(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let mut config =
            Self::parse(&text).with_context(|| format!("invalid {}", path.display()))?;
        config.beside(path.parent().unwrap_or(Path::new(".")));
        config.check()?;
        Ok(config)
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let mut config = Self::load_for_recovery(path)?;
        crate::managed_airzone::load_into(&mut config)?;
        config.check()?;
        Ok(config)
    }

    /// What would open the house wider than it says (I6).
    fn check_remote(&self) -> anyhow::Result<()> {
        self.server.remote.check().map_err(|e| anyhow::anyhow!(e))?;
        // The tunnel (cloudflared) and a declared proxy cannot both be on
        // 127.0.0.1: Moli could not tell their requests apart.
        if self.server.access.is_some()
            && self
                .server
                .remote
                .proxies
                .iter()
                .any(|p| p.to_canonical().is_loopback())
        {
            bail!(
                "[server.access] (cloudflared) and a [server.remote] proxy are both on 127.0.0.1: put the proxy on another address of this machine or of the home network"
            );
        }
        Ok(())
    }

    /// What is allowed but worth a second look: shown at start and by
    /// `moli-os check-config`.
    pub fn warnings(&self) -> Vec<String> {
        // Moli never means to listen on the Internet itself (I9): a public
        // address is signalled (an IPv6 global address is common behind the
        // box's firewall); 0.0.0.0 is the machine's, behind its firewall.
        let listen = self.server.listen.ip().to_canonical();
        if listen.is_unspecified() || listen.is_loopback() || moli_api::Net::is_home_address(listen)
        {
            return Vec::new();
        }
        vec![format!(
            "[server] listen = {}: a public address; Moli is meant to listen on this machine or the home network, behind the firewall (see [server.remote])",
            self.server.listen
        )]
    }

    /// The configuration, its time zone resolved and given to every
    /// section that reads one (see `timezone`).
    fn parse(text: &str) -> anyhow::Result<Self> {
        let sections = crate::timezone::written(&toml::from_str(text)?)?;
        let mut config: Self = toml::from_str(text)?;
        config.zone = crate::timezone::settle(
            config.server.timezone.as_deref(),
            &sections,
            crate::timezone::system,
        )?;
        let zone = config.zone.name.clone();
        config.automations.timezone.clone_from(&zone);
        if let Some(energy) = &mut config.energy {
            energy.timezone.clone_from(&zone);
        }
        if let Some(assistant) = &mut config.assistant {
            assistant.timezone.clone_from(&zone);
        }
        if let Some(pantry) = &mut config.pantry {
            pantry.timezone.clone_from(&zone);
        }
        if let Some(quiet) = &mut config.guard.quiet_hours {
            quiet.timezone = Some(zone);
        }
        Ok(config)
    }

    /// A demo's files (its devices, its seed) are found next to its
    /// configuration, wherever Moli is started from.
    fn beside(&mut self, dir: &Path) {
        let near = |p: &Path| {
            if p.is_relative() {
                dir.join(p)
            } else {
                p.to_path_buf()
            }
        };
        if let Some(seed) = &self.server.demo_seed {
            self.server.demo_seed = Some(near(seed));
        }
        for driver in self.drivers.iter_mut().filter(|d| d.kind == "demo") {
            if let Some(toml::Value::String(f)) = driver.options.get_mut("fixture") {
                *f = near(Path::new(f.as_str())).to_string_lossy().into_owned();
            }
        }
    }

    fn check(&self) -> anyhow::Result<()> {
        self.mcp.disabled_tools()?;
        if let Some(remote) = &self.mcp.remote {
            remote.options().check().map_err(anyhow::Error::msg)?;
        }
        if !moli_i18n::languages().contains(&self.server.language.as_str()) {
            bail!(
                "[server] language = {:?}: Moli speaks {}",
                self.server.language,
                moli_i18n::languages().join(", ")
            );
        }
        if let Some(bad) = self
            .server
            .history_hourly
            .iter()
            .find(|p| moli_core::PointId::from(p.as_str()).split().is_none())
        {
            bail!("[server] history_hourly: {bad:?} is not a point (« device/key »)");
        }
        if self.server.demo_seed.is_some() && !self.server.demo {
            bail!("[server] demo_seed is for a demo house only (demo = true)");
        }
        // A demo is opened to anyone: nothing real may sit behind it.
        if self.server.demo
            && let Some(real) = self
                .drivers
                .iter()
                .find(|d| !["demo", "helpers"].contains(&d.kind.as_str()))
        {
            bail!(
                "[server] demo = true opens the house to anyone: driver {:?} (kind {:?}) is real, only demo and helpers drivers are allowed",
                real.id,
                real.kind
            );
        }
        let mut seen = std::collections::HashSet::new();
        if self.drivers.iter().filter(|d| d.kind == "vehicles").count() > 1 {
            bail!("one vehicles driver at most: its vehicles share one gateway and garage book");
        }
        for driver in &self.drivers {
            if driver.id.is_empty() || driver.id.contains([':', '/']) {
                bail!(
                    "driver id {:?} must be non-empty and contain neither ':' nor '/'",
                    driver.id
                );
            }
            // `assistant` holds the assistant's key in the secret store;
            // `energie` is the « Énergie » device Moli runs itself.
            if reserved_instance(&driver.id) {
                bail!("driver id {:?} is reserved", driver.id);
            }
            if !seen.insert(&driver.id) {
                bail!("duplicate driver id {:?}", driver.id);
            }
        }
        self.check_remote()?;
        if self.server.worker_threads == 0 {
            bail!("worker_threads must be ≥ 1");
        }
        let guard = self.guard.policy()?;
        if let Some(energy) = &self.energy {
            energy
                .check()
                .map_err(|e| anyhow::anyhow!("[energy] {e}"))?;
            // A driven load switches on its own, in the house's name: never
            // a point whose orders want the code each time.
            for load in &energy.loads {
                if guard.code_each_time_on(&load.switch) {
                    bail!(
                        "[[energy.load]] {:?}: {} wants the code each time \
                         ([[guard.code_each_time]]); a load cannot switch it",
                        load.id,
                        load.switch
                    );
                }
            }
        }
        // A scene runs on a gesture that typed no code (a button, a page, an
        // agent): it never carries an order that wants it each time.
        for scene in &self.scenes {
            for order in &scene.orders {
                if guard.code_each_time(&order.point, &order.value.value()) {
                    bail!(
                        "[[scene]] {:?}: the order on {} wants the code each time \
                         ([[guard.code_each_time]]); a scene cannot carry it",
                        scene.id,
                        order.point
                    );
                }
            }
        }
        moli_lights::check(&self.fixtures).map_err(|e| anyhow::anyhow!("[[fixture]] {e}"))?;
        if let Some(outdoor) = &self.outdoor {
            moli_outdoor::check(outdoor).map_err(|e| anyhow::anyhow!("[outdoor] {e}"))?;
        }
        if let Some(sun) = &self.sun {
            moli_outdoor::sun::check(sun).map_err(|e| anyhow::anyhow!("[sun] {e}"))?;
        }
        moli_scenes::check(&self.scenes, self.rhythm.as_ref())
            .map_err(|e| anyhow::anyhow!("[[scene]] {e}"))?;
        self.check_heating(&guard)
    }

    fn check_heating(&self, guard: &GuardPolicy) -> anyhow::Result<()> {
        moli_heating::check(&self.heating).map_err(|e| anyhow::anyhow!("[[heating]] {e}"))?;
        if let Some(house) = &self.heating_house {
            moli_heating::house::check(house, &self.heating)?;
            // Anyone may write a helper: an agent would empty the house
            // without the guard looking at its rooms. The heating also
            // refuses any writable point once its driver says so.
            if let Some(away) = &house.away
                && let Some(helpers) = self
                    .drivers
                    .iter()
                    .find(|d| d.kind == "helpers" && away.starts_with(&format!("{}:", d.id)))
            {
                bail!(
                    "[heating_house] away {away:?} is a helper of {:?}, which anyone may write: \
                     the absence wants a read-only point (personnes:…/everyone_away)",
                    helpers.id
                );
            }
        }
        moli_heating::source::check(
            &self.heating_sources,
            &self.heating,
            self.heating_house.as_ref(),
        )
        .map_err(|e| anyhow::anyhow!("[[heating_source]] {e}"))?;
        for source in &self.heating_sources {
            if guard.code_each_time_on(&source.switch) {
                bail!(
                    "[[heating_source]] {:?}: {} wants the code each time \
                     ([[guard.code_each_time]]); the heating cannot switch it",
                    source.id,
                    source.switch
                );
            }
        }
        // The heating writes its valves by itself, with no code typed.
        for room in &self.heating {
            for valve in &room.valves {
                if guard.code_each_time_on(valve) {
                    bail!(
                        "[[heating]] {:?}: {} wants the code each time \
                         ([[guard.code_each_time]]); the heating cannot write it",
                        room.id,
                        valve
                    );
                }
            }
        }
        self.check_openings()
    }

    /// A contact is a reading: a writable one would let anyone who may
    /// write it cut a room's heating, guard or not. A helper always is;
    /// other drivers' points are checked by the heating once they run.
    fn check_openings(&self) -> anyhow::Result<()> {
        let helpers: Vec<&str> = self
            .drivers
            .iter()
            .filter(|d| d.kind == "helpers")
            .map(|d| d.id.as_str())
            .collect();
        for room in &self.heating {
            for opening in &room.openings {
                if helpers
                    .iter()
                    .any(|h| opening.split_once(':').is_some_and(|(i, _)| i == *h))
                {
                    bail!(
                        "[[heating]] {:?}: opening {} is a helper, writable; \
                         a contact must be a reading",
                        room.id,
                        opening
                    );
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vehicles_have_one_gateway_and_book() {
        let text = "[[driver]]\nid='cars'\nkind='vehicles'\n";
        let one: Config = toml::from_str(text).unwrap();
        one.check().unwrap();
        let two: Config =
            toml::from_str(&format!("{text}[[driver]]\nid='other'\nkind='vehicles'\n")).unwrap();
        assert!(
            two.check()
                .unwrap_err()
                .to_string()
                .contains("one vehicles driver")
        );
    }

    #[test]
    fn an_admin_key_opens_nothing_unless_the_house_says_so() {
        let config: Config = toml::from_str("[mcp]\n").unwrap();
        assert!(!config.mcp.admin.openings);
        let config: Config = toml::from_str("[mcp.admin]\nopenings = true\n").unwrap();
        assert!(config.mcp.admin.openings);
        assert!(toml::from_str::<Config>("[mcp.admin]\nopening = true\n").is_err());
    }

    #[test]
    fn the_remote_connector_is_off_unless_declared_and_its_url_is_checked() {
        let config: Config = toml::from_str(
            "[mcp]
",
        )
        .unwrap();
        assert!(config.mcp.remote.is_none());
        let config: Config = toml::from_str(
            "[mcp.remote]
url = \"https://maison.example/connector/mcp\"
",
        )
        .unwrap();
        config.check().unwrap();
        let remote = config.mcp.remote.as_ref().unwrap().options();
        assert_eq!(remote.max_days, 365);
        assert!(!remote.cameras && !remote.history_sql);
        for wrong in [
            "url = \"http://maison.example/connector/mcp\"",
            "url = \"https://maison.example/mcp\"",
            "url = \"https://maison.example/connector/mcp\"
max_days = 0",
            "url = \"https://maison.example/connector/mcp\"
redirect_hosts = [\"https://x\"]",
        ] {
            let config: Config = toml::from_str(&format!(
                "[mcp.remote]
{wrong}
"
            ))
            .unwrap();
            assert!(config.check().is_err(), "{wrong}");
        }
        assert!(
            toml::from_str::<Config>(
                "[mcp.remote]
url = \"https://a/connector/mcp\"
camera = true
"
            )
            .is_err()
        );
    }

    #[test]
    fn notify_images_are_camera_ids() {
        let config: Config =
            toml::from_str("[guard]\nnotify_images = [\" frigate:garage \"]\n").unwrap();
        assert_eq!(
            config.guard.policy().unwrap().notify_images,
            ["frigate:garage"]
        );
        for wrong in ["garage", "frigate:garage/image", ":garage"] {
            let config: Config =
                toml::from_str(&format!("[guard]\nnotify_images = [{wrong:?}]\n")).unwrap();
            let error = config.guard.policy().unwrap_err().to_string();
            assert!(error.contains("notify_images"), "{wrong}: {error}");
        }
    }

    #[test]
    fn mcp_tools_switched_off_must_exist() {
        let config: Config =
            toml::from_str("[mcp]\ndisabled_tools = [\"camera_snapshot\"]\n").unwrap();
        assert_eq!(config.mcp.disabled_tools().unwrap(), ["camera_snapshot"]);
        // Misspelt: refused, rather than a guard that guards nothing.
        let config: Config =
            toml::from_str("[mcp]\ndisabled_tools = [\"camera_snaphot\"]\n").unwrap();
        let error = config.check().unwrap_err().to_string();
        assert!(error.contains("camera_snaphot"), "{error}");
        assert!(toml::from_str::<Config>("[mcp]\ndisabled = []\n").is_err());
    }

    #[test]
    fn a_room_s_contact_is_never_a_helper() {
        let config = |opening: &str| {
            format!(
                "[[driver]]\nid = \"aides\"\nkind = \"helpers\"\n\
                 [[heating]]\nid = \"bureau\"\nname = \"Bureau\"\n\
                 sensor = \"z2m:0x01/temperature\"\nvalves = [\"z2m:0x02/sp\"]\n\
                 openings = [\"{opening}\"]\n"
            )
        };
        let ok: Config = toml::from_str(&config("z2m:0x03/contact")).unwrap();
        ok.check().unwrap();
        let helper: Config = toml::from_str(&config("aides:fenetre/value")).unwrap();
        let error = helper.check().unwrap_err().to_string();
        assert!(error.contains("aides:fenetre/value"), "{error}");
    }

    #[test]
    fn a_scene_never_carries_an_order_that_wants_the_code_each_time() {
        let guard =
            "[[guard.code_each_time]]\npoint = \"alarme:maison/mode\"\nvalues = [\"off\"]\n";
        let scene = |value: &str| {
            format!(
                "{guard}[[scene]]\nid = \"retour\"\nname = \"Retour\"\n\
                 orders = [{{ point = \"alarme:maison/mode\", value = \"{value}\" }}]\n"
            )
        };
        // Arming from a scene: the code is not wanted for it.
        let config: Config = toml::from_str(&scene("away")).unwrap();
        config.check().unwrap();
        // Disarming from a scene: refused at start, not held at each press.
        let config: Config = toml::from_str(&scene("off")).unwrap();
        let error = config.check().unwrap_err().to_string();
        assert!(error.contains("retour"), "{error}");
    }

    #[test]
    fn the_heating_house_is_checked_with_its_rooms() {
        let house = |room: &str, away_mode: &str| {
            format!(
                "[[heating]]\nid = \"{room}\"\nname = \"Bureau\"\n\
                 sensor = \"z2m:0x01/temperature\"\nvalves = [\"z2m:0x02/sp\"]\n\
                 [heating_house]\nprogrammes = [\"Normal\", \"Vacances\"]\n\
                 away = \"personnes:maison/everyone_away\"\naway_mode = \"{away_mode}\"\n"
            )
        };
        let config: Config = toml::from_str(&house("bureau", "Vacances")).unwrap();
        config.check().unwrap();
        let config: Config = toml::from_str(&house("maison", "off")).unwrap();
        assert!(config.check().is_err());
        let config: Config = toml::from_str(&house("bureau", "Absent")).unwrap();
        assert!(config.check().is_err());
        let helper = format!(
            "{}[[driver]]\nid = \"aides\"\nkind = \"helpers\"\n",
            house("bureau", "off").replace("personnes:maison/everyone_away", "aides:absent/on")
        );
        let config: Config = toml::from_str(&helper).unwrap();
        assert!(
            config
                .check()
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
        assert!(
            toml::from_str::<Config>("[heating_house]\nprogrammes = []\nmode = \"off\"\n").is_err()
        );
    }

    #[test]
    fn heating_sources_are_checked_with_the_rooms() {
        let room = |id: &str| {
            format!(
                "[[heating]]\nid = \"{id}\"\nname = \"{id}\"\n\
                 sensor = \"z2m:0x0{}/temperature\"\nvalves = [\"z2m:0x1{}/sp\"]\n",
                id.len(),
                id.len()
            )
        };
        let rooms = format!("{}{}", room("bureau"), room("salon"));
        let source = |extra: &str| {
            format!(
                "{rooms}[[heating_source]]\nid = \"chaudiere\"\nname = \"Chaudière\"\n\
                 switch = \"zwave:7/on\"\n{extra}"
            )
        };
        let accepted = |text: &str| toml::from_str::<Config>(text).is_ok_and(|c| c.check().is_ok());
        assert!(accepted(&source("")));
        assert!(accepted(&source("rooms = [\"bureau\"]\nkeepalive = 0\n")));
        let second = "[[heating_source]]\nid = \"pac\"\nname = \"PAC\"\nswitch = \"zwave:8/on\"\n";
        for refused in [
            source(&format!("rooms = [\"bureau\"]\n{second}rooms = [\"bureau\"]\n")),
            source(&format!("{second}rooms = [\"salon\"]\n")),
            source("rooms = [\"grenier\"]\n"),
            source("min_rooms = 3\n"),
            source("min_on = -1\n"),
            source("delay = 7200\n"),
            source("keepalive = 600\n"),
            source("switch = \"chauffage:bureau/heat_demand\"\n").replace("switch = \"zwave:7/on\"\n", ""),
            source("").replace("id = \"chaudiere\"", "id = \"salon\""),
            format!(
                "[[guard.code_each_time]]\npoint = \"zwave:7/on\"\nvalues = [\"true\"]\n{}",
                source("")
            ),
            "[[heating_source]]\nid = \"chaudiere\"\nname = \"Chaudière\"\nswitch = \"zwave:7/on\"\n"
                .to_owned(),
        ] {
            assert!(!accepted(&refused), "{refused}");
        }
        assert!(accepted(&format!(
            "{}rooms = [\"bureau\"]\n{second}rooms = [\"salon\"]\n",
            source("")
        )));
        // `maison` is the house's device once there is a [heating_house].
        let maison = source("").replace("id = \"chaudiere\"", "id = \"maison\"");
        assert!(accepted(&maison));
        assert!(!accepted(&format!(
            "{maison}[heating_house]\nprogrammes = [\"Normal\"]\n"
        )));
    }

    #[test]
    fn example_config_is_valid() {
        let config: Config = toml::from_str(include_str!("../../../moli.example.toml")).unwrap();
        config.check().unwrap();
        assert_eq!(config.drivers[0].kind, "z2m");
    }

    #[test]
    fn the_tunnel_and_a_proxy_cannot_share_127_0_0_1() {
        let access = "[server.access]\nteam = \"maison\"\naud = \"abc\"\n";
        let with = |proxy: &str| {
            Config::parse(&format!(
                "[server]\nremote = {{ proxies = [\"{proxy}\"] }}\n{access}"
            ))
            .and_then(|config| config.check())
        };
        assert!(with("127.0.0.1").is_err());
        assert!(with("192.168.0.5").is_ok());
    }

    #[test]
    fn a_public_listen_address_is_signalled_not_refused() {
        let warnings = |listen: &str| {
            Config::parse(&format!("[server]\nlisten = \"{listen}\""))
                .unwrap()
                .warnings()
        };
        assert_eq!(warnings("203.0.113.9:8790").len(), 1);
        assert_eq!(warnings("[2001:db8::1]:8790").len(), 1);
        for home in ["0.0.0.0:8790", "127.0.0.1:8790", "192.168.0.10:8790"] {
            assert!(warnings(home).is_empty(), "{home}");
        }
    }

    #[test]
    fn a_remote_that_would_open_the_internet_is_refused() {
        let with = |server: &str| -> anyhow::Result<()> {
            let config: Config = toml::from_str(&format!("[server]\n{server}"))?;
            config.check()
        };
        assert!(
            with("[server.remote]\nvpn = [\"10.6.0.0/24\"]\nproxies = [\"127.0.0.1\"]").is_ok()
        );
        assert!(with("[server.remote]\nvpn = [\"0.0.0.0/0\"]").is_err());
        assert!(with("[server.remote]\nproxies = [\"203.0.113.9\"]").is_err());
        assert!(with("[server.remote]\nvpn = [\"172.31.0.0/11\"]").is_err());
        assert!(with("[server.remote]\nvpn = [\"100.127.0.0/9\"]").is_err());
        assert!(with("listen = \"203.0.113.9:8790\"").is_ok());
        assert!(with("listen = \"192.168.0.10:8790\"").is_ok());
    }

    #[test]
    fn a_new_house_starts_with_a_minimal_config() {
        let dir = std::env::temp_dir().join(format!("moli-starter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("moli.toml");
        let config = Config::starter(&path).unwrap();
        assert!(config.drivers.is_empty());
        assert_eq!(config.server.data_dir, std::path::absolute(&dir).unwrap());
        // Written: the next start reads it like any configuration.
        let again = Config::load(&path).unwrap();
        assert_eq!(again.server.data_dir, config.server.data_dir);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_empty_pantry_section_switches_the_pantry_on() {
        let config: Config = toml::from_str("").unwrap();
        assert!(config.pantry.is_none(), "absent: no pantry");
        let config: Config = toml::from_str("[pantry]\n").unwrap();
        assert!(config.pantry.is_some());
        assert!(
            toml::from_str::<Config>("[pantry]\nx = 1\n").is_err(),
            "an unknown pantry option is refused"
        );
    }

    #[test]
    fn the_house_lists_its_own_chains() {
        let config: Config = toml::from_str(
            "[pantry]
             [[pantry.chains]]
id = \"drive-centre\"
name = \"Drive du centre\"
kind = \"drive\"
             site = \"https://www.exemple.fr\"
             [[pantry.chains]]
id = \"en-ligne\"
name = \"En ligne\"
kind = \"online\"
",
        )
        .unwrap();
        let chains = &config.pantry.unwrap().chains;
        assert_eq!(chains.len(), 2);
        assert_eq!(chains[0].id, "drive-centre");
        assert_eq!(chains[1].kind, moli_pantry::ProviderKind::Online);
        assert!(
            toml::from_str::<Config>(
                "[[pantry.chains]]
id = \"x\"
name = \"X\"
kind = \"boat\"
"
            )
            .is_err(),
            "an unknown kind is refused"
        );
    }

    #[test]
    fn every_section_inherits_the_house_zone() {
        let config = Config::parse(
            "[server]\ntimezone = \"Indian/Reunion\"\n\
             [assistant]\n\
             [energy]\n\
             [pantry]\n\
             [guard.quiet_hours]\nfrom = \"21:00\"\nto = \"07:30\"",
        )
        .unwrap();
        assert_eq!(config.zone.source, crate::timezone::Source::Server);
        assert_eq!(config.pantry.as_ref().unwrap().timezone, "Indian/Reunion");
        assert_eq!(config.automations.timezone, "Indian/Reunion");
        assert_eq!(config.energy.unwrap().timezone, "Indian/Reunion");
        assert_eq!(config.assistant.unwrap().timezone, "Indian/Reunion");
        let quiet = config.guard.policy().unwrap().quiet_hours.unwrap();
        assert_eq!(quiet.tz_name, "Indian/Reunion");
    }

    #[test]
    fn a_section_contradicting_the_house_zone_is_refused() {
        let err = Config::parse(
            "[server]\ntimezone = \"Indian/Reunion\"\n[automations]\ntimezone = \"Europe/Paris\"",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("[server]") && err.contains("[automations]"),
            "both are named: {err}"
        );
    }

    #[test]
    fn rejects_bad_ids() {
        let config: Config = toml::from_str("[[driver]]\nid = \"a:b\"\nkind = \"z2m\"").unwrap();
        assert!(config.check().is_err());
        let config: Config = toml::from_str(
            "[[driver]]\nid = \"a\"\nkind = \"z2m\"\n[[driver]]\nid = \"a\"\nkind = \"z2m\"",
        )
        .unwrap();
        assert!(config.check().is_err());
    }
}
