// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
//! Low-latency 16-bit signed little-endian PCM playback on Linux via
//! PulseAudio (`pacat`), PipeWire (`pw-play`), or ALSA (`aplay`), backed by an
//! adaptive jitter buffer with smooth sample interpolation.

use std::cell::OnceCell;
use std::collections::VecDeque;
use std::io::{ErrorKind, Result, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nectarlink_core::AudioOutputDevice;

const BYTES_PER_SAMPLE: usize = 2;
const JITTER_START_MS: usize = 40;
const JITTER_LOW_MS: usize = 20;
const JITTER_TARGET_MS: usize = 80;
const JITTER_HIGH_MS: usize = 160;
const JITTER_MAX_MS: usize = 220;

/// Linearly interpolates two interleaved `s16le` frames (`a` and `b`) into `out`.
pub(crate) fn interpolate_frame_s16le(a: &[u8], b: &[u8], out: &mut [u8]) {
    let len = a.len().min(b.len()).min(out.len()) & !1;
    for i in (0..len).step_by(2) {
        let sa = i16::from_le_bytes([a[i], a[i + 1]]);
        let sb = i16::from_le_bytes([b[i], b[i + 1]]);
        let mid = ((i32::from(sa) + i32::from(sb)) / 2) as i16;
        let bytes = mid.to_le_bytes();
        out[i] = bytes[0];
        out[i + 1] = bytes[1];
    }
}

#[derive(Debug)]
struct Jitter {
    pcm: VecDeque<u8>,
    frame_bytes: usize,
    start_bytes: usize,
    low_bytes: usize,
    target_bytes: usize,
    high_bytes: usize,
    max_bytes: usize,
    primed: bool,
    waiting_bytes: usize,
    last_frame: Vec<u8>,
}

impl Jitter {
    #[cfg(test)]
    fn new(rate: u32, channels: u16) -> Self {
        Self::with_buffer(rate, channels, JITTER_START_MS)
    }

    /// `start_ms` from the buffer setting (#321): the other levels scale with
    /// it, and 40 gives the old 40 / 20 / 80 / 160 / 220.
    fn with_buffer(rate: u32, channels: u16, start_ms: usize) -> Self {
        let start_ms = start_ms.clamp(20, 500);
        let scale = |ms: usize| ms * start_ms / JITTER_START_MS;
        let frame_bytes = (channels as usize).max(1) * BYTES_PER_SAMPLE;
        let bytes_per_ms = ((rate as usize) * frame_bytes / 1000).max(frame_bytes);
        let align = |ms: usize| {
            let raw = (ms * bytes_per_ms).max(frame_bytes);
            (raw / frame_bytes) * frame_bytes
        };
        Self {
            pcm: VecDeque::with_capacity(align(scale(JITTER_MAX_MS))),
            frame_bytes,
            start_bytes: align(start_ms),
            low_bytes: align(scale(JITTER_LOW_MS)),
            target_bytes: align(scale(JITTER_TARGET_MS)),
            high_bytes: align(scale(JITTER_HIGH_MS)),
            max_bytes: align(scale(JITTER_MAX_MS)),
            primed: false,
            waiting_bytes: 0,
            last_frame: vec![0u8; frame_bytes],
        }
    }

    fn push(&mut self, data: &[u8]) {
        let usable = (data.len() / self.frame_bytes) * self.frame_bytes;
        if usable == 0 {
            return;
        }
        self.pcm.extend(&data[..usable]);
        if self.pcm.len() > self.max_bytes {
            let drop = ((self.pcm.len() - self.target_bytes) / self.frame_bytes) * self.frame_bytes;
            self.pcm.drain(..drop.min(self.pcm.len()));
        }
        if self.pcm.len() >= self.start_bytes {
            self.primed = true;
        }
    }

    fn pull(&mut self, dst: &mut [u8], frames: usize) -> bool {
        let total_bytes = (frames * self.frame_bytes).min(dst.len());
        // Routed apps send no packets while silent. Play even a short sound once its startup buffer time has elapsed.
        if !self.primed && !self.pcm.is_empty() {
            self.waiting_bytes += total_bytes;
            self.primed = self.waiting_bytes >= self.start_bytes;
        }
        if !self.primed {
            dst[..total_bytes].fill(0);
            return false;
        }
        self.waiting_bytes = 0;

        if self.pcm.len() > self.high_bytes && frames >= 8 {
            for _ in 0..self.frame_bytes {
                let _ = self.pcm.pop_front();
            }
        }

        let available_frames = self.pcm.len() / self.frame_bytes;
        if available_frames == 0 {
            self.primed = false;
            self.last_frame.fill(0);
            dst[..total_bytes].fill(0);
            return false;
        }

        let stretch = self.pcm.len() < self.low_bytes && frames >= 16;
        let mut written = 0usize;
        let mut produced_frames = 0usize;
        let mut next_peek = vec![0u8; self.frame_bytes];

        while produced_frames < frames && written + self.frame_bytes <= total_bytes {
            if self.pcm.len() >= self.frame_bytes {
                for b in &mut self.last_frame {
                    *b = self.pcm.pop_front().unwrap_or(0);
                }
                dst[written..written + self.frame_bytes].copy_from_slice(&self.last_frame);
                written += self.frame_bytes;
                produced_frames += 1;

                if stretch && produced_frames == frames / 2 && written + self.frame_bytes <= total_bytes {
                    if self.pcm.len() >= self.frame_bytes {
                        for (i, b) in next_peek.iter_mut().enumerate() {
                            *b = self.pcm.get(i).copied().unwrap_or(0);
                        }
                        interpolate_frame_s16le(
                            &self.last_frame,
                            &next_peek,
                            &mut dst[written..written + self.frame_bytes],
                        );
                    } else {
                        dst[written..written + self.frame_bytes].copy_from_slice(&self.last_frame);
                    }
                    written += self.frame_bytes;
                    produced_frames += 1;
                }
            } else {
                self.primed = false;
                dst[written..total_bytes].fill(0);
                break;
            }
        }
        true
    }
}

/// The players tried in order: PulseAudio's `pacat`, PipeWire's `pw-play`,
/// then ALSA's `aplay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Backend {
    PulseAudio,
    PipeWire,
    Alsa,
}

impl Backend {
    pub(super) fn program(self) -> &'static str {
        match self {
            Backend::PulseAudio => "pacat",
            Backend::PipeWire => "pw-play",
            Backend::Alsa => "aplay",
        }
    }
}

pub(super) const BACKENDS: [Backend; 3] = [Backend::PulseAudio, Backend::PipeWire, Backend::Alsa];
const PULSE_PREFIX: &str = "pulse:";
const PIPEWIRE_PREFIX: &str = "pipewire:";
const QUICK_EXIT: Duration = Duration::from_secs(2);

/// Available PulseAudio or PipeWire output sinks with persistent identifiers.
pub(crate) fn outputs() -> Vec<AudioOutputDevice> {
    let mut devices = super::audio::pulse_sinks();
    let prefix = if devices.is_empty() {
        devices = super::audio::pipewire_sinks();
        PIPEWIRE_PREFIX
    } else {
        PULSE_PREFIX
    };
    for device in &mut devices {
        device.id.insert_str(0, prefix);
    }
    devices
}

#[derive(Debug, PartialEq, Eq)]
struct PlaybackTarget {
    backend: Backend,
    name: Option<String>,
    validate_name: bool,
}

/// Explicit app and global sinks get their own attempts before the system default.
fn playback_targets(device: Option<String>, fallback: Option<String>) -> Vec<PlaybackTarget> {
    let mut targets = Vec::new();
    for id in [device, fallback].into_iter().flatten() {
        let id = id.trim();
        let (name, backends, validate_name): (&str, &[Backend], bool) =
            if let Some(name) = id.strip_prefix(PULSE_PREFIX) {
                (name, &[Backend::PulseAudio], true)
            } else if let Some(name) = id.strip_prefix(PIPEWIRE_PREFIX) {
                (name, &[Backend::PipeWire], true)
            } else if id != "default" {
                (id, &BACKENDS[..2], false)
            } else {
                continue;
            };
        if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_control) {
            continue;
        }
        for &backend in backends {
            if targets.iter().any(|target: &PlaybackTarget| {
                target.backend == backend && target.name.as_deref() == Some(name)
            }) {
                continue;
            }
            targets.push(PlaybackTarget { backend, name: Some(name.to_owned()), validate_name });
        }
    }
    targets.extend(BACKENDS.into_iter().map(|backend| PlaybackTarget {
        backend,
        name: None,
        validate_name: false,
    }));
    targets
}

/// Retry a player that had been working. A quick exit means trying the next destination or backend.
fn next_target(current: usize, total: usize, ran_for: Duration) -> Option<usize> {
    if ran_for >= QUICK_EXIT { Some(current) } else { (current + 1 < total).then_some(current + 1) }
}

fn pcm_sink_command(target: &PlaybackTarget, rate: u32, channels: u16) -> Command {
    let rate_s = rate.to_string();
    let ch_s = channels.to_string();
    let mut cmd = match target.backend {
        Backend::PulseAudio => {
            let mut cmd = Command::new(target.backend.program());
            let device = target.name.as_deref().unwrap_or("@DEFAULT_SINK@");
            cmd.args([
                "--playback",
                "--raw",
                "--format=s16le",
                &format!("--rate={rate_s}"),
                &format!("--channels={ch_s}"),
                "--latency-msec=20",
                &format!("--device={device}"),
            ]);
            cmd
        }
        Backend::PipeWire => {
            static RAW_OPTION: OnceLock<bool> = OnceLock::new();
            let mut cmd = Command::new(target.backend.program());
            // PipeWire 1.0 treats "-" as raw PCM. Newer releases require --raw.
            if *RAW_OPTION.get_or_init(|| {
                super::run_cmd_timeout("pw-play", &["--help"], Duration::from_secs(1))
                    .is_some_and(|out| String::from_utf8_lossy(&out.stdout).contains("--raw"))
            }) {
                cmd.arg("--raw");
            }
            cmd.args(["--format=s16", &format!("--rate={rate_s}"), &format!("--channels={ch_s}")]);
            if let Some(device) = &target.name {
                cmd.arg(format!("--target={device}")).arg(
                    r#"--properties={"node.dont-fallback":true,"node.dont-reconnect":true,"node.follow-default-target":false}"#,
                );
            } else {
                cmd.arg(r#"--properties={"state.restore-target":false}"#);
            }
            cmd.arg("-");
            cmd
        }
        Backend::Alsa => {
            let mut cmd = Command::new(target.backend.program());
            cmd.args([
                "-q",
                "-t",
                "raw",
                "-f",
                "S16_LE",
                "-r",
                &rate_s,
                "-c",
                &ch_s,
                "--buffer-size=1920",
                "-",
            ]);
            cmd
        }
    };
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd
}

/// Opens the next usable destination in playback order.
#[allow(unsafe_code)]
fn spawn_pcm_sink(
    rate: u32,
    channels: u16,
    targets: &[PlaybackTarget],
    from: usize,
) -> Option<(Child, usize)> {
    let pulse_sinks = OnceCell::new();
    let pipewire_sinks = OnceCell::new();
    targets.iter().enumerate().skip(from).find_map(|(index, target)| {
        // WirePlumber and PipeWire's Pulse server can silently replace a missing named sink with the system default.
        if target.validate_name
            && let Some(name) = target.name.as_deref()
        {
            let missing = match target.backend {
                Backend::PulseAudio => pulse_sinks
                    .get_or_init(|| {
                        super::run_cmd_timeout("pactl", &["list", "short", "sinks"], Duration::from_secs(1))
                            .filter(|out| out.status.success())
                            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                    })
                    .as_ref()
                    .is_some_and(|sinks| !sinks.lines().any(|line| line.split('\t').nth(1) == Some(name))),
                Backend::PipeWire => pipewire_sinks
                    .get_or_init(super::audio::pipewire_sink_names)
                    .as_ref()
                    .is_some_and(|sinks| !sinks.iter().any(|sink| sink.name == name)),
                Backend::Alsa => false,
            };
            if missing {
                return None;
            }
        }
        let mut child = pcm_sink_command(target, rate, channels).spawn().ok()?;
        let stdin = child.stdin.as_ref().expect("player stdin is piped");
        // SAFETY: the pipe descriptor is live and exclusively written by this player. Nonblocking writes let Drop stop a stalled sink.
        if unsafe { libc::fcntl(stdin.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some((child, index))
    })
}

#[derive(Debug)]
pub struct Player {
    tx: SyncSender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Player {
    pub fn start(rate: u32, channels: u16) -> Result<Player> {
        Self::start_for_device(rate, channels, None)
    }

    pub fn start_on(device: Option<String>, rate: u32, channels: u16) -> Result<Player> {
        Self::start_with_fallback(device, None, rate, channels)
    }

    pub fn start_for_device(rate: u32, channels: u16, device_id: Option<&str>) -> Result<Player> {
        Self::start_on(device_id.map(str::to_owned), rate, channels)
    }

    pub fn start_with_fallback(
        device: Option<String>,
        fallback: Option<String>,
        rate: u32,
        channels: u16,
    ) -> Result<Player> {
        let clean_rate = rate.max(8_000);
        let clean_channels = channels.max(1);
        let targets = playback_targets(device, fallback);
        let (initial_child, initial_target) = spawn_pcm_sink(clean_rate, clean_channels, &targets, 0)
            .ok_or_else(|| {
                std::io::Error::new(
                    ErrorKind::NotFound,
                    "no audio playback backend (pacat, pw-play, or aplay) available",
                )
            })?;

        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);

        let handle = thread::Builder::new().name("nectarlink-audio-out".into()).spawn(move || {
            let mut jitter = Jitter::with_buffer(
                clean_rate,
                clean_channels,
                crate::settings::phone_sound_buffer_ms() as usize,
            );
            let frame_bytes = jitter.frame_bytes;
            let frames_per_tick = ((clean_rate as usize) / 100).max(1);
            let mut scratch = vec![0u8; frames_per_tick * frame_bytes];
            let mut written = scratch.len();
            let mut child = initial_child;
            let mut target = initial_target;
            let mut started = Instant::now();
            let tick = Duration::from_millis(10);
            let mut next_tick = Instant::now() + tick;

            while !thread_stop.load(Ordering::Acquire) {
                while let Ok(chunk) = rx.try_recv() {
                    jitter.push(&chunk);
                }
                if written == scratch.len() && jitter.pull(&mut scratch, frames_per_tick) {
                    written = 0;
                }
                let exited = child.try_wait().is_ok_and(|status| status.is_some());
                let write_failed = if !exited && written < scratch.len() {
                    let stdin = child.stdin.as_mut().expect("player stdin is piped");
                    match stdin.write(&scratch[written..]) {
                        Ok(count) => {
                            written += count;
                            false
                        }
                        Err(error) => !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
                    }
                } else {
                    false
                };
                if exited || write_failed {
                    let _ = child.kill();
                    let _ = child.wait();
                    let next = next_target(target, targets.len(), started.elapsed());
                    if next != Some(target) {
                        tracing::info!(player = ?targets[target].backend, "the audio player ended at once");
                    }
                    let Some((replacement, index)) =
                        next.and_then(|from| spawn_pcm_sink(clean_rate, clean_channels, &targets, from))
                    else {
                        tracing::warn!(
                            "no audio player keeps running here (pacat, pw-play, aplay); the sound is dropped"
                        );
                        return;
                    };
                    child = replacement;
                    target = index;
                    started = Instant::now();
                    if written < scratch.len() {
                        // A new sink needs the entire interleaved frame.
                        written = 0;
                    }
                }
                let now = Instant::now();
                if next_tick > now {
                    thread::sleep(next_tick - now);
                } else if now.duration_since(next_tick) > Duration::from_millis(50) {
                    next_tick = now;
                }
                next_tick += tick;
            }

            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
        })?;

        Ok(Player { tx, stop, handle: Some(handle) })
    }

    pub fn push(&self, data: Vec<u8>) {
        if data.is_empty() {
            return;
        }
        match self.tx.try_send(data) {
            Ok(()) | Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {}
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_waits_for_prime_threshold_before_emitting_audio() {
        let mut jitter = Jitter::new(48_000, 2);
        let mut out = vec![0xFFu8; 480 * 4];
        jitter.push(&vec![0x11u8; 480 * 4]);
        assert!(!jitter.pull(&mut out, 480));
        assert!(out.iter().all(|&b| b == 0));

        jitter.push(&vec![0x22u8; 480 * 4 * 4]);
        assert!(jitter.pull(&mut out, 480));
        assert!(out.iter().any(|&b| b != 0));
    }

    #[test]
    fn jitter_caps_overflow_to_target_depth() {
        let mut jitter = Jitter::new(48_000, 2);
        jitter.push(&vec![0x33u8; jitter.max_bytes + 4096]);
        assert!(jitter.pcm.len() <= jitter.max_bytes);
        assert!(jitter.pcm.len() >= jitter.target_bytes);
    }

    #[test]
    fn a_short_routed_sound_plays_after_the_startup_buffer_time() {
        let mut jitter = Jitter::new(48_000, 2);
        let mut out = vec![0u8; 480 * 4];
        jitter.push(&vec![0x11u8; out.len()]);
        for _ in 0..3 {
            assert!(!jitter.pull(&mut out, 480));
        }
        assert!(jitter.pull(&mut out, 480));
        assert!(out.iter().any(|&byte| byte != 0));
        jitter.pull(&mut out, 480);
        assert!(!jitter.pull(&mut out, 480));
    }

    #[test]
    fn interpolate_frame_s16le_averages_per_channel_samples() {
        let mut a = Vec::new();
        a.extend_from_slice(&1000i16.to_le_bytes());
        a.extend_from_slice(&(-2000i16).to_le_bytes());

        let mut b = Vec::new();
        b.extend_from_slice(&3000i16.to_le_bytes());
        b.extend_from_slice(&(-1000i16).to_le_bytes());

        let mut out = [0u8; 4];
        interpolate_frame_s16le(&a, &b, &mut out);
        assert_eq!(i16::from_le_bytes([out[0], out[1]]), 2000);
        assert_eq!(i16::from_le_bytes([out[2], out[3]]), -1500);
    }

    #[test]
    fn a_player_that_ends_at_once_hands_over_to_the_next() {
        let at_once = Duration::from_millis(50);
        assert_eq!(next_target(0, 5, at_once), Some(1));
        assert_eq!(next_target(3, 5, at_once), Some(4));
        assert_eq!(next_target(4, 5, at_once), None);
    }

    #[test]
    fn a_player_that_played_a_while_starts_again() {
        for backend in 0..BACKENDS.len() {
            assert_eq!(next_target(backend, BACKENDS.len(), QUICK_EXIT), Some(backend));
            assert_eq!(next_target(backend, BACKENDS.len(), Duration::from_secs(600)), Some(backend));
        }
    }

    #[test]
    fn app_and_global_outputs_are_tried_before_the_system_default() {
        let targets = playback_targets(Some("pipewire:headset".into()), Some("pulse:speakers".into()));
        assert_eq!(
            targets.iter().map(|target| (target.backend, target.name.as_deref())).collect::<Vec<_>>(),
            [
                (Backend::PipeWire, Some("headset")),
                (Backend::PulseAudio, Some("speakers")),
                (Backend::PulseAudio, None),
                (Backend::PipeWire, None),
                (Backend::Alsa, None),
            ],
        );
    }

    #[test]
    fn player_starts_accepts_pushes_and_drops_cleanly() {
        match Player::start(48_000, 2) {
            Ok(player) => {
                player.push(vec![0u8; 1920]);
                drop(player);
            }
            Err(e) => {
                assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
            }
        }
    }
}
