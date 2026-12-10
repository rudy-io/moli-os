//! A satellite whose announcement player only decodes FLAC. Voice answers
//! and the closing sound take that same player, including in conversation.

use std::io::Cursor;

use moli_core::InstanceId;
use moli_net::proto;
use moli_runtime::{BoxFuture, Driver, Hub, HubOptions, spawn_driver};
use symphonia_bundle_flac::{FlacDecoder, FlacReader};
use symphonia_core::codecs::audio::{AudioDecoder as _, AudioDecoderOptions};
use symphonia_core::formats::{FormatOptions, FormatReader as _, TrackType};
use symphonia_core::io::{MediaSourceStream, MediaSourceStreamOptions};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{frame, noise};

#[test]
fn a_clip_waits_for_a_fresh_player_start_and_cannot_revive_after_stop() {
    use moli_core::{Event, VoicePhase};
    let hub = Hub::new(HubOptions::default()).unwrap();
    let mut events = hub.subscribe();
    let (mut voice, _) = Voice::new(
        Duration::from_secs(8),
        None,
        "voice:test".into(),
        None,
        None,
    );
    // A player already busy (music or the previous answer) is no new start.
    voice.on_player_visual(2);
    let old = hub.voice_visual("voice:test".into()).unwrap();
    voice.set_visual(Some(old.clone()));
    voice.on_player_visual(2);
    assert!(events.try_recv().is_err());
    voice.on_player_visual(1);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::VoiceVisual {
            phase: VoicePhase::Stopped,
            ..
        }
    ));
    let current = hub.voice_visual("voice:test".into()).unwrap();
    voice.set_visual(Some(current.clone()));
    assert!(events.try_recv().is_err(), "preparing is not playing");
    voice.on_player_visual(4);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::VoiceVisual {
            phase: VoicePhase::Playing,
            ..
        }
    ));
    voice.on_player_visual(2);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::VoiceVisual {
            phase: VoicePhase::Stopped,
            ..
        }
    ));
    voice.forget();
    old.playing();
    current.playing();
    voice.on_player_visual(2);
    assert!(events.try_recv().is_err());
}

#[test]
fn an_announcement_over_music_starts_and_stops_before_music_resumes() {
    use moli_core::{Event, VoicePhase};
    let hub = Hub::new(HubOptions::default()).unwrap();
    let mut events = hub.subscribe();
    let (mut voice, _) = Voice::new(
        Duration::from_secs(8),
        None,
        "voice:test".into(),
        None,
        None,
    );
    voice.on_player_visual(2);
    let visual = hub.voice_visual("voice:test".into()).unwrap();
    voice.set_visual(Some(visual.clone()));
    voice.on_player_visual(2);
    assert!(events.try_recv().is_err(), "ongoing music is not our clip");
    voice.on_player_visual(4);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::VoiceVisual {
            phase: VoicePhase::Playing,
            ..
        }
    ));
    voice.on_player_visual(4);
    assert!(
        events.try_recv().is_err(),
        "duplicate announcement feedback"
    );
    voice.on_player_visual(2);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::VoiceVisual {
            phase: VoicePhase::Stopped,
            ..
        }
    ));
    visual.playing();
    voice.on_player_visual(2);
    assert!(
        events.try_recv().is_err(),
        "resumed music cannot revive a clip"
    );
}

#[test]
fn disconnecting_the_satellite_closes_its_visual_clip() {
    use moli_core::{Event, VoicePhase};
    let hub = Hub::new(HubOptions::default()).unwrap();
    let mut events = hub.subscribe();
    let (mut voice, _) = Voice::new(
        Duration::from_secs(8),
        None,
        "voice:test".into(),
        None,
        None,
    );
    voice.set_visual(hub.voice_visual("voice:test".into()));
    drop(voice);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::VoiceVisual {
            phase: VoicePhase::Stopped,
            ..
        }
    ));
}

#[derive(Debug)]
struct Brain;

#[derive(Debug)]
struct VisualBrain(Hub);

impl VoiceBrain for VisualBrain {
    fn hear(&self, wav: Vec<u8>) -> BoxFuture<'_, Result<String, String>> {
        Brain.hear(wav)
    }
    fn answer(
        &self,
        satellite: &DeviceId,
        lines: Vec<Said>,
        meanwhile: moli_runtime::voice::Meanwhile,
    ) -> BoxFuture<'_, Result<Answer, String>> {
        Brain.answer(satellite, lines, meanwhile)
    }
    fn voice_url(&self, base: &str, text: &str) -> Option<String> {
        Brain.voice_url(base, text)
    }
    fn is_goodbye(&self, text: &str) -> bool {
        Brain.is_goodbye(text)
    }
    fn announcement_for(
        &self,
        base: &str,
        text: &str,
        device: &DeviceId,
    ) -> Option<moli_runtime::voice::Announcement> {
        Some(moli_runtime::voice::Announcement {
            url: Brain.announcement_url(base, text)?,
            visual: self.0.voice_visual(device.clone()),
        })
    }
}

impl VoiceBrain for Brain {
    fn hear(&self, _: Vec<u8>) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { panic!("no microphone or model in this playback test") })
    }

    fn answer(
        &self,
        _: &moli_core::DeviceId,
        _: Vec<Said>,
        _: moli_runtime::voice::Meanwhile,
    ) -> BoxFuture<'_, Result<Answer, String>> {
        Box::pin(async { panic!("the answer is already known") })
    }

    fn voice_url(&self, base: &str, _: &str) -> Option<String> {
        Some(format!("{base}/answer.wav"))
    }

    fn announcement_url(&self, base: &str, _: &str) -> Option<String> {
        Some(format!("{base}/answer.flac"))
    }

    fn is_goodbye(&self, _: &str) -> bool {
        false
    }
}

#[derive(Debug)]
struct Playback {
    answer: bool,
    urls: mpsc::Sender<String>,
}

impl Driver for Playback {
    fn kind(&self) -> &'static str {
        "esphome-playback-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let client = TcpStream::connect(listener.local_addr()?).await?;
            let (device, _) = listener.accept().await?;
            let (initiator, first) = noise::Initiator::start(&[0; 32], noise::PROLOGUE)?;
            let (second, responder) = noise::respond(&[0; 32], noise::PROLOGUE, &first)?;
            let session = initiator.finish(&second)?;
            let (_, write) = client.into_split();
            let mut tx = frame::Sender::new(write, session.send);
            let mut rx = frame::Receiver::new(device, responder.receive);
            let (mut voice, _) = Voice::new(
                Duration::from_secs(8),
                Some("http://media.example.test".to_owned()),
                moli_core::DeviceId::from("esphome:aabbccddeeff"),
                None,
                Some(42),
            );
            let id = ctx.device_id("aabbccddeeff");
            if self.answer {
                voice
                    .on_thought(
                        ctx,
                        &id,
                        &mut tx,
                        0,
                        Thought::Answered(Answer {
                            text: "The weather is fine.".to_owned(),
                            closes: false,
                        }),
                    )
                    .await?;
            } else {
                voice.end(ctx, &id, &mut tx, false).await?;
            }
            loop {
                let (kind, payload) = rx.next().await?;
                assert_eq!(kind, api::VOICE_EVENT);
                let event = proto::parse(&payload).unwrap();
                if event.uint(1) == Some(VoiceEvent::TtsEnd as u64) {
                    let url = event
                        .all_msgs(2)
                        .find(|arg| arg.str(1) == Some("url"))
                        .unwrap()
                        .str(2)
                        .unwrap()
                        .to_owned();
                    self.urls.send(url).await?;
                    break;
                }
            }
            ctx.cancelled().await;
            Ok(())
        })
    }
}

/// Decode the media selected by the actual encrypted TTS_END event. Like a
/// firmware without WAV, this player rejects that format before playback.
async fn play(answer: bool) -> (u32, Vec<i16>) {
    let hub = Hub::new(HubOptions::default()).unwrap();
    hub.set_voice_brain(Arc::new(Brain));
    let (urls, mut received) = mpsc::channel(1);
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("voice"),
        Arc::new(Playback { answer, urls }),
        cancel.clone(),
    );
    let url = tokio::time::timeout(Duration::from_secs(3), received.recv())
        .await
        .expect("a TTS_END event")
        .unwrap();
    cancel.cancel();
    assert!(
        url.rsplit_once('.')
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("flac")),
        "the player cannot decode WAV: {url}"
    );
    let bytes = if answer {
        assert_eq!(url, "http://media.example.test/answer.flac");
        // A prepared answer, supplied without calling a speech provider.
        moli_audio::flac::encode(&[0, 1000, -1000, 500, 0], 24_000)
    } else {
        let media = hub
            .published_media(url.rsplit('/').next().unwrap())
            .unwrap();
        assert_eq!(media.content_type, "audio/flac");
        media.bytes
    };
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes)),
        MediaSourceStreamOptions::default(),
    );
    let mut reader = FlacReader::try_new(source, FormatOptions::default()).unwrap();
    let params = reader
        .default_track(TrackType::Audio)
        .unwrap()
        .codec_params
        .as_ref()
        .unwrap()
        .audio()
        .unwrap()
        .clone();
    let mut decoder = FlacDecoder::try_new(&params, &AudioDecoderOptions::default()).unwrap();
    let mut samples = Vec::new();
    while let Some(packet) = reader.next_packet().unwrap() {
        let mut chunk: Vec<i16> = Vec::new();
        decoder
            .decode(&packet)
            .unwrap()
            .copy_to_vec_interleaved(&mut chunk);
        samples.extend(chunk);
    }
    (params.sample_rate.unwrap(), samples)
}

/// The device's button stops a request; what the device receives then.
#[derive(Debug)]
struct Stopped {
    thinking: bool,
    events: mpsc::Sender<u64>,
}

impl Driver for Stopped {
    fn kind(&self) -> &'static str {
        "esphome-stop-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let client = TcpStream::connect(listener.local_addr()?).await?;
            let (device, _) = listener.accept().await?;
            let (initiator, first) = noise::Initiator::start(&[0; 32], noise::PROLOGUE)?;
            let (second, responder) = noise::respond(&[0; 32], noise::PROLOGUE, &first)?;
            let session = initiator.finish(&second)?;
            let (_, write) = client.into_split();
            let mut tx = frame::Sender::new(write, session.send);
            let mut rx = frame::Receiver::new(device, responder.receive);
            let (mut voice, _) = Voice::new(
                Duration::from_secs(8),
                Some("http://media.example.test".to_owned()),
                moli_core::DeviceId::from("esphome:aabbccddeeff"),
                None,
                Some(42),
            );
            let id = ctx.device_id("aabbccddeeff");
            voice.run = Some(Run {
                vad: Vad::default(),
                pcm: Vec::new(),
                length: Duration::ZERO,
                speech_by: None,
                ended: self.thinking,
            });
            let stop = VoiceRequest::default();
            voice.on_request(ctx, &id, &mut tx, &stop).await?;
            assert!(voice.run.is_none());
            let (kind, payload) = rx.next().await?;
            assert_eq!(kind, api::VOICE_EVENT);
            let event = proto::parse(&payload).unwrap().uint(1).unwrap();
            self.events.send(event).await?;
            ctx.cancelled().await;
            Ok(())
        })
    }
}

async fn event_after_a_stop(thinking: bool) -> u64 {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let (events, mut received) = mpsc::channel(1);
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("voice"),
        Arc::new(Stopped { thinking, events }),
        cancel.clone(),
    );
    let event = tokio::time::timeout(Duration::from_secs(3), received.recv())
        .await
        .expect("an event")
        .unwrap();
    cancel.cancel();
    event
}

/// The firmware leaves « waiting for a response » only on RUN_END: without
/// it, the device blinks for good and no longer hears its wake word.
#[tokio::test]
async fn a_stop_while_thinking_ends_the_run_for_the_device() {
    assert_eq!(event_after_a_stop(true).await, VoiceEvent::RunEnd as u64);
}

/// RUN_END also resets the lights of a stop while listening.
#[tokio::test]
async fn a_stop_while_listening_ends_the_run_for_the_device() {
    assert_eq!(event_after_a_stop(false).await, VoiceEvent::RunEnd as u64);
}

/// An answer through a speaker: the device shows it answers, waits, then
/// plays a silence once the speaker said it, or the answer if it did not.
#[derive(Debug)]
struct ThroughSpeaker {
    said: bool,
    events: mpsc::Sender<(u64, Option<String>)>,
}

impl Driver for ThroughSpeaker {
    fn kind(&self) -> &'static str {
        "esphome-speaker-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let client = TcpStream::connect(listener.local_addr()?).await?;
            let (device, _) = listener.accept().await?;
            let (initiator, first) = noise::Initiator::start(&[0; 32], noise::PROLOGUE)?;
            let (second, responder) = noise::respond(&[0; 32], noise::PROLOGUE, &first)?;
            let session = initiator.finish(&second)?;
            let (_, write) = client.into_split();
            let mut tx = frame::Sender::new(write, session.send);
            let mut rx = frame::Receiver::new(device, responder.receive);
            let (mut voice, _) = Voice::new(
                Duration::from_secs(8),
                Some("http://media.example.test".to_owned()),
                moli_core::DeviceId::from("esphome:aabbccddeeff"),
                Some("speaker:one/announce".to_owned()),
                Some(42),
            );
            let id = ctx.device_id("aabbccddeeff");
            let answer = Thought::Answered(Answer {
                text: "The weather is fine.".to_owned(),
                closes: false,
            });
            voice.on_thought(ctx, &id, &mut tx, 0, answer).await?;
            assert!(voice.spoken_by_speaker.is_some(), "waits for the speaker");
            let spoken = Thought::Spoken(self.said);
            voice.on_thought(ctx, &id, &mut tx, 0, spoken).await?;
            loop {
                let (kind, payload) = rx.next().await?;
                assert_eq!(kind, api::VOICE_EVENT);
                let event = proto::parse(&payload).unwrap();
                let url = event
                    .all_msgs(2)
                    .find(|arg| arg.str(1) == Some("url"))
                    .and_then(|arg| arg.str(2))
                    .map(str::to_owned);
                let kind = event.uint(1).unwrap();
                self.events.send((kind, url)).await?;
                if kind == VoiceEvent::RunEnd as u64 {
                    break;
                }
            }
            ctx.cancelled().await;
            Ok(())
        })
    }
}

async fn through_speaker(said: bool) -> Vec<(u64, Option<String>)> {
    let hub = Hub::new(HubOptions::default()).unwrap();
    hub.set_voice_brain(Arc::new(Brain));
    let (events, mut received) = mpsc::channel(16);
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("voice"),
        Arc::new(ThroughSpeaker { said, events }),
        cancel.clone(),
    );
    let mut all = Vec::new();
    while let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(3), received.recv()).await
    {
        let end = event.0 == VoiceEvent::RunEnd as u64;
        all.push(event);
        if end {
            break;
        }
    }
    cancel.cancel();
    all
}

#[tokio::test]
async fn a_speaker_says_the_answer_and_the_device_plays_a_silence() {
    let events = through_speaker(true).await;
    let kinds: Vec<u64> = events.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(
        kinds,
        [
            VoiceEvent::IntentEnd as u64,
            VoiceEvent::TtsStart as u64,
            VoiceEvent::TtsEnd as u64,
            VoiceEvent::RunEnd as u64
        ]
    );
    let url = events[2].1.clone().unwrap();
    assert!(
        url.starts_with("http://media.example.test/api/media/"),
        "a silence, not the answer: {url}"
    );
}

#[tokio::test]
async fn the_device_says_the_answer_when_the_speaker_did_not() {
    let events = through_speaker(false).await;
    let url = events
        .iter()
        .find(|(kind, _)| *kind == VoiceEvent::TtsEnd as u64)
        .and_then(|(_, url)| url.clone())
        .unwrap();
    assert_eq!(url, "http://media.example.test/answer.flac");
}

#[tokio::test]
async fn a_conversation_answer_reaches_a_flac_only_player() {
    let (rate, samples) = play(true).await;
    assert_eq!(rate, 24_000);
    assert_eq!(samples, [0, 1000, -1000, 500, 0]);
}

#[tokio::test]
async fn the_closing_chime_reaches_a_flac_only_player() {
    let (rate, samples) = play(false).await;
    assert_eq!(rate, 22_050);
    assert_eq!(samples.len(), 7276, "the complete 330 ms chime");
    assert_eq!(samples[0], 0);
    assert!(samples.iter().any(|sample| sample.abs() > 1000));
}

#[derive(Debug)]
struct WaitingWords {
    result: mpsc::Sender<bool>,
}

impl Driver for WaitingWords {
    fn kind(&self) -> &'static str {
        "esphome-wait-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let client = TcpStream::connect(listener.local_addr()?).await?;
            let (_device, _) = listener.accept().await?;
            let (initiator, first) = noise::Initiator::start(&[0; 32], noise::PROLOGUE)?;
            let (second, _) = noise::respond(&[0; 32], noise::PROLOGUE, &first)?;
            let session = initiator.finish(&second)?;
            let (_, write) = client.into_split();
            let mut tx = frame::Sender::new(write, session.send);
            let (mut voice, _) = Voice::new(
                Duration::from_secs(8),
                Some("http://media.example.test".to_owned()),
                DeviceId::from("esphome:aabbccddeeff"),
                None,
                Some(42),
            );
            let id = ctx.device_id("aabbccddeeff");
            voice
                .on_thought(
                    ctx,
                    &id,
                    &mut tx,
                    0,
                    Thought::Heard("What is the weather?".into()),
                )
                .await?;
            voice
                .on_thought(
                    ctx,
                    &id,
                    &mut tx,
                    0,
                    Thought::Meanwhile("Let me check.".into()),
                )
                .await?;
            self.result.send(voice.deadline().is_some()).await?;
            ctx.cancelled().await;
            Ok(())
        })
    }
}

#[tokio::test]
async fn waiting_words_are_scheduled_on_the_satellite_without_a_speaker() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    hub.set_voice_brain(Arc::new(Brain));
    let (result, mut received) = mpsc::channel(1);
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("voice"),
        Arc::new(WaitingWords { result }),
        cancel.clone(),
    );
    let scheduled = tokio::time::timeout(Duration::from_secs(3), received.recv())
        .await
        .unwrap()
        .unwrap();
    cancel.cancel();
    assert!(
        scheduled,
        "waiting words must not be silently discarded without a speaker"
    );
}

#[derive(Clone, Copy, Debug)]
enum WaitCase {
    Finished,
    FinishedToMusic,
    Fast,
    Stop,
    Restart,
    NeverStarts,
    NeverFinishes,
    Failed,
}

#[derive(Debug)]
struct WaitProtocol {
    case: WaitCase,
    done: mpsc::Sender<()>,
}

type DeviceInbox = frame::Receiver<TcpStream>;

async fn expect_voice(rx: &mut DeviceInbox, expected: VoiceEvent) {
    let (kind, payload) = rx.next().await.unwrap();
    assert_eq!(kind, api::VOICE_EVENT);
    assert_eq!(
        proto::parse(&payload).unwrap().uint(1),
        Some(expected as u64)
    );
}

async fn expect_stop(rx: &mut DeviceInbox) {
    let (kind, payload) = rx.next().await.unwrap();
    assert_eq!(kind, api::MEDIA_PLAYER_COMMAND);
    let msg = proto::parse(&payload).unwrap();
    assert_eq!(msg.fixed32(1), Some(42));
    assert!(msg.bool(2));
    assert_eq!(msg.uint(3), Some(2));
    assert!(
        msg.bool(8) && msg.bool(9),
        "stop announcements, not background music"
    );
}

async fn expect_final(rx: &mut DeviceInbox) {
    expect_voice(rx, VoiceEvent::IntentEnd).await;
    expect_voice(rx, VoiceEvent::TtsStart).await;
    expect_voice(rx, VoiceEvent::TtsEnd).await;
    expect_voice(rx, VoiceEvent::RunEnd).await;
}

async fn expect_no_packet(rx: &mut DeviceInbox) {
    assert!(
        tokio::time::timeout(Duration::from_millis(15), rx.next())
            .await
            .is_err()
    );
}

impl Driver for WaitProtocol {
    fn kind(&self) -> &'static str {
        "esphome-wait-protocol-test"
    }

    #[allow(clippy::too_many_lines)] // one encrypted waiting-to-final protocol exchange
    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let client = TcpStream::connect(listener.local_addr()?).await?;
            let (device, _) = listener.accept().await?;
            let (initiator, first) = noise::Initiator::start(&[0; 32], noise::PROLOGUE)?;
            let (second, responder) = noise::respond(&[0; 32], noise::PROLOGUE, &first)?;
            let session = initiator.finish(&second)?;
            let (_, write) = client.into_split();
            let mut tx = frame::Sender::new(write, session.send);
            let mut rx = frame::Receiver::new(device, responder.receive);
            let (mut voice, _) = Voice::new(
                Duration::from_secs(8),
                Some("http://media.example.test".into()),
                DeviceId::from("esphome:aabbccddeeff"),
                None,
                Some(42),
            );
            let id = ctx.device_id("aabbccddeeff");
            voice.run = Some(Run {
                vad: Vad::default(),
                pcm: Vec::new(),
                length: Duration::ZERO,
                speech_by: None,
                ended: true,
            });
            voice
                .on_thought(
                    ctx,
                    &id,
                    &mut tx,
                    0,
                    Thought::Heard("What is the weather?".into()),
                )
                .await?;
            expect_voice(&mut rx, VoiceEvent::SttEnd).await;
            expect_voice(&mut rx, VoiceEvent::IntentStart).await;
            voice
                .on_thought(
                    ctx,
                    &id,
                    &mut tx,
                    0,
                    Thought::Meanwhile("Let me check.".into()),
                )
                .await?;
            assert!(voice.deadline().unwrap() >= voice.heard_at.unwrap() + Duration::from_secs(2));
            voice.on_deadline(ctx, &id, &mut tx).await?;
            expect_no_packet(&mut rx).await;
            let answer = || {
                Thought::Answered(Answer {
                    text: "The weather is fine.".into(),
                    closes: false,
                })
            };
            if matches!(self.case, WaitCase::Fast) {
                voice.on_thought(ctx, &id, &mut tx, 0, answer()).await?;
                expect_final(&mut rx).await;
                voice
                    .on_thought(ctx, &id, &mut tx, 0, Thought::Meanwhile("Too late.".into()))
                    .await?;
                voice.on_deadline(ctx, &id, &mut tx).await?;
                expect_no_packet(&mut rx).await;
            } else {
                // Move just the pending deadline forward; no real TTS or home device.
                if let Some(Waiting::Pending { by, .. }) = &mut voice.waiting {
                    *by = Instant::now();
                }
                voice.on_deadline(ctx, &id, &mut tx).await?;
                let (kind, payload) = rx.next().await?;
                assert!(
                    voice.visual.is_some(),
                    "waiting PCM is correlated with the output"
                );
                assert_eq!(kind, api::MEDIA_PLAYER_COMMAND);
                let command = proto::parse(&payload).unwrap();
                assert_eq!(command.fixed32(1), Some(42));
                assert!(command.bool(6) && command.bool(8) && command.bool(9));
                assert_eq!(
                    command.str(7),
                    Some("http://media.example.test/answer.flac")
                );
                assert!(voice.run.as_ref().unwrap().ended, "microphone stays closed");
                assert!(voice.continuing.is_none());
                voice
                    .on_thought(
                        ctx,
                        &id,
                        &mut tx,
                        0,
                        Thought::Meanwhile("Do not repeat.".into()),
                    )
                    .await?;
                if !matches!(self.case, WaitCase::FinishedToMusic) {
                    voice.on_thought(ctx, &id, &mut tx, 0, answer()).await?;
                }
                // An old idle update, or AnnounceFinished, cannot finish the waiting phrase.
                voice.on_player_visual(1);
                voice.on_media_state(ctx, &id, &mut tx, 1).await?;
                voice.on_played(ctx, &id);
                assert!(
                    voice.visual.is_some(),
                    "late run-finished cannot close the waiting clip"
                );
                assert_eq!(
                    voice.waiting_answer.is_some(),
                    !matches!(self.case, WaitCase::FinishedToMusic)
                );
                assert!(voice.continuing.is_none());
                expect_no_packet(&mut rx).await;
                self.finish(ctx, &id, &mut voice, &mut tx, &mut rx).await?;
            }
            self.done.send(()).await?;
            ctx.cancelled().await;
            Ok(())
        })
    }
}

fn test_answer() -> Thought {
    Thought::Answered(Answer {
        text: "The weather is fine.".into(),
        closes: false,
    })
}

impl WaitProtocol {
    async fn finish(
        &self,
        ctx: &DriverCtx,
        id: &DeviceId,
        voice: &mut Voice,
        tx: &mut Outbox,
        rx: &mut DeviceInbox,
    ) -> Sent {
        match self.case {
            WaitCase::FinishedToMusic => {
                voice.on_player_visual(4);
                voice.on_media_state(ctx, id, tx, 4).await?;
                voice.on_player_visual(2);
                voice.on_media_state(ctx, id, tx, 2).await?;
                assert!(
                    voice.visual.is_none(),
                    "background music cannot keep the waiting clip open"
                );
                assert!(voice.waiting.is_none());
                voice.on_thought(ctx, id, tx, 0, test_answer()).await?;
                expect_final(rx).await;
                voice.on_player_visual(2); // still the background music, no new start
            }
            WaitCase::Finished => {
                voice.on_player_visual(4);
                voice.on_media_state(ctx, id, tx, 4).await?;
                expect_no_packet(rx).await;
                voice.on_player_visual(1);
                voice.on_media_state(ctx, id, tx, 1).await?;
                expect_final(rx).await;
                voice.on_player_visual(1);
                voice.on_media_state(ctx, id, tx, 1).await?;
                voice.on_deadline(ctx, id, tx).await?;
                expect_no_packet(rx).await;
                voice.on_player_visual(2); // the final answer's own fresh start
            }
            WaitCase::NeverStarts | WaitCase::NeverFinishes => {
                if matches!(self.case, WaitCase::NeverFinishes) {
                    voice.on_player_visual(4);
                    voice.on_media_state(ctx, id, tx, 4).await?;
                }
                assert!(voice.deadline().unwrap() <= Instant::now() + Duration::from_secs(3));
                if let Some(Waiting::Playing { by, .. }) = &mut voice.waiting {
                    *by = Instant::now();
                }
                voice.on_deadline(ctx, id, tx).await?;
                expect_stop(rx).await;
                expect_final(rx).await;
                // Late player events cannot play a second answer or stop the final one.
                voice.on_player_visual(4);
                voice.on_media_state(ctx, id, tx, 4).await?;
                voice.on_player_visual(1);
                voice.on_media_state(ctx, id, tx, 1).await?;
                expect_no_packet(rx).await;
            }
            WaitCase::Stop | WaitCase::Restart | WaitCase::Failed => {
                if matches!(self.case, WaitCase::Failed) {
                    voice
                        .on_thought(ctx, id, tx, 0, Thought::Failed("test failure".into()))
                        .await?;
                } else {
                    voice
                        .on_request(
                            ctx,
                            id,
                            tx,
                            &VoiceRequest {
                                start: matches!(self.case, WaitCase::Restart),
                                ..VoiceRequest::default()
                            },
                        )
                        .await?;
                }
                expect_stop(rx).await;
                if matches!(self.case, WaitCase::Restart) {
                    assert_eq!(rx.next().await?.0, api::VOICE_RESPONSE);
                    expect_voice(rx, VoiceEvent::RunStart).await;
                    expect_voice(rx, VoiceEvent::SttStart).await;
                } else {
                    if matches!(self.case, WaitCase::Failed) {
                        expect_voice(rx, VoiceEvent::Error).await;
                    }
                    expect_voice(rx, VoiceEvent::RunEnd).await;
                }
                assert!(voice.waiting.is_none() && voice.waiting_answer.is_none());
                voice.on_thought(ctx, id, tx, 0, test_answer()).await?;
                voice
                    .on_thought(ctx, id, tx, 0, Thought::Meanwhile("Stale words.".into()))
                    .await?;
                voice.on_player_visual(4);
                voice.on_media_state(ctx, id, tx, 4).await?;
                voice.on_player_visual(1);
                voice.on_media_state(ctx, id, tx, 1).await?;
                voice.on_deadline(ctx, id, tx).await?;
                expect_no_packet(rx).await;
            }
            WaitCase::Fast => unreachable!(),
        }
        Ok(())
    }
}

async fn waiting_protocol(case: WaitCase) {
    use moli_core::VoicePhase::{Playing, Stopped};
    let hub = Hub::new(HubOptions::default()).unwrap();
    hub.set_voice_brain(Arc::new(VisualBrain(hub.clone())));
    let mut events = hub.subscribe();
    let (done, mut received) = mpsc::channel(1);
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("voice"),
        Arc::new(WaitProtocol { case, done }),
        cancel.clone(),
    );
    let result = tokio::time::timeout(Duration::from_secs(3), received.recv()).await;
    assert!(
        matches!(result, Ok(Some(()))),
        "waiting protocol scenario {case:?} failed"
    );
    let mut visual = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let moli_core::Event::VoiceVisual { clip, phase, .. } = event {
            visual.push((clip, phase));
        }
    }
    let phases: Vec<_> = visual.iter().map(|(_, phase)| *phase).collect();
    match case {
        WaitCase::Finished => {
            assert_eq!(phases, [Playing, Stopped, Playing]);
            assert_eq!(visual[0].0, visual[1].0);
            assert_ne!(visual[0].0, visual[2].0, "next answer owns a distinct clip");
        }
        WaitCase::Fast => assert!(phases.is_empty(), "preparation never invents playing"),
        WaitCase::NeverFinishes | WaitCase::FinishedToMusic => {
            assert_eq!(phases, [Playing, Stopped]);
        }
        _ => assert_eq!(
            phases,
            [Stopped],
            "old starts after STOP cannot animate the next clip"
        ),
    }
    cancel.cancel();
}

#[tokio::test]
async fn waiting_announcement_keeps_the_microphone_closed_and_serializes_final_audio() {
    waiting_protocol(WaitCase::Finished).await;
}
#[tokio::test]
async fn waiting_clip_closes_when_music_resumes_before_the_answer_is_ready() {
    waiting_protocol(WaitCase::FinishedToMusic).await;
}
#[tokio::test]
async fn a_fast_final_answer_cancels_pending_waiting_words() {
    waiting_protocol(WaitCase::Fast).await;
}
#[tokio::test]
async fn stopping_cancels_waiting_audio_and_the_deferred_final() {
    waiting_protocol(WaitCase::Stop).await;
}
#[tokio::test]
async fn a_new_request_rejects_previous_waiting_and_answer_events() {
    waiting_protocol(WaitCase::Restart).await;
}
#[tokio::test]
async fn a_player_that_never_starts_cannot_block_the_final_answer() {
    waiting_protocol(WaitCase::NeverStarts).await;
}
#[tokio::test]
async fn a_player_that_never_finishes_is_stopped_before_the_final_answer() {
    waiting_protocol(WaitCase::NeverFinishes).await;
}
#[tokio::test]
async fn a_failed_turn_stops_waiting_audio_and_rejects_late_words() {
    waiting_protocol(WaitCase::Failed).await;
}
