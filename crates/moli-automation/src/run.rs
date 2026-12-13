//! One run: from the trigger, along the edges, one step at a time.
//! Every step is recorded and streamed (the editor lights the nodes up).

use std::sync::Arc;
use std::time::Duration;

use moli_core::{DeviceId, Notice, Origin, PointId, Value};
use moli_i18n::tr;
use moli_runtime::media::Image;
use moli_runtime::{CommandError, Hub};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use tokio_util::sync::CancellationToken;

use crate::model::{
    Automation, Channel, DayNight, FromPoint, Op, Rule, Step, minutes_of, templated,
};
use crate::{Automations, clock, decimal, fold, lock, store, yes_no};

/// Steps per run: a graph is small; more means something is wrong.
const MAX_STEPS: usize = 100;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub id: u64,
    pub automation: String,
    pub name: String,
    /// The trigger node.
    pub trigger: String,
    /// Why it started, in words.
    pub why: String,
    pub started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    pub status: RunStatus,
    #[serde(default)]
    pub dry: bool,
    pub steps: Vec<StepLog>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Done,
    Failed,
    /// Replaced by a newer run, or switched off.
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepLog {
    pub node: String,
    pub at: u64,
    pub status: StepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Done,
    Failed,
    /// A dry run did not act.
    Simulated,
    Yes,
    No,
    Timeout,
    /// Waiting (only seen live).
    Waiting,
}

/// What the editor follows live.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Live {
    RunStarted {
        run: Run,
    },
    Step {
        run: u64,
        automation: String,
        step: StepLog,
    },
    RunEnded {
        run: Run,
    },
    Changed {
        automation: String,
    },
}

struct Ctx {
    text: Option<String>,
}

/// Runs `a` from the trigger `start`. Dry: conditions are read for real,
/// nothing acts and nothing waits.
pub(crate) async fn execute(
    autos: &Automations,
    a: &Automation,
    start: &str,
    why: String,
    dry: bool,
    token: CancellationToken,
    id: u64,
) -> Run {
    let mut run = Run {
        id,
        automation: a.id.clone(),
        name: a.name.clone(),
        trigger: start.to_owned(),
        why,
        started: moli_core::now_ms(),
        ended: None,
        status: RunStatus::Running,
        dry,
        steps: Vec::new(),
    };
    let _ = autos
        .0
        .live
        .send(crate::Live::RunStarted { run: run.clone() });
    let mut ctx = Ctx { text: None };
    let mut stack: Vec<String> = a
        .graph
        .next(start, "out")
        .iter()
        .rev()
        .map(|n| n.id.clone())
        .collect();
    let mut count = 0;
    let mut failed = false;
    while let Some(node_id) = stack.pop() {
        if token.is_cancelled() {
            run.status = RunStatus::Cancelled;
            break;
        }
        count += 1;
        if count > MAX_STEPS {
            failed = true;
            log(
                autos,
                &mut run,
                &node_id,
                StepStatus::Failed,
                Some(tr!("moteur.etape.trop_etapes")),
            );
            break;
        }
        let Some(node) = a.graph.node(&node_id) else {
            continue;
        };
        let (status, detail, port) =
            step(autos, a, &node.step, &node_id, &run, dry, &token, &mut ctx).await;
        if token.is_cancelled() && status == StepStatus::Waiting {
            run.status = RunStatus::Cancelled;
            break;
        }
        failed |= status == StepStatus::Failed;
        log(autos, &mut run, &node_id, status, detail);
        if let Some(port) = port {
            stack.extend(
                a.graph
                    .next(&node_id, port)
                    .iter()
                    .rev()
                    .map(|n| n.id.clone()),
            );
        }
    }
    if run.status == RunStatus::Cancelled
        && autos
            .0
            .shutting_down
            .load(std::sync::atomic::Ordering::Relaxed)
    {
        run.why = tr!("moteur.pourquoi.interrompu", pourquoi = run.why);
    }
    if run.status == RunStatus::Running {
        run.status = if failed {
            RunStatus::Failed
        } else {
            RunStatus::Done
        };
    }
    run.ended = Some(moli_core::now_ms());
    {
        let mut runs = lock(&autos.0.runs);
        runs.push_back(run.clone());
        while runs.len() > store::KEEP_RUNS {
            runs.pop_front();
        }
    }
    {
        let _one = autos.0.runs_writing.lock().await;
        store::append_run(autos.0.runs_path.as_deref(), &run, || recent_runs(autos)).await;
    }
    let _ = autos
        .0
        .live
        .send(crate::Live::RunEnded { run: run.clone() });
    run
}

/// The runs kept in memory, copied (only when the file is rewritten).
fn recent_runs(autos: &Automations) -> Vec<Run> {
    lock(&autos.0.runs).iter().cloned().collect()
}

fn log(autos: &Automations, run: &mut Run, node: &str, status: StepStatus, detail: Option<String>) {
    let detail = detail.map(|d| {
        if d.chars().count() > 300 {
            d.chars().take(300).collect::<String>() + "…"
        } else {
            d
        }
    });
    let entry = StepLog {
        node: node.to_owned(),
        at: moli_core::now_ms(),
        status,
        detail,
    };
    let _ = autos.0.live.send(crate::Live::Step {
        run: run.id,
        automation: run.automation.clone(),
        step: entry.clone(),
    });
    run.steps.push(entry);
}

fn waiting(autos: &Automations, run: &Run, node: &str, detail: String) {
    let _ = autos.0.live.send(crate::Live::Step {
        run: run.id,
        automation: run.automation.clone(),
        step: StepLog {
            node: node.to_owned(),
            at: moli_core::now_ms(),
            status: StepStatus::Waiting,
            detail: Some(detail),
        },
    });
}

/// One step: (status, detail, port to follow — none stops this branch).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn step(
    autos: &Automations,
    a: &Automation,
    step: &Step,
    node_id: &str,
    run: &Run,
    dry: bool,
    token: &CancellationToken,
    ctx: &mut Ctx,
) -> (StepStatus, Option<String>, Option<&'static str>) {
    let hub = &autos.0.hub;
    match step {
        Step::If { rules, all } => {
            let results: Vec<bool> = rules.iter().map(|r| holds(autos, r)).collect();
            let yes = if *all {
                results.iter().all(|r| *r)
            } else {
                results.iter().any(|r| *r)
            };
            if yes {
                (StepStatus::Yes, None, Some("yes"))
            } else {
                (StepStatus::No, None, Some("no"))
            }
        }
        Step::Set { point, value } => {
            // Words a speaker says (an announcement on one speaker) take
            // the same `{{…}}` as a message; nowhere else (model.rs).
            let resolved = match value {
                Json::String(s) if templated(point, value) => {
                    Ok(Value::Text(render(autos, s, ctx).into()))
                }
                other => resolve(hub, other),
            };
            match resolved {
                Ok(v) => {
                    let (status, said, port) = act(autos, a, point, v, dry).await;
                    // Say where the value came from: « → 22 (Comfort) ».
                    let said = match (said, FromPoint::of(value)) {
                        (Some(s), Some(from)) if port.is_some() => {
                            Some(format!("{s} ({})", source_label(hub, from.point)))
                        }
                        (s, _) => s,
                    };
                    (status, said, port)
                }
                Err(why) => (StepStatus::Failed, Some(why), None),
            }
        }
        Step::Toggle { point } => {
            let pid = PointId::from(point.as_str());
            let next = match hub.current_state(&pid).map(|s| s.value) {
                Some(Value::Bool(b)) => Value::Bool(!b),
                Some(Value::Text(t)) if t.eq_ignore_ascii_case("on") => Value::Text("OFF".into()),
                Some(Value::Text(t)) if t.eq_ignore_ascii_case("off") => Value::Text("ON".into()),
                _ => {
                    return (
                        StepStatus::Failed,
                        Some(tr!("moteur.etape.etat_inconnu")),
                        None,
                    );
                }
            };
            act(autos, a, point, next, dry).await
        }
        Step::Wait { seconds } => {
            if dry {
                return (
                    StepStatus::Simulated,
                    Some(tr!("moteur.etape.attendrait", secondes = seconds)),
                    Some("out"),
                );
            }
            waiting(autos, run, node_id, format!("{seconds} s"));
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(*seconds)) => (StepStatus::Done, None, Some("out")),
                () = token.cancelled() => (StepStatus::Waiting, None, None),
            }
        }
        Step::WaitFor { rule, timeout_s } => {
            if holds(autos, rule) {
                return (StepStatus::Done, None, Some("ok"));
            }
            if dry {
                return (
                    StepStatus::Simulated,
                    Some(tr!("moteur.etape.attendrait_jusqua", secondes = timeout_s)),
                    Some("ok"),
                );
            }
            waiting(
                autos,
                run,
                node_id,
                tr!("moteur.etape.au_plus", secondes = timeout_s),
            );
            let mut events = hub.subscribe();
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            let deadline = tokio::time::sleep(Duration::from_secs(*timeout_s));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    () = &mut deadline => return (StepStatus::Timeout, None, Some("timeout")),
                    () = token.cancelled() => return (StepStatus::Waiting, None, None),
                    _ = events.recv() => {}
                    _ = tick.tick() => {}
                }
                if holds(autos, rule) {
                    return (StepStatus::Done, None, Some("ok"));
                }
            }
        }
        Step::Notify {
            title,
            message,
            channels,
            open_app,
            image,
        } => {
            let text = render(autos, message, ctx);
            let title = title.as_deref().map(|t| render(autos, t, ctx));
            if dry {
                return (StepStatus::Simulated, Some(text), Some("out"));
            }
            match notify(
                autos,
                a,
                title,
                &text,
                channels,
                *open_app,
                image.as_deref(),
            )
            .await
            {
                // A message gone without its image is still gone: the step
                // says why the image stayed home, and the run goes on.
                Ok(None) => (StepStatus::Done, Some(text), Some("out")),
                Ok(Some(note)) => (
                    StepStatus::Done,
                    Some(format!("{text}\n({note})")),
                    Some("out"),
                ),
                Err(e) => (StepStatus::Failed, Some(e.to_string()), Some("out")),
            }
        }
        Step::Write { prompt } => {
            if dry {
                ctx.text = Some(tr!("moteur.etape.texte_moli"));
                return (
                    StepStatus::Simulated,
                    Some(tr!("moteur.etape.moli_ecrirait")),
                    Some("out"),
                );
            }
            let Some(writer) = autos.writer() else {
                return (
                    StepStatus::Failed,
                    Some(tr!("moteur.etape.moli_absent")),
                    None,
                );
            };
            let prompt = render_without(autos, prompt, ctx, |key| writer.withholds(key));
            match tokio::time::timeout(Duration::from_secs(60), writer.write(prompt)).await {
                Ok(Ok(text)) => {
                    let short: String = text.chars().take(120).collect();
                    ctx.text = Some(text);
                    (StepStatus::Done, Some(short), Some("out"))
                }
                Ok(Err(e)) => (StepStatus::Failed, Some(e.to_string()), None),
                Err(_) => (
                    StepStatus::Failed,
                    Some(tr!("moteur.etape.moli_lent")),
                    None,
                ),
            }
        }
        // Triggers are where runs start, not steps.
        _ => (
            StepStatus::Failed,
            Some(tr!("moteur.etape.declencheur_milieu")),
            None,
        ),
    }
}

async fn act(
    autos: &Automations,
    a: &Automation,
    point: &str,
    value: Value,
    dry: bool,
) -> (StepStatus, Option<String>, Option<&'static str>) {
    if dry {
        return (
            StepStatus::Simulated,
            Some(format!("→ {}", show(&value))),
            Some("out"),
        );
    }
    let pid = PointId::from(point);
    match autos
        .0
        .hub
        .command(
            &pid,
            value.clone(),
            Origin::Automation,
            Some(a.name.clone()),
        )
        .await
    {
        Ok(()) => (
            StepStatus::Done,
            Some(format!("→ {}", show(&value))),
            Some("out"),
        ),
        Err(CommandError::NeedsApproval { reason, .. }) => (
            StepStatus::Failed,
            Some(tr!("moteur.etape.retenu", raison = reason)),
            None,
        ),
        Err(e) => (StepStatus::Failed, Some(e.to_string()), None),
    }
}

/// The value a step means: its constant, or what the point it names holds now
/// (plus `add`). Never a guessed value: a source without a value is an error.
///
/// # Errors
///
/// The reference is malformed, its source point unknown, empty, not read
/// again since Moli started (a value restored from the cache) or on a device
/// that stopped answering (its last value would be a guess), or `add` or the
/// point added by `plus` meets something that is not a number.
pub fn resolve(hub: &Hub, value: &Json) -> Result<Value, String> {
    if FromPoint::malformed(value) {
        return Err(tr!("moteur.verif.source_illisible"));
    }
    let Some(from) = FromPoint::of(value) else {
        return Ok(Value::from_json(value));
    };
    let current = read_source(hub, from.point)?;
    if from.add.is_none() && from.plus.is_none() {
        return Ok(current);
    }
    let mut n = current
        .as_f64()
        .ok_or_else(|| tr!("moteur.etape.source_pas_nombre", point = from.point))?;
    n += from.add.unwrap_or(0.0);
    if let Some(plus) = from.plus {
        n += read_source(hub, plus)?
            .as_f64()
            .ok_or_else(|| tr!("moteur.etape.source_pas_nombre", point = plus))?;
    }
    Ok(Value::Float(n))
}

/// What a point a step reads holds now: never a guess.
fn read_source(hub: &Hub, point: &str) -> Result<Value, String> {
    let pid = PointId::from(point);
    if let Some((device, _)) = pid.split()
        && hub.online(&device) == Some(false)
    {
        return Err(tr!("moteur.etape.source_hors_ligne", point = point));
    }
    // Only a value read since Moli started: one restored from the cache, not
    // yet confirmed by its device, may be hours old.
    let Some(sample) = hub.current_state(&pid) else {
        return Err(if hub.state(&pid).is_some() {
            tr!("moteur.etape.source_pas_relue", point = point)
        } else {
            tr!("moteur.etape.source_vide", point = point)
        });
    };
    Some(sample.value)
        .filter(|v| !matches!(v, Value::Null))
        .ok_or_else(|| tr!("moteur.etape.source_vide", point = point))
}

/// The label of a point, for the run log (its key if nothing better).
fn source_label(hub: &Hub, point: &str) -> String {
    let pid = PointId::from(point);
    pid.split()
        .and_then(|(device, key)| {
            let (found, _) = hub.describe(&device)?;
            found
                .points
                .iter()
                .find(|p| *p.key == *key)
                .map(|p| p.label.to_string())
        })
        .unwrap_or_else(|| point.to_owned())
}

fn show(v: &Value) -> String {
    match v {
        Value::Bool(b) => yes_no(*b),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => decimal(&format!("{f}")),
        Value::Text(t) => t.to_string(),
        Value::Null => "—".into(),
    }
}

// ---- rules ---------------------------------------------------------------------

/// Same value, loosely: ON ≡ true, numbers by value, text without case.
pub(crate) fn same(current: &Value, wanted: &Json) -> bool {
    let truth = |v: &Value| match v {
        Value::Bool(b) => Some(*b),
        Value::Text(t) if t.eq_ignore_ascii_case("on") => Some(true),
        Value::Text(t) if t.eq_ignore_ascii_case("off") => Some(false),
        _ => None,
    };
    let wanted_v = Value::from_json(wanted);
    if let (Some(a), Some(b)) = (truth(current), truth(&wanted_v)) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (current.as_f64(), wanted_v.as_f64()) {
        return (a - b).abs() < 1e-9;
    }
    match (current, &wanted_v) {
        (Value::Text(a), Value::Text(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

pub(crate) fn holds(autos: &Automations, rule: &Rule) -> bool {
    match rule {
        Rule::State { point, op, value } => {
            let Some(current) = autos
                .0
                .hub
                .current_state(&PointId::from(point.as_str()))
                .map(|s| s.value)
            else {
                return false;
            };
            if matches!(current, Value::Null) {
                return false;
            }
            // A value read from another point: no value there, no answer.
            let Ok(wanted) = resolve(&autos.0.hub, value) else {
                return false;
            };
            let wanted = wanted.to_json();
            match op {
                Op::Eq => same(&current, &wanted),
                Op::Ne => !same(&current, &wanted),
                _ => {
                    let (Some(c), Some(v)) = (current.as_f64(), wanted.as_f64()) else {
                        return false;
                    };
                    match op {
                        Op::Gt => c > v,
                        Op::Ge => c >= v,
                        Op::Lt => c < v,
                        _ => c <= v,
                    }
                }
            }
        }
        Rule::Time {
            after,
            before,
            days,
        } => {
            let now = jiff::Timestamp::now().to_zoned(autos.0.tz.clone());
            let m =
                u32::from(now.hour().unsigned_abs()) * 60 + u32::from(now.minute().unsigned_abs());
            if !day_ok(days, &now) {
                return false;
            }
            in_window(
                m,
                after.as_deref().and_then(minutes_of),
                before.as_deref().and_then(minutes_of),
            )
        }
        Rule::Sun { is } => {
            let Some(day) = autos.is_day() else {
                return false;
            };
            if *is == DayNight::Day { day } else { !day }
        }
        Rule::Stale { point, for_s } => {
            let Some(sample) = autos.0.hub.state(&PointId::from(point.as_str())) else {
                // Nothing ever arrived: nothing to trust.
                return true;
            };
            let age = moli_core::now_ms().saturating_sub(sample.ts);
            age >= for_s.saturating_mul(1000)
        }
    }
}

/// One week in `weeks`: the week (Monday to Sunday) of `from`, and every
/// `weeks` after (and before). Without a rhythm, every week.
pub(crate) fn week_ok(weeks: u8, from: Option<&str>, today: jiff::civil::Date) -> bool {
    if weeks <= 1 {
        return true;
    }
    let Some(from) = from.and_then(|f| f.parse::<jiff::civil::Date>().ok()) else {
        return false; // refused by the check: never fires
    };
    let monday = |d: jiff::civil::Date| {
        d.checked_sub(jiff::Span::new().days(i64::from(d.weekday().to_monday_zero_offset())))
            .unwrap_or(d)
    };
    let days = (monday(today) - monday(from)).get_days();
    (days / 7).rem_euclid(i32::from(weeks)) == 0
}

pub(crate) fn day_ok(days: &[u8], now: &jiff::Zoned) -> bool {
    let today = u8::try_from(now.weekday().to_monday_one_offset()).unwrap_or(1);
    days.is_empty() || days.contains(&today)
}

/// Overnight windows (22:00 → 06:00) wrap around midnight.
pub(crate) fn in_window(m: u32, after: Option<u32>, before: Option<u32>) -> bool {
    match (after, before) {
        (Some(a), Some(b)) if a <= b => a <= m && m < b,
        (Some(a), Some(b)) => m >= a || m < b,
        (Some(a), None) => m >= a,
        (None, Some(b)) => m < b,
        (None, None) => true,
    }
}

impl Automations {
    /// Sun up, from the house's position, else from a weather `daylight`.
    pub(crate) fn is_day(&self) -> Option<bool> {
        let now = jiff::Timestamp::now();
        if let Some((lat, lon)) = self.position() {
            let date = now.to_zoned(self.0.tz.clone()).date();
            return Some(
                crate::sun::times(date, lat, lon)
                    .is_some_and(|(rise, set)| rise <= now && now < set),
            );
        }
        let snapshot = self.0.hub.snapshot();
        let daylight = |sample: moli_core::Sample| match sample.value {
            Value::Bool(day) => Some((sample.ts, day)),
            _ => None,
        };
        // Prefer any live observation before considering offline sources.
        // Sun is an estimate when the house has no position: its last known
        // daylight still lets day/night conditions work while weather is down.
        snapshot
            .devices
            .iter()
            .filter_map(|d| {
                self.0
                    .hub
                    .current_state(&PointId::new(&d.device.id, "daylight"))
                    .and_then(daylight)
            })
            .max_by_key(|(ts, _)| *ts)
            .or_else(|| {
                snapshot
                    .devices
                    .iter()
                    .filter_map(|d| d.state.get("daylight").cloned().and_then(daylight))
                    .max_by_key(|(ts, _)| *ts)
            })
            .map(|(_, day)| day)
    }
}

// ---- messages ------------------------------------------------------------------

/// `{{texte}}`, `{{heure}}`, `{{<device>/<key>}}` (value and unit).
fn render(autos: &Automations, template: &str, ctx: &Ctx) -> String {
    render_without(autos, template, ctx, |_| false)
}

/// `render`, the values whose key is `withheld` left « ? ».
fn render_without(
    autos: &Automations,
    template: &str,
    ctx: &Ctx,
    withheld: impl Fn(&str) -> bool,
) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let Some(len) = rest[start + 2..].find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = rest[start + 2..start + 2 + len].trim();
        out.push_str(&fill(autos, key, ctx, &withheld));
        rest = &rest[start + 2 + len + 2..];
    }
    out.push_str(rest);
    out
}

fn fill(autos: &Automations, key: &str, ctx: &Ctx, withheld: &dyn Fn(&str) -> bool) -> String {
    match key {
        "texte" | "text" => ctx.text.clone().unwrap_or_default(),
        "heure" => {
            let now = jiff::Timestamp::now().to_zoned(autos.0.tz.clone());
            clock(now.hour(), now.minute())
        }
        point if point.contains('/') => {
            let pid = PointId::from(point);
            if pid.split().is_some_and(|(_, k)| withheld(k)) {
                return "?".into();
            }
            let unit = pid.split().and_then(|(d, k)| {
                autos.0.hub.device(&d).and_then(|v| {
                    v.device
                        .points
                        .iter()
                        .find(|p| *p.key == *k)
                        .and_then(|p| p.unit.as_ref().map(|u| u.symbol().to_owned()))
                })
            });
            match autos.0.hub.state(&pid).map(|s| s.value) {
                Some(Value::Float(f)) => {
                    let rounded = (f * 10.0).round() / 10.0;
                    format!(
                        "{}{}",
                        decimal(&rounded.to_string()),
                        unit.map(|u| format!(" {u}")).unwrap_or_default()
                    )
                }
                Some(v) => format!(
                    "{}{}",
                    show(&v),
                    unit.map(|u| format!(" {u}")).unwrap_or_default()
                ),
                None => "?".into(),
            }
        }
        _ => String::new(),
    }
}

/// Every channel is tried, whatever happens to the others: a speaker that
/// does not answer never keeps the Telegram message from leaving. Voice and
/// Telegram are commands like any other (journaled, as this automation).
async fn notify(
    autos: &Automations,
    a: &Automation,
    title: Option<String>,
    message: &str,
    channels: &[Channel],
    open_app: bool,
    image: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let messengers = autos.messengers();
    // The same phones; `push_alert` also opens the app on them.
    let phones = if open_app {
        autos.phones_alert()
    } else {
        autos.phones()
    };
    // The house sees it when asked, or when a channel asked has nobody to
    // reach (no Telegram bot, no paired phone, no speaker): a message is
    // never lost. A message that reaches the phone is not shown twice.
    let nobody = channels.is_empty()
        || (channels.contains(&Channel::Telegram) && messengers.is_empty())
        || (channels.contains(&Channel::Telephone) && phones.is_empty())
        || (channels.contains(&Channel::Voix) && autos.speakers().is_empty());
    if channels.contains(&Channel::Maison) || nobody {
        autos.0.hub.notice(Notice {
            to: None,
            title: title.clone(),
            message: message.to_owned(),
            from: Some(a.name.clone()),
            ts: moli_core::now_ms(),
        });
    }
    let mut failures = Vec::new();
    let mut note = None;
    // The camera's image, once for every channel that carries one; only when
    // one of them is asked. Late or missing, the text leaves without it.
    let picture = match image {
        Some(camera)
            if channels.contains(&Channel::Telegram) || channels.contains(&Channel::Telephone) =>
        {
            snapshot(autos, camera)
                .await
                .map_err(|why| note = Some(why))
                .ok()
        }
        _ => None,
    };
    let mut say =
        async |points: Vec<PointId>, text: String, what: &str, picture: Option<&Arc<Image>>| {
            for point in points {
                let value = Value::Text(text.clone().into());
                let hub = &autos.0.hub;
                let sent = match picture {
                    Some(image) => {
                        hub.command_with_image(
                            &point,
                            value,
                            Origin::Automation,
                            Some(a.name.clone()),
                            Arc::clone(image),
                        )
                        .await
                    }
                    None => {
                        hub.command(&point, value, Origin::Automation, Some(a.name.clone()))
                            .await
                    }
                };
                if let Err(e) = sent {
                    failures.push(tr!(
                        "moteur.canal.echec",
                        canal = what,
                        point = point,
                        erreur = e
                    ));
                }
            }
        };
    if channels.contains(&Channel::Voix) {
        let text: String = message.chars().take(500).collect();
        say(autos.speakers(), text, &tr!("moteur.canal.annonce"), None).await;
    }
    let heading = title.unwrap_or_else(|| a.name.clone());
    if channels.contains(&Channel::Telegram) {
        say(
            messengers,
            format!("{heading}\n{message}"),
            "Telegram",
            picture.as_ref(),
        )
        .await;
    }
    if channels.contains(&Channel::Telephone) {
        say(
            phones,
            format!("{heading}\n{message}"),
            &tr!("moteur.canal.telephone"),
            picture.as_ref(),
        )
        .await;
    }
    if failures.is_empty() {
        Ok(note)
    } else {
        anyhow::bail!("{}", fold(failures, "moteur.liste.point_virgule"))
    }
}

/// How long a message waits for its camera's image: the text matters more.
const SNAPSHOT_WAIT: Duration = Duration::from_secs(5);

/// One image from `camera` for a message, or why it goes without (the
/// step says so; the text leaves all the same).
async fn snapshot(autos: &Automations, camera: &str) -> Result<Arc<Image>, String> {
    let device = DeviceId::from(camera);
    // Read again as it leaves: a camera moved into a protected room since
    // the approval (and not listed by hand) gives no image.
    if let Some(protection) = autos.0.hub.notify_image_refused(&device) {
        tracing::warn!(
            camera,
            protection,
            "notify: protected camera, message sent without its image"
        );
        return Err(tr!(
            "moteur.canal.sans_image",
            camera = camera,
            erreur = tr!("moteur.canal.image_protegee", piece = protection)
        ));
    }
    let why = match tokio::time::timeout(SNAPSHOT_WAIT, autos.0.hub.camera_image(&device)).await {
        Ok(Ok(image)) => return Ok(Arc::new(image)),
        Ok(Err(e)) => e.to_string(),
        Err(_) => tr!("moteur.canal.image_trop_lente"),
    };
    tracing::warn!(camera, why, "notify: message sent without its image");
    Err(tr!(
        "moteur.canal.sans_image",
        camera = camera,
        erreur = why
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_week_in_two_from_its_starting_week() {
        let d = |s: &str| s.parse::<jiff::civil::Date>().unwrap();
        let from = Some("2026-09-23"); // a Wednesday
        assert!(week_ok(2, from, d("2026-09-23")));
        assert!(!week_ok(2, from, d("2026-09-30")));
        assert!(week_ok(2, from, d("2026-10-07")));
        // Same week as the start, another day: in the rhythm.
        assert!(week_ok(2, from, d("2026-09-21")));
        // 11 November 2026 (Wednesday) is week 7 after: off; the 18th: on.
        assert!(!week_ok(2, from, d("2026-11-11")));
        assert!(week_ok(2, from, d("2026-11-18")));
        // Before the start, the rhythm goes on backwards.
        assert!(week_ok(2, from, d("2026-09-09")));
        assert!(week_ok(1, None, d("2026-11-11")), "every week");
        assert!(!week_ok(2, None, d("2026-11-11")), "no start: never");
    }

    #[test]
    fn windows_wrap_around_midnight() {
        let at = |s: &str| minutes_of(s);
        assert!(in_window(23 * 60, at("22:00"), at("06:00")));
        assert!(in_window(5 * 60, at("22:00"), at("06:00")));
        assert!(!in_window(12 * 60, at("22:00"), at("06:00")));
        assert!(in_window(12 * 60, at("08:00"), at("18:00")));
        assert!(!in_window(18 * 60, at("08:00"), at("18:00")));
    }

    #[test]
    fn values_compare_loosely() {
        assert!(same(&Value::Text("ON".into()), &Json::Bool(true)));
        assert!(same(&Value::Bool(false), &Json::String("off".into())));
        assert!(same(&Value::Int(21), &serde_json::json!(21.0)));
        assert!(same(
            &Value::Text("Cool".into()),
            &Json::String("cool".into())
        ));
        assert!(!same(&Value::Bool(true), &Json::Bool(false)));
    }
}
