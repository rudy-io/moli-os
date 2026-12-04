//! A bounded, non-blocking visual trace of *output* PCM and player feedback.
//! No audio, text, URL or media token enters this signal. Subscribers may lag
//! or disconnect without applying backpressure to speech.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use moli_core::{DeviceId, Event, VoicePhase, now_ms};
use ring::rand::{SecureRandom as _, SystemRandom};
use tokio::sync::broadcast;

pub const STEP_MS: u32 = 40;
const MAX_LEVELS: u32 = 1_500; // one minute
const PACKET_LEVELS: usize = 25;
const TTL: Duration = Duration::from_secs(90);

/// A driver-owned output, safe to move into its announcement task.
#[derive(Clone, Debug)]
pub struct Publisher {
    hub: crate::Hub,
    device: DeviceId,
}

impl Publisher {
    pub(crate) fn new(hub: crate::Hub, device: DeviceId) -> Self {
        Self { hub, device }
    }

    pub fn begin(&self) -> Option<VoiceVisual> {
        self.hub.voice_visual(self.device.clone())
    }
}

#[derive(Debug)]
struct State {
    since: Instant,
    playing: bool,
    stopped: bool,
    claimed: bool,
}

#[derive(Debug)]
struct Shared {
    events: broadcast::Sender<Event>,
    device: DeviceId,
    clip: String,
    state: Mutex<State>,
}

/// Clones refer to the same clip. A stop invalidates every outstanding producer.
#[derive(Clone, Debug)]
pub struct VoiceVisual(Arc<Shared>);

/// Closes a clip even when the asynchronous player task is cancelled.
#[derive(Debug)]
pub struct StopGuard(VoiceVisual);

impl Drop for StopGuard {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl VoiceVisual {
    pub(crate) fn new(events: broadcast::Sender<Event>, device: DeviceId) -> Option<Self> {
        use std::fmt::Write as _;
        let mut bytes = [0u8; 16];
        SystemRandom::new().fill(&mut bytes).ok()?;
        let clip = bytes.iter().fold(String::with_capacity(32), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
        Some(Self(Arc::new(Shared {
            events,
            device,
            clip,
            state: Mutex::new(State {
                since: Instant::now(),
                playing: false,
                stopped: false,
                claimed: false,
            }),
        })))
    }

    /// Only the actual output player's feedback may call this, once per clip.
    pub fn playing(&self) {
        self.playing_at(now_ms());
    }

    /// Receipt time of player feedback buffered while its load reply arrives.
    pub fn playing_at(&self, ts: u64) {
        self.emit_at(VoicePhase::Playing, 0, Vec::new(), false, ts);
    }

    /// Terminal, idempotent: late starts and late PCM cannot revive the clip.
    pub fn stop(&self) {
        self.emit(VoicePhase::Stopped, 0, Vec::new(), true);
    }

    pub fn stop_guard(&self) -> StopGuard {
        StopGuard(self.clone())
    }

    /// A media URL may be fetched twice. Only its first producer owns telemetry.
    pub fn envelope(&self, rate: u32) -> Option<Envelope> {
        if !(8_000..=192_000).contains(&rate) || !rate.is_multiple_of(25) {
            return None;
        }
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.claimed || state.stopped || state.since.elapsed() >= TTL {
            return None;
        }
        state.claimed = true;
        Some(Envelope {
            visual: self.clone(),
            samples_per_level: rate * STEP_MS / 1_000,
            samples: 0,
            square_sum: 0.0,
            carry: None,
            levels: Vec::with_capacity(PACKET_LEVELS),
            emitted: 0,
            finished: false,
        })
    }

    fn emit(&self, phase: VoicePhase, offset_ms: u32, levels: Vec<u8>, complete: bool) {
        self.emit_at(phase, offset_ms, levels, complete, now_ms());
    }

    fn emit_at(
        &self,
        mut phase: VoicePhase,
        offset_ms: u32,
        levels: Vec<u8>,
        complete: bool,
        ts: u64,
    ) {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stopped {
            return;
        }
        if state.since.elapsed() >= TTL {
            phase = VoicePhase::Stopped;
        }
        match phase {
            VoicePhase::Playing if state.playing => return,
            VoicePhase::Playing => state.playing = true,
            VoicePhase::Stopped => state.stopped = true,
            VoicePhase::Audio => {}
        }
        // Keep the lock through send so stop always follows already queued PCM.
        let _ = self.0.events.send(Event::VoiceVisual {
            device: self.0.device.clone(),
            clip: self.0.clip.clone(),
            phase,
            ts,
            offset_ms,
            step_ms: STEP_MS,
            levels: if phase == VoicePhase::Audio {
                levels
            } else {
                Vec::new()
            },
            complete: complete || phase == VoicePhase::Stopped,
        });
    }
}

/// Constant-memory, signed little-endian mono PCM16 to 40 ms RMS energy.
/// Packet boundaries never alter sample alignment or the audio time base.
#[derive(Debug)]
pub struct Envelope {
    visual: VoiceVisual,
    samples_per_level: u32,
    samples: u32,
    square_sum: f64,
    carry: Option<u8>,
    levels: Vec<u8>,
    emitted: u32,
    finished: bool,
}

impl Envelope {
    pub fn push(&mut self, bytes: &[u8]) {
        if self.finished {
            return;
        }
        for &byte in bytes {
            if let Some(lo) = self.carry.take() {
                let sample = f64::from(i16::from_le_bytes([lo, byte]));
                self.square_sum += sample * sample;
                self.samples += 1;
                if self.samples == self.samples_per_level {
                    self.level();
                    if self.emitted + u32::try_from(self.levels.len()).unwrap_or(0) >= MAX_LEVELS {
                        self.finish();
                        return;
                    }
                    if self.levels.len() == PACKET_LEVELS {
                        self.flush(false);
                    }
                }
            } else {
                self.carry = Some(byte);
            }
        }
        // At most 25 events/s even when the provider sends tiny chunks.
        if !self.levels.is_empty() {
            self.flush(false);
        }
    }

    fn level(&mut self) {
        let rms = (self.square_sum / f64::from(self.samples)).sqrt();
        // Fixed gain, no auto-normalisation: silence stays exactly zero.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let level = (rms * 1_020.0 / 32_768.0).round().clamp(0.0, 255.0) as u8;
        self.levels.push(level);
        self.samples = 0;
        self.square_sum = 0.0;
    }

    fn flush(&mut self, complete: bool) {
        let levels = std::mem::replace(&mut self.levels, Vec::with_capacity(PACKET_LEVELS));
        let count = u32::try_from(levels.len()).unwrap_or(0);
        self.visual
            .emit(VoicePhase::Audio, self.emitted * STEP_MS, levels, complete);
        self.emitted += count;
    }

    /// Completes the last partial window. A dangling half-sample is ignored.
    pub fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        if self.samples > 0 {
            self.level();
        }
        self.flush(true);
    }
}

/// Conservative WAV parser: only PCM16 mono has the supported time base.
pub fn pcm_of_wav(wav: &[u8]) -> Option<(u32, &[u8])> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12usize;
    let mut rate = None;
    while let Some(header) = wav.get(at..at.checked_add(8)?) {
        let size = usize::try_from(u32::from_le_bytes(header[4..8].try_into().ok()?)).ok()?;
        let body = wav.get(at + 8..(at + 8).checked_add(size)?)?;
        match &header[..4] {
            b"fmt " => {
                if body.get(..2)? != [1, 0]
                    || body.get(2..4)? != [1, 0]
                    || body.get(14..16)? != [16, 0]
                {
                    return None;
                }
                rate = Some(u32::from_le_bytes(body.get(4..8)?.try_into().ok()?));
            }
            b"data" => return Some((rate?, body)),
            _ => {}
        }
        at = at.checked_add(8 + size + (size & 1))?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace() -> (VoiceVisual, broadcast::Receiver<Event>) {
        let (tx, rx) = broadcast::channel(128);
        (VoiceVisual::new(tx, "voice:test".into()).unwrap(), rx)
    }

    fn audio(rx: &mut broadcast::Receiver<Event>) -> Vec<(u32, Vec<u8>, bool)> {
        let mut out = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let Event::VoiceVisual {
                phase: VoicePhase::Audio,
                offset_ms,
                levels,
                complete,
                ..
            } = event
            {
                out.push((offset_ms, levels, complete));
            }
        }
        out
    }

    #[test]
    fn silence_and_chunk_boundaries_keep_the_true_timeline() {
        let samples = [vec![0i16; 320], vec![8192i16; 320], vec![-4096i16; 80]].concat();
        let bytes: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        for size in [1, 3, 127, 640, bytes.len()] {
            let (visual, mut rx) = trace();
            let mut envelope = visual.envelope(8_000).unwrap();
            for chunk in bytes.chunks(size) {
                envelope.push(chunk);
            }
            envelope.finish();
            let packets = audio(&mut rx);
            let levels: Vec<_> = packets
                .iter()
                .flat_map(|(_, levels, _)| levels.clone())
                .collect();
            assert_eq!(levels, [0, 255, 128]);
            assert!(packets.last().unwrap().2);
            let mut offset = 0;
            for (at, levels, _) in packets {
                assert_eq!(at, offset);
                offset += u32::try_from(levels.len()).unwrap() * STEP_MS;
            }
        }
    }

    #[test]
    fn actual_start_is_separate_and_stop_rejects_late_data() {
        let (visual, mut rx) = trace();
        let mut envelope = visual.envelope(8_000).unwrap();
        assert!(visual.envelope(8_000).is_none(), "no second HTTP producer");
        envelope.push(&[0; 640]);
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::VoiceVisual {
                phase: VoicePhase::Audio,
                ..
            }
        ));
        assert!(rx.try_recv().is_err(), "generation is not playback");
        visual.playing();
        visual.playing();
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::VoiceVisual {
                phase: VoicePhase::Playing,
                ..
            }
        ));
        visual.stop();
        visual.stop();
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::VoiceVisual {
                phase: VoicePhase::Stopped,
                ..
            }
        ));
        visual.playing();
        envelope.push(&[255; 640]);
        envelope.finish();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn duration_packets_and_expired_clips_are_bounded() {
        let (visual, mut rx) = trace();
        let mut envelope = visual.envelope(8_000).unwrap();
        envelope.push(&vec![0; 8_000 * 2 * 65]);
        envelope.finish();
        let packets = audio(&mut rx);
        assert!(
            packets
                .iter()
                .all(|(_, levels, _)| levels.len() <= PACKET_LEVELS)
        );
        assert_eq!(
            packets
                .iter()
                .map(|(_, levels, _)| levels.len())
                .sum::<usize>(),
            1_500
        );
        assert_eq!(packets.iter().filter(|(_, _, done)| *done).count(), 1);
        let (stale, mut rx) = trace();
        stale.0.state.lock().unwrap().since = Instant::now().checked_sub(TTL).unwrap();
        stale.playing();
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::VoiceVisual {
                phase: VoicePhase::Stopped,
                ..
            }
        ));
        assert!(stale.envelope(8_000).is_none());
    }

    #[test]
    fn visual_events_never_enter_the_snapshot() {
        let hub = crate::Hub::new(crate::HubOptions::default()).unwrap();
        let before = serde_json::to_value(hub.snapshot()).unwrap();
        hub.voice_visual("voice:test".into()).unwrap().playing();
        let after = serde_json::to_value(hub.snapshot()).unwrap();
        assert_eq!(before, after);
        assert!(hub.subscribe().try_recv().is_err(), "no replay");
    }

    #[test]
    fn dropping_a_player_task_guard_stops_its_clip() {
        let (visual, mut rx) = trace();
        let guard = visual.stop_guard();
        visual.playing_at(123);
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::VoiceVisual {
                ts: 123,
                phase: VoicePhase::Playing,
                ..
            }
        ));
        drop(guard);
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::VoiceVisual {
                phase: VoicePhase::Stopped,
                ..
            }
        ));
        visual.playing();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn wav_energy_requires_valid_mono_pcm16_and_a_bounded_data_chunk() {
        let mut wav = b"RIFF".to_vec();
        wav.extend(40u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8_000u32.to_le_bytes());
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(4u32.to_le_bytes());
        wav.extend([0, 0, 0, 64]);
        assert_eq!(pcm_of_wav(&wav), Some((8_000, &[0, 0, 0, 64][..])));
        assert!(pcm_of_wav(&wav[..wav.len() - 1]).is_none());
        wav[22] = 2;
        assert!(
            pcm_of_wav(&wav).is_none(),
            "stereo has a different time base"
        );
    }
}
