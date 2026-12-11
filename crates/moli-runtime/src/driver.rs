//! The contract between the core and a driver.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use moli_core::{Device, DeviceId, DriverStatus, InstanceId, Origin, PointId, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::Hub;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A driver connects one external system to the hub.
///
/// `run` is expected to run forever. Returning — with `Ok` or `Err` — or
/// panicking makes the supervisor restart it with backoff, reusing the same
/// [`DriverCtx`] so queued commands survive restarts.
pub trait Driver: Send + Sync + 'static {
    fn kind(&self) -> &'static str;
    /// The catalogue package it runs (`integrations/<id>/`): a native
    /// driver's own kind; the generic profile driver says which profile.
    fn integration(&self) -> Arc<str> {
        Arc::from(self.kind())
    }
    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>>;
    /// Its orders change nothing outside Moli (the alarm's state, kept by
    /// Moli itself): a mirror house lets them through, so the mirror runs
    /// it in the shadow of the real house. What it then asks of real
    /// devices is still stopped.
    fn stays_inside(&self) -> bool {
        false
    }
}

/// A validated write addressed to a driver. The driver must answer through
/// [`CommandRequest::reply`] once the order has been handed to the device
/// (state confirmation arrives later as a regular state update).
#[derive(Debug)]
pub struct CommandRequest {
    pub point: PointId,
    pub device: Arc<Device>,
    pub key: Arc<str>,
    /// Canonical value, already validated against the point spec.
    pub value: Value,
    /// Who gave the order (a person, an automation, an agent…).
    pub origin: Origin,
    /// An image beside the value ([`crate::Hub::command_with_image`]): a
    /// driver that sends messages may join it; any other ignores it.
    pub attachment: Option<Arc<crate::media::Image>>,
    /// When the hub stopped waiting: an order past it must never run (a
    /// lamp switched on hours after « failed » is worse than a refusal).
    pub deadline: Instant,
    pub(crate) reply: oneshot::Sender<CommandReply>,
}

#[derive(Debug)]
pub(crate) enum CommandReply {
    Finished(Result<(), String>),
    Refused(String),
    OutcomeUnknown,
}

impl CommandRequest {
    /// Nobody waits for the answer any more: the hub timed out or gave up.
    #[must_use]
    pub fn abandoned(&self) -> bool {
        self.reply.is_closed() || Instant::now() >= self.deadline
    }

    /// Resolves when the caller no longer waits for this command.
    pub async fn cancelled(&mut self) {
        self.reply.closed().await;
    }

    /// Reports the outcome. Dropping the request without replying is
    /// reported to the caller as a driver failure.
    pub fn reply(self, result: Result<(), String>) {
        let _ = self.reply.send(CommandReply::Finished(result));
    }

    /// Reports that the command may have reached the device, but its result
    /// could not be confirmed. The hub must not automatically resend it.
    pub fn reply_outcome_unknown(self) {
        let _ = self.reply.send(CommandReply::OutcomeUnknown);
    }

    /// Reports a definite refusal or a non-retryable driver failure.
    pub fn reply_refused(self, reason: String) {
        let _ = self.reply.send(CommandReply::Refused(reason));
    }
}

/// A driver's view of the hub, scoped to its own instance: a driver can only
/// publish and modify the devices it owns.
#[derive(Debug)]
pub struct DriverCtx {
    hub: Hub,
    instance: InstanceId,
    commands: mpsc::Receiver<CommandRequest>,
    cancel: CancellationToken,
}

impl DriverCtx {
    pub(crate) fn new(
        hub: Hub,
        instance: InstanceId,
        commands: mpsc::Receiver<CommandRequest>,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            hub,
            instance,
            commands,
            cancel,
        }
    }

    #[must_use]
    pub fn instance(&self) -> &InstanceId {
        &self.instance
    }

    /// Builds a device id owned by this instance.
    #[must_use]
    pub fn device_id(&self, native: &str) -> DeviceId {
        DeviceId::new(&self.instance, native)
    }

    /// Signals that the driver is connected and operational.
    pub fn ready(&self) {
        self.hub
            .set_driver_status(&self.instance, DriverStatus::Running);
    }

    /// Publishes a non-blocking warning without changing status or permissions.
    /// Cleared automatically when this run stops or the supervisor restarts it.
    pub fn warn(&self, message: impl Into<String>) {
        self.hub
            .set_driver_warning(&self.instance, Some(message.into()));
    }

    /// Removes a warning once its cause has been resolved during this run.
    pub fn clear_warning(&self) {
        self.hub.set_driver_warning(&self.instance, None);
    }

    /// Signals that the driver is blocked on a human action (shown on every
    /// surface, so an agent can relay it). `ready()` clears it.
    pub fn wait_for(&self, reason: impl Into<String>) {
        self.hub.set_driver_status(
            &self.instance,
            DriverStatus::Waiting {
                reason: reason.into(),
            },
        );
    }

    /// Whether credentials obtained at runtime can be persisted.
    #[must_use]
    pub fn can_store_secrets(&self) -> bool {
        self.hub.has_secret_store()
    }

    /// Durable protocol snapshots, scoped to this instance. Synchronous writes
    /// must run on a blocking worker; no second vault or master key is needed.
    #[must_use]
    pub fn durable_secrets(&self) -> Option<crate::DurableSecrets> {
        self.hub.durable_secrets(&self.instance)
    }

    /// Instance-scoped cached data, separate from credential checkpoints.
    #[must_use]
    pub fn private_state(&self) -> Option<crate::PrivateState> {
        self.hub.private_state(&self.instance)
    }

    /// A secret previously stored by this instance.
    #[must_use]
    pub fn secret(&self, name: &str) -> Option<String> {
        self.hub.secret(&self.instance, name)
    }

    /// Persists a secret for this instance (encrypted at rest).
    pub async fn store_secret(&self, name: &str, value: &str) -> std::io::Result<()> {
        self.hub.store_secret(&self.instance, name, value).await
    }

    /// Atomically fills an empty encrypted slot belonging to this instance.
    pub async fn insert_secret_if_absent(&self, name: &str, value: &str) -> std::io::Result<bool> {
        self.hub
            .insert_secret_if_absent(&self.instance, name, value)
            .await
    }

    /// Durably consumes one encrypted input belonging to this instance.
    pub async fn take_secret(&self, name: &str) -> std::io::Result<Option<String>> {
        self.hub.take_secret(&self.instance, name).await
    }

    /// Starts sequential scoped writes without retaining a borrow of the controller.
    /// The caller must track and abort/join the job. This is not a multi-key transaction;
    /// cancelling stops later writes, while an already started transaction completes.
    #[must_use]
    pub fn store_secrets_job(
        &self,
        values: Vec<(String, String)>,
    ) -> tokio::task::JoinHandle<std::io::Result<()>> {
        self.hub.store_secrets_job(&self.instance, values)
    }

    /// Starts a scoped durable consume. The caller must track the job to completion.
    #[must_use]
    pub fn take_secret_job(
        &self,
        name: &str,
    ) -> tokio::task::JoinHandle<std::io::Result<Option<String>>> {
        self.hub.take_secret_job(&self.instance, name)
    }

    /// Deletes a secret of this instance (revoked key…).
    pub async fn forget_secret(&self, name: &str) -> std::io::Result<bool> {
        self.hub.forget_secret(&self.instance, name).await
    }

    /// Why secrets cannot be stored, if they cannot (human-readable).
    #[must_use]
    pub fn secrets_problem(&self) -> Option<&str> {
        self.hub.secrets_problem()
    }

    /// Records an occurrence (button press…): broadcast even when the value
    /// equals the previous one, because each one is a new event.
    pub fn pulse_state(&self, device: &DeviceId, key: &str, value: Value) {
        if self.owns(device) {
            self.hub.pulse_state(device, key, value);
        }
    }

    /// Publishes or replaces a device. Devices of other instances are refused.
    pub fn upsert_device(&self, device: Device) {
        if self.owns(&device.id) && device.instance == self.instance {
            self.hub.upsert_device(device);
        } else {
            tracing::warn!(instance = %self.instance, device = %device.id, "refused foreign device");
        }
    }

    /// Something that publishes media for devices to fetch, usable from a
    /// task the driver spawns (the context itself stays in its loop).
    #[must_use]
    pub fn media_publisher(&self) -> MediaPublisher {
        MediaPublisher(self.hub.clone())
    }

    /// Visual telemetry may describe only an output owned by this driver.
    pub fn voice_visual_publisher(
        &self,
        device: &DeviceId,
    ) -> Option<crate::voice_visual::Publisher> {
        self.owns(device)
            .then(|| crate::voice_visual::Publisher::new(self.hub.clone(), device.clone()))
    }

    /// The home's assistant, for a voice satellite (once the binary set it).
    #[must_use]
    pub fn voice_brain(&self) -> Option<std::sync::Arc<dyn crate::voice::VoiceBrain>> {
        self.hub.voice_brain()
    }

    /// Declares that `device` (one of ours) can produce images on demand.
    pub fn provide_snapshots(
        &self,
        device: &DeviceId,
        source: Arc<dyn crate::media::SnapshotSource>,
    ) {
        if self.owns(device) {
            self.hub.provide_snapshots(device, source);
        }
    }

    /// Declares that `device` (one of ours) has live video a browser plays
    /// (WebRTC): `source` answers the browser's offer.
    pub fn provide_live(&self, device: &DeviceId, source: Arc<dyn crate::media::LiveSource>) {
        if self.owns(device) {
            self.hub.provide_live(device, source);
        }
    }

    /// Declares that this driver pairs new devices on a person's request
    /// ([`crate::pairing`]). The hub holds it weakly: keep `pairing` alive for
    /// as long as the driver runs; it disappears when the driver stops.
    pub fn provide_pairing(&self, pairing: &Arc<dyn crate::pairing::Pairing>) {
        self.hub.provide_pairing(self.instance(), pairing);
    }

    /// Declares that this driver administers its devices on a person's request
    /// ([`crate::matter_admin`]). The hub holds it weakly: keep `admin` alive
    /// for as long as the driver runs; it disappears when the driver stops.
    pub fn provide_matter_admin(&self, admin: &Arc<dyn crate::matter_admin::MatterAdmin>) {
        self.hub.provide_matter_admin(self.instance(), admin);
    }

    /// Declares that `device` (one of ours) has a past to review (events,
    /// recordings, zones), from its NVR.
    pub fn provide_review(&self, device: &DeviceId, source: Arc<dyn crate::media::ReviewSource>) {
        if self.owns(device) {
            self.hub.provide_review(device, source);
        }
    }

    /// Declares that `device` (one of ours) prints documents.
    pub fn provide_printing(&self, device: &DeviceId, sink: Arc<dyn crate::media::PrintSink>) {
        if self.owns(device) {
            self.hub.provide_printing(device, sink);
        }
    }

    pub fn remove_device(&self, id: &DeviceId) {
        if self.owns(id) {
            self.hub.remove_device(id);
        }
    }

    /// Ids of the devices currently published by this instance.
    #[must_use]
    pub fn devices(&self) -> Vec<DeviceId> {
        self.hub.device_ids_of(&self.instance)
    }

    /// Ids of the devices this instance published, now or before a restart
    /// (who to look for before the device answered once in this run).
    #[must_use]
    pub fn known_devices(&self) -> Vec<DeviceId> {
        self.hub.known_device_ids_of(&self.instance)
    }

    /// Where this instance last reached its device.
    #[must_use]
    pub fn known_address(&self) -> Option<crate::KnownAddress> {
        self.hub.known_address(&self.instance)
    }

    /// Remembers where the device answered (written only when it changed).
    pub async fn remember_address(&self, address: crate::KnownAddress) {
        if let Err(e) = self.hub.remember_address(&self.instance, address).await {
            tracing::warn!(instance = %self.instance, error = %e, "address not saved");
        }
    }

    /// The device answers at another address now: journaled for the people
    /// of the house, remembered for the next start.
    pub async fn moved(&self, device: Option<DeviceId>, from: &str, address: crate::KnownAddress) {
        let device = device.filter(|d| self.owns(d));
        self.hub
            .record_address(&self.instance, device, from, &address.host);
        self.remember_address(address).await;
    }

    /// The house's quiet hours over one of this instance's devices now
    /// (`22:00 → 07:00`), `None` outside them.
    #[must_use]
    pub fn quiet_hours_now(&self, device: &DeviceId) -> Option<String> {
        if !self.owns(device) {
            return None;
        }
        self.hub.quiet_hours_now(device)
    }

    /// The current value of one of this instance's points (restored from
    /// the state cache after a restart), if any.
    #[must_use]
    pub fn current(&self, device: &DeviceId, key: &str) -> Option<Value> {
        if !self.owns(device) {
            return None;
        }
        self.hub
            .state(&PointId::new(device, key))
            .map(|sample| sample.value)
    }

    /// Whether one of this instance's points still awaits its first sample
    /// of this run: a restored value is not usable until the driver confirms
    /// it (a live reading, or a value read from the gateway's snapshot).
    #[must_use]
    pub fn is_awaiting(&self, device: &DeviceId, key: &str) -> bool {
        if !self.owns(device) {
            return false;
        }
        self.hub.is_awaiting(device, key)
    }

    /// Every change in the house (states, devices, availability), to follow
    /// other devices: read-only, the driver still acts on its own only.
    /// The whole house, so for trusted drivers: compiled into Moli and
    /// reviewed like the rest of it (the alarm), never a plug-in.
    #[must_use]
    pub fn watch(&self) -> tokio::sync::broadcast::Receiver<moli_core::Event> {
        self.hub.subscribe()
    }

    /// The last value of any point of the house, with its time (trusted
    /// drivers only, as [`DriverCtx::watch`]).
    #[must_use]
    pub fn read(&self, point: &PointId) -> Option<moli_core::Sample> {
        self.hub.state(point)
    }

    /// Whether a point of the house is there to be read (its device known,
    /// with this point, not offline).
    #[must_use]
    pub fn answers(&self, point: &PointId) -> bool {
        self.hub.answers(point)
    }

    /// What people call a device (its name in Moli), if the house has it.
    #[must_use]
    pub fn name_of(&self, device: &DeviceId) -> Option<String> {
        self.hub
            .describe(device)
            .map(|(d, label)| label.name.unwrap_or_else(|| d.native_name.to_string()))
    }

    /// Records a value for a point of one of this instance's devices.
    pub fn set_state(&self, device: &DeviceId, key: &str, value: Value) {
        if self.owns(device) {
            self.hub.set_state(device, key, value);
        }
    }

    /// Records a value read at `ts` (ms since the epoch), not now: for a
    /// value copied from another device's reading, whose age it keeps. A
    /// newer reading of the same value is no change (only a `Seen`, #230);
    /// an older one is (the age goes back).
    pub fn set_state_at(&self, device: &DeviceId, key: &str, value: Value, ts: u64) {
        if self.owns(device) {
            self.hub.set_state_at(device, key, value, ts);
        }
    }

    pub fn set_availability(&self, device: &DeviceId, online: bool) {
        if self.owns(device) {
            self.hub.set_availability(device, online);
        }
    }

    /// Next command for this driver. Cancel-safe; `None` once shut down.
    /// Orders nobody waits for any more (past their deadline) are refused
    /// here and never reach the driver.
    pub async fn next_command(&mut self) -> Option<CommandRequest> {
        loop {
            let command = tokio::select! {
                () = self.cancel.cancelled() => None,
                cmd = self.commands.recv() => cmd,
            }?;
            if !command.abandoned() {
                return Some(command);
            }
            tracing::warn!(instance = %self.instance, point = %command.point, "stale order dropped");
            command.reply(Err("expired".into()));
        }
    }

    /// Refuses every queued order: the driver is restarting, and nothing
    /// queued now may run later by surprise.
    pub(crate) fn drain(&mut self, why: &str) {
        while let Ok(command) = self.commands.try_recv() {
            command.reply(Err(why.to_owned()));
        }
    }

    /// Resolves when the system is shutting down.
    pub async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }

    fn owns(&self, id: &DeviceId) -> bool {
        id.instance() == self.instance
    }
}

/// Publishes short-lived media (see [`Hub::publish_media`]).
#[derive(Clone, Debug)]
pub struct MediaPublisher(Hub);

impl MediaPublisher {
    /// The name under which `/api/media/<name>` serves it for a few minutes.
    #[must_use]
    /// `None` only if the system could not draw a random name.
    pub fn publish(&self, extension: &str, image: crate::media::Image) -> Option<String> {
        self.0.publish_media(extension, image)
    }

    /// Tells the people at home that something the driver did in the
    /// background did not happen (the command itself already answered).
    pub fn tell(&self, from: &str, message: String) {
        self.0.notice(moli_core::Notice {
            to: None,
            title: None,
            message,
            from: Some(from.to_owned()),
            ts: moli_core::now_ms(),
        });
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;

    #[tokio::test]
    async fn caller_disappearance_drops_in_flight_operation() {
        // A pending library operation must be dropped, not just left running.
        struct Pending(Option<oneshot::Sender<()>>);
        impl Drop for Pending {
            fn drop(&mut self) {
                let _ = self.0.take().unwrap().send(());
            }
        }

        let (reply, receiver) = oneshot::channel();
        let (tx, mut rx) = mpsc::channel(1);
        let id: DeviceId = "synthetic:device".into();
        tx.send(CommandRequest {
            point: PointId::new(&id, "on"),
            device: Arc::new(Device {
                id,
                instance: "synthetic".into(),
                native_name: "Synthetic".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: vec![],
                points: vec![],
            }),
            key: "on".into(),
            value: Value::Bool(true),
            attachment: None,
            origin: Origin::Ui,
            deadline: Instant::now() + std::time::Duration::from_secs(60),
            reply,
        })
        .await
        .unwrap();
        let mut command = rx.recv().await.unwrap();
        let (dropped, observed) = oneshot::channel();
        let guard = Pending(Some(dropped));
        let operation = async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        };
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), command.cancelled())
                .await
                .is_err()
        );
        drop(receiver);
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            tokio::select! {
                () = command.cancelled() => {},
                () = operation => panic!("operation unexpectedly completed"),
            }
            observed.await.unwrap();
        })
        .await
        .unwrap();
    }
}
