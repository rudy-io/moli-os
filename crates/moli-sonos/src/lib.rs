//! Sonos players, through their local UPnP API (HTTP 1400): play/pause,
//! volume, mute, what is playing. Polled every two seconds, beside the
//! orders: a slow speaker (a soundbar on the TV answers late) never holds a
//! volume press back, and a burst of presses is sent as its last one. With
//! `[driver.options.announce]`, spoken announcements too (`moli-announce`,
//! played here as an audio clip: `announce.rs`), said at `announce_volume`
//! (the configured `volume` to start with), and `quiet`: while on, no
//! announcement is said (whoever asks), until it is switched off or
//! [`QUIET_FOR`] has passed (a silence forgotten on).

mod announce;
mod home_theater;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use anyhow::{Context as _, bail};
pub use moli_announce::QUIET_FOR;
use moli_announce::{Announcements, Announcer};
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_net::upnp::{tag, unescape};
use moli_runtime::{BoxFuture, CommandRequest, Driver, DriverCtx};
use serde::Deserialize;

const PORT: u16 = 1400;
const POLL: Duration = Duration::from_secs(2);
const AV: (&str, &str) = (
    "/MediaRenderer/AVTransport/Control",
    "urn:schemas-upnp-org:service:AVTransport:1",
);
const RENDERING: (&str, &str) = (
    "/MediaRenderer/RenderingControl/Control",
    "urn:schemas-upnp-org:service:RenderingControl:1",
);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub host: String,
    /// Spoken announcements (absent: none).
    #[serde(default)]
    pub announce: Option<announce::Config>,
}

/// Where the speaker's local API certificate fingerprint is kept.
const WS_CERT: &str = "ws_cert";

#[derive(Debug)]
pub struct Sonos {
    config: Config,
}

impl Sonos {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

impl Driver for Sonos {
    fn kind(&self) -> &'static str {
        "sonos"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(&self.config, ctx))
    }
}

async fn soap(
    host: &str,
    (path, service): (&str, &str),
    action: &str,
    args: &[(&str, &str)],
) -> anyhow::Result<String> {
    moli_net::upnp::soap(host, PORT, path, service, action, args).await
}

fn point(
    key: &str,
    label: &str,
    kind: Kind,
    write: bool,
    unit: Option<Unit>,
    semantic: Semantic,
) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind,
        access: Access { read: true, write },
        unit,
        semantic,
    }
}

#[allow(clippy::too_many_lines)] // one entry per point
fn device(
    ctx: &DriverCtx,
    id: &DeviceId,
    room: &str,
    model: &str,
    announcements: &Announcements,
) -> Device {
    let mut device = Device {
        id: id.clone(),
        instance: ctx.instance().clone(),
        native_name: room.into(),
        manufacturer: Some("Sonos".into()),
        model: Some(model.into()),
        description: None,
        native_room: Some(room.into()),
        members: Vec::new(),
        points: vec![
            point(
                "playing",
                &moli_i18n::tr!("pilotes.sonos.lecture"),
                Kind::Binary,
                true,
                None,
                Semantic::OnOff,
            ),
            point(
                "volume",
                &moli_i18n::tr!("pilotes.sonos.volume"),
                Kind::Numeric {
                    min: Some(0.0),
                    max: Some(100.0),
                    step: Some(1.0),
                },
                true,
                Some(Unit::Percent),
                Semantic::infer("volume", None),
            ),
            point(
                "mute",
                &moli_i18n::tr!("pilotes.sonos.sourdine"),
                Kind::Binary,
                true,
                None,
                Semantic::infer("mute", None),
            ),
            point(
                "state",
                &moli_i18n::tr!("pilotes.sonos.etat"),
                Kind::Text,
                false,
                None,
                Semantic::Other,
            ),
            point(
                "title",
                &moli_i18n::tr!("pilotes.sonos.titre"),
                Kind::Text,
                false,
                None,
                Semantic::Other,
            ),
            point(
                "artist",
                &moli_i18n::tr!("pilotes.sonos.artiste"),
                Kind::Text,
                false,
                None,
                Semantic::Other,
            ),
            point(
                "source",
                &moli_i18n::tr!("pilotes.sonos.source"),
                Kind::Enum {
                    values: SOURCES.iter().map(|s| (*s).into()).collect(),
                },
                false,
                None,
                Semantic::Other,
            ),
        ],
    };
    device.points.extend(announcements.points());
    device
}

async fn describe(host: &str) -> anyhow::Result<(String, String, String, bool)> {
    let xml = moli_net::upnp::fetch(host, PORT, "/xml/device_description.xml").await?;
    let udn = tag(&xml, "UDN")
        .context("no UDN")?
        .trim_start_matches("uuid:")
        .to_owned();
    let room = tag(&xml, "roomName").unwrap_or("Sonos").to_owned();
    let model = tag(&xml, "modelName").unwrap_or("Sonos").to_owned();
    let home_theater = xml.contains("urn:schemas-upnp-org:service:HTControl:");
    Ok((udn, room, model, home_theater))
}

/// Where the sound comes from, as the remote needs it: `tv` (a soundbar's
/// TV input: the TV's volume is then the speaker's), `line_in`, `group`
/// (it follows another player), `music`, or `none`.
const SOURCES: [&str; 5] = ["tv", "line_in", "group", "music", "none"];

/// The source of a track, by its address.
fn source(uri: &str) -> &'static str {
    let uri = uri.trim();
    if uri.is_empty() {
        "none"
    } else if uri.starts_with("x-sonos-htastream:") {
        "tv"
    } else if uri.starts_with("x-rincon-stream:") {
        "line_in"
    } else if uri.starts_with("x-rincon:") {
        "group"
    } else {
        "music"
    }
}

async fn poll(host: &str) -> anyhow::Result<Vec<(&'static str, Value)>> {
    let transport = soap(host, AV, "GetTransportInfo", &[("InstanceID", "0")]).await?;
    let state = tag(&transport, "CurrentTransportState")
        .unwrap_or("UNKNOWN")
        .to_owned();
    let volume = soap(
        host,
        RENDERING,
        "GetVolume",
        &[("InstanceID", "0"), ("Channel", "Master")],
    )
    .await?;
    let mute = soap(
        host,
        RENDERING,
        "GetMute",
        &[("InstanceID", "0"), ("Channel", "Master")],
    )
    .await?;
    let position = soap(host, AV, "GetPositionInfo", &[("InstanceID", "0")]).await?;
    let meta = unescape(tag(&position, "TrackMetaData").unwrap_or(""));
    let from = source(&unescape(tag(&position, "TrackURI").unwrap_or("")));
    let text = |s: Option<&str>| {
        s.map(|s| unescape(s).trim().to_owned())
            .filter(|s| !s.is_empty() && s != "NOT_IMPLEMENTED")
    };
    let mut values = vec![
        (
            "playing",
            Value::Bool(state == "PLAYING" || state == "TRANSITIONING"),
        ),
        ("state", Value::Text(state.to_lowercase().into())),
        ("source", Value::Text(from.into())),
        ("mute", Value::Bool(tag(&mute, "CurrentMute") == Some("1"))),
        (
            "title",
            text(tag(&meta, "title")).map_or(Value::Null, |t| Value::Text(t.into())),
        ),
        (
            "artist",
            text(tag(&meta, "creator")).map_or(Value::Null, |t| Value::Text(t.into())),
        ),
    ];
    if let Some(v) = tag(&volume, "CurrentVolume").and_then(|v| v.parse::<i64>().ok()) {
        values.push(("volume", Value::Int(v)));
    }
    Ok(values)
}

async fn apply(host: &str, command: &CommandRequest) -> anyhow::Result<()> {
    if let Some(setting) = home_theater::setting(&command.key) {
        return setting.write(host, &command.value).await;
    }
    match (&*command.key, &command.value) {
        ("playing", Value::Bool(true)) => {
            soap(host, AV, "Play", &[("InstanceID", "0"), ("Speed", "1")]).await?
        }
        ("playing", Value::Bool(false)) => soap(host, AV, "Pause", &[("InstanceID", "0")]).await?,
        ("mute", Value::Bool(m)) => {
            soap(
                host,
                RENDERING,
                "SetMute",
                &[
                    ("InstanceID", "0"),
                    ("Channel", "Master"),
                    ("DesiredMute", if *m { "1" } else { "0" }),
                ],
            )
            .await?
        }
        ("volume", v) => {
            #[allow(clippy::cast_possible_truncation)]
            let level = v.as_f64().context("volume")?.round().clamp(0.0, 100.0) as i64;
            soap(
                host,
                RENDERING,
                "SetVolume",
                &[
                    ("InstanceID", "0"),
                    ("Channel", "Master"),
                    ("DesiredVolume", &level.to_string()),
                ],
            )
            .await?
        }
        (key, _) => bail!(moli_i18n::tr!("pilotes.sonos.ne_se_regle_pas", point = key)),
    };
    Ok(())
}

#[allow(clippy::too_many_lines)] // one loop: orders, the polls beside them, the announcements
async fn run(config: &Config, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let host = config.host.as_str();
    let (udn, room, model, theater) = describe(host)
        .await
        .with_context(|| format!("sonos {host}"))?;
    let id = ctx.device_id(&udn);
    let mut announcements = Announcements::new(match &config.announce {
        Some(settings) => Some(Announcer::new(
            announce::Clip {
                host: host.to_owned(),
                player: udn.clone(),
                media_base: settings.media_base.clone(),
                pin: speaker_pin(host, ctx).await,
                publisher: ctx.media_publisher(),
                visual: ctx.voice_visual_publisher(&id),
            },
            settings.speech(),
            settings.volume,
            ctx.media_publisher(),
        )),
        None => None,
    })
    .keeping_quiet_hours(config.announce.as_ref().is_some_and(|a| a.quiet_hours))
    .quiet_when(config.announce.as_ref().and_then(|a| a.quiet_when.clone()));
    let mut supported = Vec::new();
    let mut speaker = device(ctx, &id, &room, &model, &announcements);
    if theater {
        speaker.points.extend(home_theater::specs(&supported));
    }
    ctx.upsert_device(speaker);
    announcements.start(ctx, &id);
    ctx.ready();
    let mut tick = tokio::time::interval(POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut online = None;
    // The poll runs beside the orders (it may take seconds on a busy
    // speaker): one at a time, with the moment it started.
    let mut polling: Option<Polling<'_>> = None;
    // Tuning reads are slower and less frequent; neither they nor a stalled
    // speaker can hold a volume press behind the next poll.
    let mut tuning_polling: Option<Polling<'_>> = None;
    let mut tuning_tick = tokio::time::interval(Duration::from_secs(15));
    tuning_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let player = udn.as_str();
    // When each point was last written: a poll that started before a write
    // read the old value and must not put it back.
    let mut written: HashMap<Arc<str>, Instant> = HashMap::new();
    loop {
        tokio::select! {
            said = announcements.speaking_changed() => {
                Announcements::show_speaking(ctx, &id, said);
            }
            command = ctx.next_command() => {
                let Some(command) = command else { return Ok(()) };
                // Orders already waiting behind this one: a burst of volume
                // presses is sent as its last value.
                let mut batch = vec![command];
                while let Ok(Some(more)) =
                    tokio::time::timeout(Duration::ZERO, ctx.next_command()).await
                {
                    batch.push(more);
                }
                let skip: Vec<bool> = (0..batch.len()).map(|i| superseded(&batch, i)).collect();
                for (command, skip) in batch.into_iter().zip(skip) {
                    if command.abandoned() {
                        continue;
                    }
                    if let Some(result) = announcements.command(ctx, &id, &command) {
                        command.reply(result);
                        continue;
                    }
                    if skip {
                        command.reply(Ok(()));
                        continue;
                    }
                    let result = apply(host, &command).await.map_err(|e| format!("{e:#}"));
                    if result.is_ok() {
                        written.insert(command.key.clone(), Instant::now());
                        ctx.set_state(&id, &command.key, command.value.clone());
                    }
                    command.reply(result);
                }
            }
            (started, result) = async { polling.as_mut().expect("guarded by the condition").await }, if polling.is_some() => {
                polling = None;
                match result {
                Ok(values) => {
                    if online != Some(true) {
                        online = Some(true);
                        ctx.set_availability(&id, true);
                    }
                    for (key, value) in values {
                        if written.get(key).is_some_and(|w| *w >= started) {
                            continue;
                        }
                        ctx.set_state(&id, key, value);
                    }
                }
                Err(e) => {
                    if online != Some(false) {
                        online = Some(false);
                        ctx.set_availability(&id, false);
                        tracing::debug!(host, error = %e, "sonos unreachable");
                    }
                }
                }
            }
            (started, result) = async { tuning_polling.as_mut().expect("guarded by the condition").await }, if tuning_polling.is_some() => {
                tuning_polling = None;
                if let Ok(values) = result {
                    if home_theater::discover_controls(&values, &mut supported) {
                        let mut speaker = device(ctx, &id, &room, &model, &announcements);
                        speaker.points.extend(home_theater::specs(&supported));
                        ctx.upsert_device(speaker);
                    }
                    for (key, value) in values {
                        if home_theater::setting(key).is_some() && !supported.iter().any(|s| s.key == key) {
                            continue;
                        }
                        if written.get(key).is_some_and(|w| *w >= started) {
                            continue;
                        }
                        ctx.set_state(&id, key, value);
                    }
                }
            }
            _ = tuning_tick.tick(), if theater && tuning_polling.is_none() => {
                let started = Instant::now();
                tuning_polling = Some(Box::pin(async move {
                    (started, Ok(home_theater::poll(host, player).await))
                }));
            }
            _ = tick.tick() => {
                announcements.tick(ctx, &id);
                if polling.is_none() {
                    let started = Instant::now();
                    polling = Some(Box::pin(async move { (started, poll(host).await) }));
                }
            }
        }
    }
}

/// A poll of the speaker under way, with the moment it started.
type Polling<'a> = Pin<
    Box<dyn Future<Output = (Instant, anyhow::Result<Vec<(&'static str, Value)>>)> + Send + 'a>,
>;

/// A later order of the same batch sets the volume of the same speaker:
/// this one would be undone at once. Only the volume, whose presses come in
/// bursts; a play then a pause both mean something.
fn superseded(batch: &[CommandRequest], i: usize) -> bool {
    let this = &batch[i];
    &*this.key == "volume" && batch[i + 1..].iter().any(|later| later.point == this.point)
}

/// The fingerprint of the speaker's local API certificate: pinned at first
/// contact, then required. Without it, announcements still work, unpinned.
async fn speaker_pin(host: &str, ctx: &DriverCtx) -> Option<String> {
    if let Some(pin) = ctx.secret(WS_CERT) {
        return Some(pin);
    }
    let probe = moli_net::PinnedHttps::new(host, 1443, None).ok()?;
    if let Err(e) = probe.handshake().await {
        tracing::warn!(host, error = %format!("{e:#}"), "sonos local API unreachable: announcements unpinned");
        return None;
    }
    let seen = probe.seen_fingerprint()?;
    if ctx.can_store_secrets()
        && let Err(e) = ctx.store_secret(WS_CERT, &seen).await
    {
        tracing::warn!(error = %e, "sonos certificate not stored");
    }
    Some(seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_soap_and_escaped_didl() {
        let position = "<s:Envelope><s:Body><u:GetPositionInfoResponse><Track>1</Track><TrackMetaData>&lt;DIDL-Lite&gt;&lt;item&gt;&lt;dc:title&gt;Bohemian Rhapsody&lt;/dc:title&gt;&lt;dc:creator&gt;Queen &amp;amp; co&lt;/dc:creator&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;</TrackMetaData></u:GetPositionInfoResponse></s:Body></s:Envelope>";
        let meta = unescape(tag(position, "TrackMetaData").unwrap());
        assert_eq!(tag(&meta, "title"), Some("Bohemian Rhapsody"));
        assert_eq!(unescape(tag(&meta, "creator").unwrap()), "Queen & co");
        assert_eq!(
            tag("<CurrentVolume>23</CurrentVolume>", "CurrentVolume"),
            Some("23")
        );
    }

    #[test]
    fn the_source_says_when_the_tv_plays() {
        assert_eq!(
            source("x-sonos-htastream:RINCON_000000000000001400:spdif"),
            "tv"
        );
        assert_eq!(
            source("x-rincon-stream:RINCON_000000000000001400"),
            "line_in"
        );
        assert_eq!(source("x-rincon:RINCON_000000000000001400"), "group");
        assert_eq!(source("x-sonos-spotify:spotify%3atrack%3a1"), "music");
        assert_eq!(source(" "), "none");
        assert!(SOURCES.contains(&source("anything")));
    }
}
