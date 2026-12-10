//! A conversation on a voice satellite. The device detects its wake word,
//! then streams what it hears; Moli finds the end of the sentence (the
//! device never does), has it transcribed, lets Moli answer, gives the device
//! the answer's voice to play, and asks it to listen again: the conversation
//! stays open, without the wake word, until a silence of `window`, a closing
//! phrase (« merci », « c'est tout »), a double press, or an error. Its end
//! is marked by a chime.

use std::sync::Arc;
use std::time::Duration;

use moli_core::{DeviceId, Value};
use moli_runtime::DriverCtx;
use moli_runtime::media::Image;
use moli_runtime::voice::{Answer, Said, Speaker, VoiceBrain};
use moli_runtime::voice_visual::VoiceVisual;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::api::{self, VoiceEvent, VoiceRequest};
use crate::{Outbox, sound};
use moli_audio::vad::{self, Edge, Vad};

#[cfg(test)]
mod tests;

const RATE: u32 = 16_000;
/// A request longer than this is cut and heard as it is.
const MAX_UTTERANCE: Duration = Duration::from_secs(20);
/// A sentence is cut this long after its voice started: in a room where
/// people talk, the detector always hears a voice and the silence that ends
/// a sentence never comes (11 Oct. 2026: guests, « éteins la cuisine » heard
/// for 15 s). A request is a few seconds.
const MAX_SENTENCE: Duration = Duration::from_secs(6);
/// After an answer has played, the device asks to listen again at once:
/// not within this, the conversation is over.
const CONTINUE_WAIT: Duration = Duration::from_secs(5);
const WAIT_BEFORE_WORDS: Duration = Duration::from_secs(2);
const WAIT_PLAYER_START: Duration = Duration::from_secs(3);
const WAIT_PLAYER_END: Duration = Duration::from_secs(8);
/// A ready answer takes priority over a slow waiting announcement.
const WAIT_FOR_FINAL: Duration = Duration::from_secs(3);

/// An announcement does not finish the voice run or reopen its microphone.
#[derive(Debug)]
enum Waiting {
    Pending { words: String, by: Instant },
    Playing { started: bool, by: Instant },
}

impl Waiting {
    fn deadline(&self) -> Instant {
        match self {
            Self::Pending { by, .. } | Self::Playing { by, .. } => *by,
        }
    }
}

/// What the thinking task found, step by step.
#[derive(Debug)]
pub(crate) enum Thought {
    Heard(String),
    /// A few words to say while the answer is on its way.
    Meanwhile(String),
    Answered(Answer),
    /// The speaker said the answer (`true`), or did not.
    Spoken(bool),
    Failed(String),
}

/// One request of the device: the audio so far and where its sentence is.
#[derive(Debug)]
struct Run {
    vad: Vad,
    pcm: Vec<u8>,
    length: Duration,
    /// The sentence must start before this (`None` once it has).
    speech_by: Option<Instant>,
    /// The sentence ended: the microphone is off, Moli thinks.
    ended: bool,
}

impl Run {
    /// What the microphone gave, and how the listening ended: the levels to
    /// tune the detection by.
    fn log(&self, ctx: &DriverCtx, ended_by: &str) {
        let heard = self.vad.heard();
        tracing::info!(
            instance = %ctx.instance(),
            ended_by,
            length_ms = self.length.as_millis(),
            speech_at_ms = heard.speech_at.map(|d| d.as_millis()),
            best = heard.best,
            voice_db = heard.voice_db(),
            quiet_db = heard.quiet_db(),
            "satellite listened"
        );
    }
}

/// The voice of one satellite.
#[derive(Debug)]
pub(crate) struct Voice {
    /// The satellite this voice is: who asks, for the assistant.
    device: DeviceId,
    window: Duration,
    media_base: Option<String>,
    /// The speaker that says the answers (`speaker` of the configuration).
    speaker: Option<String>,
    media_player: Option<u32>,
    heard_at: Option<Instant>,
    waiting_used: bool,
    waiting: Option<Waiting>,
    waiting_answer: Option<Answer>,
    /// An answer the speaker is saying, and whether it closes the conversation.
    spoken_by_speaker: Option<(String, bool)>,
    run: Option<Run>,
    conversation: Vec<Said>,
    conversation_id: String,
    /// The last answer asked the device to listen again; it must, by then.
    continuing: Option<Instant>,
    /// The last answer closed the conversation: when the device listens
    /// again (it does, once the words have played), the chime ends it.
    closing: bool,
    /// Results of a thinking task are for this generation only (a stop or a
    /// new request makes the old ones stale).
    generation: u64,
    thoughts_tx: mpsc::Sender<(u64, Thought)>,
    visual: Option<VoiceVisual>,
    media_state: u64,
    /// A waiting announcement was stopped: STOP has no clip id, so a late
    /// start of the old one is ambiguous until the player says it is idle.
    awaiting_reset: bool,
}

/// Where the thinking task's steps arrive (kept apart: the session waits on it).
pub(crate) type Thoughts = mpsc::Receiver<(u64, Thought)>;

type Sent = anyhow::Result<()>;

impl Voice {
    pub(crate) fn new(
        window: Duration,
        media_base: Option<String>,
        device: DeviceId,
        speaker: Option<String>,
        media_player: Option<u32>,
    ) -> (Self, Thoughts) {
        let (thoughts_tx, thoughts) = mpsc::channel(8);
        let voice = Self {
            device,
            window,
            media_base: media_base.map(|b| b.trim_end_matches('/').to_owned()),
            speaker: speaker.filter(|s| !s.trim().is_empty()),
            media_player,
            heard_at: None,
            waiting_used: false,
            waiting: None,
            waiting_answer: None,
            spoken_by_speaker: None,
            run: None,
            conversation: Vec::new(),
            conversation_id: String::new(),
            continuing: None,
            closing: false,
            generation: 0,
            thoughts_tx,
            visual: None,
            media_state: 0,
            awaiting_reset: false,
        };
        (voice, thoughts)
    }

    /// When something must happen even if the device says nothing.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        [
            self.run.as_ref().and_then(|r| r.speech_by),
            self.continuing,
            self.waiting.as_ref().map(Waiting::deadline),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn state(ctx: &DriverCtx, id: &DeviceId, state: &str) {
        ctx.set_state(id, "state", Value::Text(state.into()));
    }

    async fn event(tx: &mut Outbox, event: VoiceEvent, data: &[(&str, &str)]) -> Sent {
        tx.send(api::VOICE_EVENT, &api::voice_event(event, data))
            .await
    }

    /// The device starts listening (or stops).
    pub(crate) async fn on_request(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        request: &VoiceRequest,
    ) -> Sent {
        self.generation += 1;
        self.stop_visual();
        self.stop_waiting(tx).await?;
        self.heard_at = None;
        self.waiting_used = false;
        if !request.start {
            self.forget();
            Self::state(ctx, id, "idle");
            // The firmware waits for the end of the run: without it, a stop while
            // Moli thinks leaves it thinking for good, its lights blinking and deaf
            // to its wake word, and a stop while it listens leaves its lights on.
            return Self::event(tx, VoiceEvent::RunEnd, &[]).await;
        }
        if ctx.voice_brain().is_none() || self.media_base.is_none() {
            tracing::warn!(instance = %ctx.instance(), "voice request: no assistant or no media_base");
            Self::state(ctx, id, "idle");
            return tx
                .send(api::VOICE_RESPONSE, &api::voice_response(true))
                .await;
        }
        let continued = self
            .continuing
            .take()
            .is_some_and(|by| Instant::now() <= by);
        if !continued {
            self.conversation.clear();
            self.conversation_id = new_id();
            if !request.wake_word.is_empty() {
                ctx.set_state(
                    id,
                    "wake_word",
                    Value::Text(request.wake_word.as_str().into()),
                );
            }
        }
        tx.send(api::VOICE_RESPONSE, &api::voice_response(false))
            .await?;
        Self::event(tx, VoiceEvent::RunStart, &[]).await?;
        if continued && std::mem::take(&mut self.closing) {
            return self.end(ctx, id, tx, true).await;
        }
        Self::event(tx, VoiceEvent::SttStart, &[]).await?;
        self.run = Some(Run {
            vad: Vad::default(),
            pcm: Vec::new(),
            length: Duration::ZERO,
            speech_by: Some(Instant::now() + self.window),
            ended: false,
        });
        Self::state(ctx, id, "listening");
        Ok(())
    }

    /// What the microphone heard: the sentence's start and end.
    pub(crate) async fn on_audio(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        pcm: &[u8],
    ) -> Sent {
        let Some(run) = self.run.as_mut().filter(|r| !r.ended) else {
            return Ok(());
        };
        run.pcm.extend_from_slice(pcm);
        run.length += vad::length(pcm);
        let edge = run.vad.push(pcm);
        if edge == Some(Edge::Start) {
            run.speech_by = None;
            Self::event(tx, VoiceEvent::SttVadStart, &[]).await?;
        }
        let too_long = run.length >= MAX_UTTERANCE
            || run
                .vad
                .heard()
                .speech_at
                .is_some_and(|at| run.length >= at + MAX_SENTENCE);
        if edge != Some(Edge::End) && !too_long {
            return Ok(());
        }
        run.log(ctx, if too_long { "cut" } else { "silence" });
        run.ended = true;
        run.speech_by = None;
        let wav = sound::wav(&std::mem::take(&mut run.pcm), RATE);
        Self::event(tx, VoiceEvent::SttVadEnd, &[]).await?;
        Self::state(ctx, id, "thinking");
        let Some(brain) = ctx.voice_brain() else {
            return self.fail(ctx, id, tx, "no assistant").await;
        };
        self.think(brain, wav);
        Ok(())
    }

    /// Hear, then (unless it closes the conversation) answer: in the
    /// background, the device's messages keep flowing meanwhile.
    fn think(&self, brain: Arc<dyn VoiceBrain>, wav: Vec<u8>) {
        let generation = self.generation;
        let conversation = self.conversation.clone();
        let tx = self.thoughts_tx.clone();
        let device = self.device.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let text = match brain.hear(wav).await {
                Ok(text) => text.trim().to_owned(),
                Err(e) => {
                    let _ = tx.send((generation, Thought::Failed(e))).await;
                    return;
                }
            };
            let heard_ms = started.elapsed().as_millis();
            let _ = tx.send((generation, Thought::Heard(text.clone()))).await;
            if text.is_empty() || brain.is_goodbye(&text) {
                return;
            }
            let mut lines = conversation;
            lines.push(Said {
                who: Speaker::Person,
                text,
            });
            let (words_tx, mut words) = mpsc::unbounded_channel();
            let answer = brain.answer(&device, lines, words_tx);
            tokio::pin!(answer);
            let thought = loop {
                tokio::select! {
                    biased;
                    Some(said) = words.recv() => {
                        let _ = tx.send((generation, Thought::Meanwhile(said))).await;
                    }
                    answer = &mut answer => break match answer {
                        Ok(answer) => Thought::Answered(answer),
                        Err(e) => Thought::Failed(e),
                    },
                }
            };
            tracing::info!(
                heard_ms,
                answered_ms = started.elapsed().as_millis() - heard_ms,
                "satellite turn"
            );
            let _ = tx.send((generation, thought)).await;
        });
    }

    /// A step of the thinking task.
    pub(crate) async fn on_thought(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        generation: u64,
        thought: Thought,
    ) -> Sent {
        if generation != self.generation {
            return Ok(());
        }
        match thought {
            Thought::Heard(text) => {
                self.heard_at = Some(Instant::now());
                let brain = ctx.voice_brain();
                Self::event(tx, VoiceEvent::SttEnd, &[("text", &text)]).await?;
                // Nothing understood, or a closing phrase: the conversation ends.
                if text.is_empty()
                    && let Some(brain) = &brain
                {
                    brain.heard_nothing(None);
                }
                if text.is_empty() || brain.is_some_and(|b| b.is_goodbye(&text)) {
                    return self.end(ctx, id, tx, false).await;
                }
                self.conversation.push(Said {
                    who: Speaker::Person,
                    text,
                });
                Self::event(tx, VoiceEvent::IntentStart, &[]).await
            }
            Thought::Meanwhile(words) => {
                // Preserve the external speaker's own queue.
                if let (Some(speaker), Some(brain)) = (self.speaker.clone(), ctx.voice_brain()) {
                    tokio::spawn(async move {
                        if let Err(why) = brain.say_on(&speaker, &words).await {
                            tracing::debug!(error = %why, "the waiting words were not said");
                        }
                    });
                } else if !self.waiting_used
                    && self.media_player.is_some()
                    && let Some(heard_at) = self.heard_at
                    && !words.trim().is_empty()
                    && words.chars().count() <= 160
                {
                    self.waiting_used = true;
                    self.waiting = Some(Waiting::Pending {
                        words,
                        by: heard_at + WAIT_BEFORE_WORDS,
                    });
                }
                Ok(())
            }
            Thought::Answered(answer) => {
                self.heard_at = None;
                if let Some(Waiting::Playing { by, .. }) = &mut self.waiting {
                    *by = (*by).min(Instant::now() + WAIT_FOR_FINAL);
                    self.waiting_answer = Some(answer);
                    return Ok(());
                }
                self.waiting = None;
                self.deliver_answer(ctx, id, tx, answer).await
            }
            Thought::Spoken(said) => {
                let Some((reply, closes)) = self.spoken_by_speaker.take() else {
                    return Ok(());
                };
                if said {
                    let Some(silence) = self.publish(ctx, sound::silence()) else {
                        return self.fail(ctx, id, tx, "no silence to play").await;
                    };
                    return self.answered(ctx, id, tx, &silence, closes).await;
                }
                self.play_answer(ctx, id, tx, &reply, closes).await
            }
            Thought::Failed(why) => self.fail(ctx, id, tx, &why).await,
        }
    }

    async fn deliver_answer(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        answer: Answer,
    ) -> Sent {
        let Answer {
            text: reply,
            closes,
        } = answer;
        // Closed without words: the chime, now.
        if closes && reply.trim().is_empty() {
            return self.end(ctx, id, tx, false).await;
        }
        self.conversation.push(Said {
            who: Speaker::Moli,
            text: reply.clone(),
        });
        let conversation_id = self.conversation_id.clone();
        Self::event(
            tx,
            VoiceEvent::IntentEnd,
            &[
                ("conversation_id", &conversation_id),
                ("continue_conversation", "1"),
            ],
        )
        .await?;
        // The device shows it is answering, whoever says it.
        Self::event(tx, VoiceEvent::TtsStart, &[("text", &reply)]).await?;
        Self::state(ctx, id, "speaking");
        if let (Some(speaker), Some(brain)) = (self.speaker.clone(), ctx.voice_brain()) {
            // The speaker says it; the device waits, and listens again
            // only once it has (it would hear the answer otherwise).
            self.spoken_by_speaker = Some((reply.clone(), closes));
            let (generation, thoughts) = (self.generation, self.thoughts_tx.clone());
            let instance = ctx.instance().clone();
            tokio::spawn(async move {
                let said = brain.say_on(&speaker, &reply).await;
                if let Err(why) = &said {
                    tracing::warn!(%instance, error = %why, "the speaker did not say the answer: the device says it");
                }
                let _ = thoughts
                    .send((generation, Thought::Spoken(said.is_ok())))
                    .await;
            });
            return Ok(());
        }
        self.play_answer(ctx, id, tx, &reply, closes).await
    }

    /// Only an observed announcement followed by a non-announcing state ends it.
    /// Idle updates received before playback starts must not release the answer.
    pub(crate) async fn on_media_state(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        state: u64,
    ) -> Sent {
        if let Some(Waiting::Playing { started, by }) = &mut self.waiting {
            if state == 4 {
                if !*started {
                    *started = true;
                    if self.waiting_answer.is_none() {
                        *by = Instant::now() + WAIT_PLAYER_END;
                    }
                }
            } else if *started && (1..=6).contains(&state) {
                // Returning to background PLAYING is still the end of this
                // announcement, even when the final answer is not ready yet.
                self.stop_visual();
                self.waiting = None;
                if let Some(answer) = self.waiting_answer.take() {
                    return self.deliver_answer(ctx, id, tx, answer).await;
                }
            }
        }
        Ok(())
    }

    async fn stop_waiting(&mut self, tx: &mut Outbox) -> Sent {
        if matches!(self.waiting.take(), Some(Waiting::Playing { .. }))
            && let Some(key) = self.media_player
        {
            self.stop_visual();
            self.awaiting_reset = true;
            tx.send(api::MEDIA_PLAYER_COMMAND, &api::stop_announcement(key))
                .await?;
        }
        self.waiting_answer = None;
        Ok(())
    }

    /// The device says the answer itself.
    async fn play_answer(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        reply: &str,
        closes: bool,
    ) -> Sent {
        let announcement = match (ctx.voice_brain(), &self.media_base) {
            // TTS_END uses the firmware's announcement player too;
            // a conversation does not give it a separate WAV decoder.
            (Some(brain), Some(base)) => brain.announcement_for(base, reply, id),
            _ => None,
        };
        let Some(announcement) = announcement else {
            return self.fail(ctx, id, tx, "no voice for the answer").await;
        };
        self.set_visual(announcement.visual);
        self.answered(ctx, id, tx, &announcement.url, closes).await
    }

    /// The device plays `url` (the answer, or a silence once a speaker said
    /// it), then listens again.
    async fn answered(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        url: &str,
        closes: bool,
    ) -> Sent {
        Self::event(tx, VoiceEvent::TtsEnd, &[("url", url)]).await?;
        Self::event(tx, VoiceEvent::RunEnd, &[]).await?;
        self.run = None;
        // Listening again is the device's move once the answer has played
        // (closing too: its new request is answered with the chime).
        self.continuing = Some(Instant::now() + Duration::from_secs(60));
        self.closing = closes;
        Self::state(ctx, id, "speaking");
        Ok(())
    }

    /// A sound the device fetches: its address.
    fn publish(&self, ctx: &DriverCtx, flac: Vec<u8>) -> Option<String> {
        let base = self.media_base.as_ref()?;
        let name = ctx.media_publisher().publish(
            "flac",
            Image {
                content_type: "audio/flac".into(),
                bytes: flac,
            },
        )?;
        Some(format!("{base}/api/media/{name}"))
    }

    /// The answer (or the chime) has played.
    pub(crate) fn on_played(&mut self, ctx: &DriverCtx, id: &DeviceId) {
        // Waiting words use the media pipeline, not the voice run. A late
        // VoiceAssistantAnnounceFinished belongs to an earlier run.
        if self.waiting.is_some() {
            return;
        }
        self.stop_visual();
        if self.continuing.is_some() {
            // The device asks to listen again now, or the conversation is over.
            self.continuing = Some(Instant::now() + CONTINUE_WAIT);
            Self::state(ctx, id, "listening");
        } else if self.run.is_none() {
            Self::state(ctx, id, "idle");
        }
    }

    /// Nothing came in time: no sentence in the window, or no new request
    /// after an answer.
    pub(crate) async fn on_deadline(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
    ) -> Sent {
        let now = Instant::now();
        if self.waiting.as_ref().is_some_and(|w| now >= w.deadline()) {
            match self.waiting.take() {
                Some(Waiting::Pending { words, .. }) => {
                    if let (Some(key), Some(brain), Some(base)) =
                        (self.media_player, ctx.voice_brain(), &self.media_base)
                        && let Some(announcement) = brain.announcement_for(base, &words, id)
                    {
                        self.set_visual(announcement.visual);
                        tx.send(
                            api::MEDIA_PLAYER_COMMAND,
                            &api::announce(key, &announcement.url),
                        )
                        .await?;
                        self.waiting = Some(Waiting::Playing {
                            started: false,
                            by: now + WAIT_PLAYER_START,
                        });
                    }
                }
                Some(playing @ Waiting::Playing { .. }) => {
                    let answer = self.waiting_answer.take();
                    self.waiting = Some(playing);
                    self.stop_waiting(tx).await?;
                    if let Some(answer) = answer {
                        return self.deliver_answer(ctx, id, tx, answer).await;
                    }
                }
                None => {}
            }
        }
        if let Some(run) = self
            .run
            .as_ref()
            .filter(|r| r.speech_by.is_some_and(|by| now >= by))
        {
            run.log(ctx, "no voice");
            if let Some(brain) = ctx.voice_brain() {
                brain.heard_nothing(Some(sound::wav(&run.pcm, RATE)));
            }
            return self.end(ctx, id, tx, true).await;
        }
        if self.continuing.is_some_and(|by| now >= by) {
            self.forget();
            Self::state(ctx, id, "idle");
        }
        Ok(())
    }

    /// The button's double press: the conversation ends now.
    pub(crate) async fn on_button(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        event: &str,
    ) -> Sent {
        if event != "double_press" || (self.run.is_none() && self.continuing.is_none()) {
            return Ok(());
        }
        let listening = self.run.as_ref().is_some_and(|r| !r.ended);
        if self.run.is_some() {
            self.end(ctx, id, tx, listening).await
        } else {
            self.forget();
            Self::state(ctx, id, "idle");
            Ok(())
        }
    }

    /// The end of a conversation: the device stops listening and plays the chime.
    async fn end(
        &mut self,
        ctx: &DriverCtx,
        id: &DeviceId,
        tx: &mut Outbox,
        stop_mic: bool,
    ) -> Sent {
        self.generation += 1;
        self.stop_waiting(tx).await?;
        if stop_mic {
            Self::event(tx, VoiceEvent::SttVadEnd, &[]).await?;
        }
        let conversation_id = self.conversation_id.clone();
        Self::event(
            tx,
            VoiceEvent::IntentEnd,
            &[
                ("conversation_id", &conversation_id),
                ("continue_conversation", "0"),
            ],
        )
        .await?;
        let chime = self.publish(ctx, sound::chime());
        if let Some(url) = &chime {
            Self::event(tx, VoiceEvent::TtsEnd, &[("url", url)]).await?;
        }
        Self::event(tx, VoiceEvent::RunEnd, &[]).await?;
        self.forget();
        Self::state(ctx, id, if chime.is_some() { "speaking" } else { "idle" });
        tracing::info!(instance = %ctx.instance(), "satellite conversation over");
        Ok(())
    }

    /// Something failed: the device is told (it stops), the conversation forgotten.
    async fn fail(&mut self, ctx: &DriverCtx, id: &DeviceId, tx: &mut Outbox, why: &str) -> Sent {
        tracing::warn!(instance = %ctx.instance(), error = why, "satellite turn failed");
        self.generation += 1;
        self.stop_waiting(tx).await?;
        Self::event(
            tx,
            VoiceEvent::Error,
            &[("code", "moli-error"), ("message", why)],
        )
        .await?;
        Self::event(tx, VoiceEvent::RunEnd, &[]).await?;
        self.forget();
        Self::state(ctx, id, "idle");
        Ok(())
    }

    fn forget(&mut self) {
        self.stop_visual();
        self.heard_at = None;
        self.waiting_used = false;
        self.waiting = None;
        self.waiting_answer = None;
        self.run = None;
        self.spoken_by_speaker = None;
        self.continuing = None;
        self.closing = false;
        self.conversation.clear();
    }

    pub(crate) fn set_visual(&mut self, visual: Option<VoiceVisual>) {
        self.stop_visual();
        self.visual = visual;
    }

    fn stop_visual(&mut self) {
        if let Some(visual) = self.visual.take() {
            visual.stop();
        }
    }

    /// An actual player transition, independent of the conversation's
    /// `speaking` state. ESPHome reports its pipeline state, not DAC position.
    pub(crate) fn on_player_visual(&mut self, state: u64) {
        let previous = self.media_state;
        self.media_state = state;
        if self.awaiting_reset {
            if !matches!(state, 2 | 4) {
                self.awaiting_reset = false;
            }
            return;
        }
        // Announcing (4) is distinct from music (2): an announcement may
        // interrupt music, then return to it without an idle state in between.
        if (state == 4 && previous != 4) || (state == 2 && !matches!(previous, 2 | 4)) {
            if let Some(visual) = &self.visual {
                visual.playing();
            }
        } else if (previous == 4 && state != 4) || (previous == 2 && state != 2) {
            self.stop_visual();
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop_visual();
    }
}

/// A conversation's id: random enough to never mix two.
fn new_id() -> String {
    use ring::rand::SecureRandom as _;
    let mut raw = [0u8; 8];
    let _ = ring::rand::SystemRandom::new().fill(&mut raw);
    raw.iter().fold(String::with_capacity(16), |mut s, b| {
        let _ = std::fmt::Write::write_fmt(&mut s, format_args!("{b:02x}"));
        s
    })
}
