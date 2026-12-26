//! The calls made to BlueZ, the Bluetooth of Linux, on the system D-Bus.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context as _, bail};
use tokio::time::{Instant, timeout};
use zbus::{
    Connection, MatchRule, Message, MessageStream, OwnedObjectPath, OwnedVariant, Variant,
    message::{Sequence, Type},
};

use crate::proto;

const NAME: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";

/// For a lamp to accept a connection…
const CONNECT: Duration = Duration::from_secs(10);
/// …to say what it has (BlueZ remembers it after the first time)…
const RESOLVE: Duration = Duration::from_secs(10);
/// …and for any other answer.
const ANSWER: Duration = Duration::from_secs(3);

type Properties = HashMap<String, OwnedVariant>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn flag(properties: &Properties, key: &str) -> Option<bool> {
    properties.get(key)?.downcast_ref::<bool>().ok()
}

fn text(properties: &Properties, key: &str) -> Option<String> {
    properties.get(key)?.downcast_ref::<String>().ok()
}

/// A Hue lamp paired with this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    /// Its object in BlueZ.
    pub path: String,
    /// `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    pub name: String,
}

/// A lamp once connected: its state is reported from now on.
#[derive(Debug)]
pub struct Joined {
    /// When its state was read, among all that BlueZ says.
    pub at: Sequence,
    /// The object of its state.
    pub state_at: String,
    pub state: proto::State,
    pub model: Option<String>,
    pub dims: bool,
    pub whites: Option<proto::Whites>,
    pub colors: bool,
}

/// What a signal says of a lamp.
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Connected(bool),
    /// The object, and its new value.
    Value(String, Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Bluez(pub Connection);

impl Bluez {
    async fn call<B>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
        patience: Duration,
    ) -> anyhow::Result<Message>
    where
        B: serde::Serialize + zbus::wire::DynamicType + Sync,
    {
        let call = self
            .0
            .call_method(Some(NAME), path, Some(interface), method, body);
        timeout(patience, call)
            .await
            .with_context(|| moli_i18n::tr!("pilotes.hue_bt.sans_reponse", methode = method))?
            .with_context(|| method.to_owned())
    }

    async fn objects(&self) -> anyhow::Result<Objects> {
        let interface = "org.freedesktop.DBus.ObjectManager";
        let answer = self
            .call("/", interface, "GetManagedObjects", &(), ANSWER)
            .await?;
        Ok(answer.body().deserialize()?)
    }

    /// The Hue lamps paired with this machine.
    pub async fn paired(&self) -> anyhow::Result<Vec<Paired>> {
        let mut lamps = Vec::new();
        for (path, mut interfaces) in self.objects().await? {
            let Some(mut device) = interfaces.remove(DEVICE) else {
                continue;
            };
            let services = device.remove("UUIDs").map(Vec::<String>::try_from);
            let hue = services.is_some_and(|s| s.is_ok_and(|s| s.iter().any(|u| u == proto::HUE)));
            if hue
                && flag(&device, "Paired") == Some(true)
                && let Some(address) = text(&device, "Address")
            {
                lamps.push(Paired {
                    path: path.to_string(),
                    name: text(&device, "Alias").unwrap_or_else(|| address.clone()),
                    address,
                });
            }
        }
        Ok(lamps)
    }

    /// What BlueZ announces of a lamp and of its values.
    pub async fn changes(&self, path: &str) -> anyhow::Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(NAME)
            .interface("org.freedesktop.DBus.Properties")
            .member("PropertiesChanged")
            .path_namespace(path)
            .build()?;
        self.listen(rule).await
    }

    /// BlueZ stopping or starting: every connection and report is gone.
    pub async fn restarts(&self) -> anyhow::Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .interface("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .add_arg(NAME)
            .build()?;
        self.listen(rule).await
    }

    async fn listen(&self, rule: MatchRule<'_>) -> anyhow::Result<MessageStream> {
        let listen = MessageStream::for_match_rule(rule, &self.0, None);
        let silent = || moli_i18n::tr!("pilotes.hue_bt.sans_reponse", methode = "AddMatch");
        Ok(timeout(ANSWER, listen).await.with_context(silent)??)
    }

    /// Connects to a lamp and asks for its reports.
    pub async fn join(self, path: String) -> anyhow::Result<Joined> {
        // Another program may hold the connection already: it is shared. So a
        // failure is never followed by a `Disconnect`, which would cut it.
        if !self.is(&path, "Connected").await? {
            self.call(&path, DEVICE, "Connect", &(), CONNECT).await?;
        }
        let resolved = async {
            while !self.is(&path, "ServicesResolved").await? {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            anyhow::Ok(())
        };
        timeout(RESOLVE, resolved)
            .await
            .context("the lamp did not say what it has")??;

        let inside = format!("{path}/");
        let mut has = HashMap::new();
        for (object, interfaces) in self.objects().await? {
            if object.starts_with(&inside)
                && let Some(uuid) = interfaces.get(CHARACTERISTIC).and_then(|p| text(p, "UUID"))
            {
                has.insert(uuid, object.to_string());
            }
        }
        let Some(state_at) = has.get(proto::STATE).cloned() else {
            bail!("a Hue device without the state this driver reads");
        };
        // A subscription left from the last connection would refuse this one.
        let _ = self
            .call(&state_at, CHARACTERISTIC, "StopNotify", &(), ANSWER)
            .await;
        self.call(&state_at, CHARACTERISTIC, "StartNotify", &(), ANSWER)
            .await?;
        let model = match has.get(proto::MODEL) {
            Some(at) => String::from_utf8(self.read(at).await?.0).ok(),
            None => None,
        };
        let whites = match (has.get(proto::WHITE), has.get(proto::ABILITIES)) {
            (Some(_), Some(at)) => Some(proto::Whites::read(&self.read(at).await?.0)),
            (Some(_), None) => Some(proto::Whites::read(&[])),
            (None, _) => None,
        };
        // Last: what is reported before this answer is older than it.
        let (state, at) = self.read(&state_at).await?;
        let state = proto::State::read(&state)
            .filter(|s| s.on.is_some())
            .context("a state this driver does not understand")?;
        Ok(Joined {
            at,
            state_at,
            state,
            model,
            dims: has.contains_key(proto::BRIGHTNESS),
            whites,
            colors: has.contains_key(proto::COLOR),
        })
    }

    async fn is(&self, path: &str, key: &str) -> anyhow::Result<bool> {
        let interface = "org.freedesktop.DBus.Properties";
        let answer = self
            .call(path, interface, "Get", &(DEVICE, key), ANSWER)
            .await?;
        let value: OwnedVariant = answer.body().deserialize()?;
        Ok(value.downcast_ref::<bool>()?)
    }

    async fn read(&self, at: &str) -> anyhow::Result<(Vec<u8>, Sequence)> {
        let options = (HashMap::<&str, Variant<'_>>::new(),);
        let answer = self
            .call(at, CHARACTERISTIC, "ReadValue", &options, ANSWER)
            .await?;
        Ok((answer.body().deserialize()?, answer.recv_position()))
    }

    /// Writes a value, never after `until`; done once the lamp has
    /// acknowledged it, and says when that was.
    pub async fn write(
        self,
        at: String,
        value: Vec<u8>,
        until: Instant,
    ) -> anyhow::Result<Sequence> {
        let patience = until.saturating_duration_since(Instant::now());
        if patience.is_zero() {
            bail!("too late to send it");
        }
        let options = HashMap::from([("type", Variant::from("request"))]);
        let patience = patience.min(ANSWER);
        let answer = self
            .call(
                &at,
                CHARACTERISTIC,
                "WriteValue",
                &(value, options),
                patience,
            )
            .await?;
        Ok(answer.recv_position())
    }
}

/// What a `PropertiesChanged` says, if it matters here.
pub fn change(message: &Message) -> Option<Change> {
    let body = message.body();
    let (interface, mut changed, _): (String, Properties, Vec<String>) = body.deserialize().ok()?;
    match interface.as_str() {
        DEVICE => flag(&changed, "Connected").map(Change::Connected),
        CHARACTERISTIC => {
            let value = Vec::<u8>::try_from(changed.remove("Value")?).ok()?;
            Some(Change::Value(message.header().path()?.to_string(), value))
        }
        _ => None,
    }
}
