//! WiZ Wi-Fi lights and plugs, 100 % local, through the UDP protocol of
//! WiZ's own app (port 38899): power, brightness, and white temperature or
//! colour where the model has them. No cloud, no account, no secret.
//!
//! One instance runs every device it finds: at the addresses of `hosts`,
//! and by a `getPilot` broadcast unless `discovery = false`. A device is
//! known by its MAC address, never by its IP address.
//!
//! The protocol has no authentication: any device of the network can drive
//! the lights, and nothing here can change that. What the driver does is
//! not believe just any datagram (see `link`): an answer counts only from
//! the address asked, a device moves only once it is silent where it was,
//! and a flood of made-up addresses costs a bounded time per search.
//!
//! Same shape as `moli-lifx`, whose protocol asks for the same care.

mod bulb;
mod link;
mod proto;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use anyhow::{Context as _, bail};
use moli_core::DeviceId;
use moli_runtime::{BoxFuture, Driver, DriverCtx};
use serde::Deserialize;
use serde_json::json;
use tokio::time::Instant;

use bulb::{Bulb, Failure};
use link::{Link, Patience};
use proto::{Mac, Pilot};

/// Consecutive missed polls before a device is shown offline: one datagram
/// lost is not a lamp gone.
const MISSES: u32 = 3;
/// An offline device is asked once every this many polls (it would delay
/// the others' and the orders' turn at each one).
const OFFLINE_EVERY: u32 = 6;
/// A new search while a device is missing or offline, or none is known…
const SEARCH_MISSING: Duration = Duration::from_secs(60);
/// …and otherwise, for new devices and new addresses.
const SEARCH_AGAIN: Duration = Duration::from_secs(300);
/// After a start, the second search comes this soon, and each of the next
/// ones after twice as long, up to the times above: a lamp in good health
/// can miss every other broadcast on Wi-Fi.
const SEARCH_SOON: Duration = Duration::from_secs(3);
/// Devices one instance runs at most.
const MAX_DEVICES: usize = 100;
/// New devices waiting to be met at most (the others at a next search).
const MEET_PER_SEARCH: usize = 16;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Addresses asked directly (devices with a fixed address, or on a
    /// network the broadcast does not reach).
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Also look for devices with a broadcast on the local network.
    #[serde(default = "yes")]
    pub discovery: bool,
    /// Seconds between two readings of each device.
    #[serde(default = "default_poll")]
    pub poll_secs: u64,
}

fn yes() -> bool {
    true
}

fn default_poll() -> u64 {
    5
}

#[derive(Debug)]
pub struct Wiz {
    /// Where devices listen: port 38899 (another port in tests only).
    hosts: Vec<SocketAddrV4>,
    /// Where the search is broadcast, unless `discovery = false`.
    broadcast: Option<SocketAddrV4>,
    poll: Duration,
    search_missing: Duration,
    search_again: Duration,
    search_soon: Duration,
    max: usize,
}

impl Wiz {
    /// # Errors
    /// An address that is not IPv4, nothing to look for, or a poll period
    /// out of bounds.
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let Config {
            hosts,
            discovery,
            poll_secs,
        } = config;
        let hosts = hosts
            .iter()
            .map(|h| {
                h.trim()
                    .parse::<Ipv4Addr>()
                    .map(|ip| SocketAddrV4::new(ip, proto::PORT))
                    .with_context(|| moli_i18n::tr!("pilotes.wiz.adresse_invalide", host = h))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if hosts.is_empty() && !discovery {
            bail!(moli_i18n::tr!("pilotes.wiz.rien_a_chercher"));
        }
        if !(1..=3600).contains(&poll_secs) {
            bail!(moli_i18n::tr!("pilotes.wiz.poll_secs"));
        }
        Ok(Self {
            hosts,
            broadcast: discovery.then_some(SocketAddrV4::new(Ipv4Addr::BROADCAST, proto::PORT)),
            poll: Duration::from_secs(poll_secs),
            search_missing: SEARCH_MISSING,
            search_again: SEARCH_AGAIN,
            search_soon: SEARCH_SOON,
            max: MAX_DEVICES,
        })
    }
}

impl Driver for Wiz {
    fn kind(&self) -> &'static str {
        "wiz"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(self, ctx))
    }
}

/// Work done one piece at a time between the orders.
#[derive(Debug, PartialEq, Eq)]
enum Job {
    /// A MAC heard for the first time.
    Meet(Mac, SocketAddrV4),
    /// A known device heard elsewhere.
    Move(DeviceId, SocketAddrV4),
    /// Its module or its whites are still to ask.
    Complete(DeviceId),
    /// One reading of one device.
    Read(DeviceId),
}

struct Bulbs {
    by_id: HashMap<DeviceId, Bulb>,
    jobs: VecDeque<Job>,
    /// Some were left out: the instance is full.
    full: bool,
    max: usize,
    /// What did not answer as a light, not asked again before.
    failed: HashMap<Mac, Instant>,
    retry_after: Duration,
}

impl Bulbs {
    /// Looks for devices and queues what it heard.
    async fn search(&mut self, wiz: &Wiz, link: &mut Link) {
        let heard = link.search(&wiz.hosts, wiz.broadcast).await;
        let queued = self
            .jobs
            .iter()
            .filter(|j| matches!(j, Job::Meet(..)))
            .count();
        let mut meet = MEET_PER_SEARCH.saturating_sub(queued);
        let mut room = self.max.saturating_sub(self.by_id.len() + queued);
        let now = Instant::now();
        self.failed.retain(|_, until| *until > now);
        self.full = false;
        for (mac, addresses) in heard {
            if let Some(bulb) = self.by_id.values().find(|b| b.mac == mac) {
                if !addresses.contains(&bulb.at) {
                    self.queue(Job::Move(bulb.id.clone(), pick(wiz, &addresses)));
                } else if !bulb.online {
                    // Switched on again at the wall: orders are refused
                    // until a reading says it is back.
                    self.queue(Job::Read(bulb.id.clone()));
                }
                continue;
            }
            if self
                .jobs
                .iter()
                .any(|j| matches!(j, Job::Meet(m, _) if *m == mac))
            {
                continue;
            }
            if room == 0 {
                self.full = true;
                continue;
            }
            let at = pick(wiz, &addresses);
            if meet == 0 || self.failed.contains_key(&mac) {
                continue;
            }
            self.queue(Job::Meet(mac, at));
            meet -= 1;
            room -= 1;
        }
        let incomplete: Vec<DeviceId> = self
            .by_id
            .values()
            .filter(|b| b.online && b.incomplete())
            .map(|b| b.id.clone())
            .collect();
        for id in incomplete {
            self.queue(Job::Complete(id));
        }
    }

    fn queue(&mut self, job: Job) {
        // One move at a time per device, to where it was heard last.
        if let Job::Move(id, _) = &job
            && let Some(waiting) = self
                .jobs
                .iter_mut()
                .find(|j| matches!(j, Job::Move(i, _) if i == id))
        {
            *waiting = job;
            return;
        }
        if !self.jobs.contains(&job) {
            self.jobs.push_back(job);
        }
    }

    /// One piece of work. Whether a device went offline.
    async fn work(&mut self, job: Job, link: &mut Link, ctx: &DriverCtx) -> bool {
        let mut lost = false;
        match job {
            Job::Meet(mac, at) => self.meet(mac, at, link, ctx).await,
            Job::Move(id, at) => {
                if let Some(bulb) = self.by_id.get_mut(&id) {
                    follow(bulb, at, link, ctx).await;
                }
            }
            Job::Complete(id) => {
                if let Some(bulb) = self.by_id.get_mut(&id)
                    && let Some(reading) = pilot(bulb, link, Patience::once()).await
                    && bulb
                        .complete(link, &reading, Patience::insist(link::READ))
                        .await
                {
                    ctx.upsert_device(bulb.device(ctx));
                    // That reading is old by now.
                    self.queue(Job::Read(id));
                }
            }
            Job::Read(id) => {
                if let Some(bulb) = self.by_id.get_mut(&id) {
                    lost = read(bulb, link, ctx).await;
                }
            }
        }
        if self.full {
            ctx.warn(moli_i18n::tr!("pilotes.wiz.trop", max = self.max));
        } else {
            ctx.clear_warning();
        }
        lost
    }

    /// A MAC heard for the first time: it must answer a `getPilot` as a
    /// light, asked alone; module and whites as far as they answer.
    async fn meet(&mut self, mac: Mac, at: SocketAddrV4, link: &mut Link, ctx: &DriverCtx) {
        // For all its questions: an order may be waiting.
        let patience = Patience::insist(link::READ);
        let Some(reading) = pilot_at(link, at, mac, patience).await else {
            self.failed.insert(mac, Instant::now() + self.retry_after);
            return;
        };
        let mut bulb = Bulb::new(ctx, mac, at, &reading);
        bulb.complete(link, &reading, patience).await;
        ctx.upsert_device(bulb.device(ctx));
        ctx.set_availability(&bulb.id, true);
        for (key, value) in bulb.values(&reading) {
            ctx.set_state(&bulb.id, key, value);
        }
        tracing::info!(instance = %ctx.instance(), bulb = %bulb.id, at = %at, "wiz device met");
        self.by_id.insert(bulb.id.clone(), bulb);
    }

    /// A poll: one reading per device queued (one fading, or offline
    /// outside its turn, is skipped). Each reading is its own piece of
    /// work, so silent devices never hold an order longer than one reading.
    fn poll(&mut self) {
        let mut reads = Vec::new();
        let now = Instant::now();
        for bulb in self.by_id.values_mut() {
            bulb.polls = bulb.polls.wrapping_add(1);
            if now < bulb.settle_until || (!bulb.online && bulb.polls % OFFLINE_EVERY != 1) {
                continue;
            }
            reads.push(Job::Read(bulb.id.clone()));
        }
        for job in reads {
            self.queue(job);
        }
    }

    /// Whether to search again soon: none known, one known before this run
    /// or at an address of `hosts` not met, or one offline.
    fn missing(&self, wiz: &Wiz, known: &BTreeSet<DeviceId>) -> bool {
        let answered = |at: &SocketAddrV4| self.by_id.values().any(|b| b.at == *at);
        self.by_id.is_empty()
            || self.by_id.values().any(|b| !b.online)
            || known.iter().any(|id| !self.by_id.contains_key(id))
            || !wiz.hosts.iter().all(answered)
    }

    fn status(&self, ctx: &DriverCtx) {
        if self.by_id.is_empty() {
            ctx.wait_for(moli_i18n::tr!("pilotes.wiz.aucune"));
        } else {
            ctx.ready();
        }
    }
}

/// Of the addresses a device answered from: the first one of `hosts`, in
/// their order, else the first heard.
fn pick(wiz: &Wiz, addresses: &[SocketAddrV4]) -> SocketAddrV4 {
    wiz.hosts
        .iter()
        .find(|h| addresses.contains(h))
        .copied()
        .unwrap_or(addresses[0])
}

/// What the device `mac` says of its light at `at`. An answer that does not
/// say who it comes from does not count.
async fn pilot_at(
    link: &mut Link,
    at: SocketAddrV4,
    mac: Mac,
    patience: Patience,
) -> Option<Pilot> {
    let result = link
        .ask(at, mac, proto::GET_PILOT, &json!({}), patience)
        .await
        .result()?;
    result.get("mac")?;
    Pilot::read(&result)
}

async fn pilot(bulb: &Bulb, link: &mut Link, patience: Patience) -> Option<Pilot> {
    pilot_at(link, bulb.at, bulb.mac, patience).await
}

/// One `getPilot`, sent once (the next poll is its retry). Whether the
/// device went offline.
async fn read(bulb: &mut Bulb, link: &mut Link, ctx: &DriverCtx) -> bool {
    if Instant::now() < bulb.settle_until {
        return false;
    }
    if let Some(reading) = pilot(bulb, link, Patience::once()).await {
        seen(bulb, &reading, ctx);
        return false;
    }
    bulb.misses += 1;
    if bulb.online && bulb.misses >= MISSES {
        bulb.online = false;
        ctx.set_availability(&bulb.id, false);
        tracing::warn!(instance = %ctx.instance(), bulb = %bulb.id, "wiz unreachable");
        return true;
    }
    false
}

/// A reading of a device: online, and its values unless it still fades.
fn seen(bulb: &mut Bulb, reading: &Pilot, ctx: &DriverCtx) {
    bulb.misses = 0;
    if !bulb.online {
        bulb.online = true;
        ctx.set_availability(&bulb.id, true);
    }
    if Instant::now() < bulb.settle_until {
        return;
    }
    for (key, value) in bulb.values(reading) {
        ctx.set_state(&bulb.id, key, value);
    }
}

/// A known device heard at another address: it moves there only if it no
/// longer answers where it was, and does answer there. A device that still
/// answers cannot be taken away by a datagram claiming its MAC.
async fn follow(bulb: &mut Bulb, at: SocketAddrV4, link: &mut Link, ctx: &DriverCtx) {
    // Silent means silent through the resends: one lost datagram must not
    // hand the device to whoever claims its MAC.
    if let Some(reading) = pilot(bulb, link, Patience::insist(link::READ)).await {
        seen(bulb, &reading, ctx);
        tracing::info!(instance = %ctx.instance(), bulb = %bulb.id, claimed = %at, "wiz device still answers where it is: not moved");
        return;
    }
    let Some(reading) = pilot_at(link, at, bulb.mac, Patience::insist(link::READ / 2)).await else {
        return;
    };
    tracing::info!(instance = %ctx.instance(), bulb = %bulb.id, old = %bulb.at, new = %at, "wiz found at a new address");
    bulb.at = at;
    bulb.polls = 0;
    seen(bulb, &reading, ctx);
}

async fn run(wiz: &Wiz, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    // Restored readings are stale until a device answers in this run.
    let known: BTreeSet<DeviceId> = ctx.known_devices().into_iter().collect();
    for id in &known {
        ctx.set_availability(id, false);
    }
    let mut link = Link::open().await?;
    let mut bulbs = Bulbs {
        by_id: HashMap::new(),
        jobs: VecDeque::new(),
        full: false,
        max: wiz.max,
        failed: HashMap::new(),
        retry_after: wiz.search_again,
    };
    bulbs.search(wiz, &mut link).await;
    let mut tick = tokio::time::interval(wiz.poll);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut soon = wiz.search_soon;
    let mut after = |bulbs: &Bulbs| {
        let usual = if bulbs.missing(wiz, &known) {
            wiz.search_missing
        } else {
            wiz.search_again
        };
        let wait = usual.min(soon);
        soon = soon.saturating_mul(2);
        Instant::now() + wait
    };
    let mut next_search = after(&bulbs);
    let mut announced = false;
    loop {
        // The first search's devices are met before saying ready or waiting.
        if !announced && bulbs.jobs.iter().all(|j| !matches!(j, Job::Meet(..))) {
            bulbs.status(ctx);
            announced = true;
        }
        tokio::select! {
            // Orders first, then the search when it is due, then the poll
            // (it only queues readings), then the queued work one piece at
            // a time: an order waits at most for the piece under way, and a
            // queue that never empties cannot hold the search back.
            biased;
            command = ctx.next_command() => {
                let Some(command) = command else { return Ok(()) };
                let result = match bulbs.by_id.get_mut(&command.device.id) {
                    Some(bulb) if bulb.online => {
                        bulb.apply(&mut link, &command.key, &command.value, command.deadline.into())
                            .await
                    }
                    _ => Err(Failure::Silent(moli_i18n::tr!("pilotes.wiz.injoignable"))),
                };
                match result {
                    Ok(values) => {
                        for (key, value) in values {
                            ctx.set_state(&command.device.id, key, value);
                        }
                        command.reply(Ok(()));
                    }
                    Err(Failure::Refused(why)) => command.reply_refused(why),
                    Err(Failure::Silent(why)) => command.reply(Err(why)),
                }
            }
            () = tokio::time::sleep_until(next_search) => {
                bulbs.search(wiz, &mut link).await;
                if announced {
                    bulbs.status(ctx);
                }
                next_search = after(&bulbs);
            }
            _ = tick.tick() => bulbs.poll(),
            Some(job) = async { bulbs.jobs.pop_front() }, if !bulbs.jobs.is_empty() => {
                if bulbs.work(job, &mut link, ctx).await {
                    next_search = next_search.min(Instant::now() + wiz.search_missing);
                }
                if announced {
                    bulbs.status(ctx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
