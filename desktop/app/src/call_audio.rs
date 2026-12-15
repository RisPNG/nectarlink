// SPDX-License-Identifier: GPL-3.0-or-later
//! A phone call's sound on this PC (docs/protocol/calls.md §2.6): the other
//! party plays from the speakers and the PC's microphone goes into the call,
//! while the phone shows that its call sounds here. Linux can also carry calls
//! over Bluetooth (`linux::bt_hfp`).

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU8, Ordering},
    },
};

use nectarlink_core::{DeviceId, FeatureState, MicSink, MirrorAudioConfig, MirrorStream};
use tokio::sync::watch;

use crate::{
    bridge::app::{describe, show_message},
    core_host,
    i18n::tr,
    state::Changes,
};

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) use crate::platform::audio_in::{MicError, Recorder};

/// Why the microphone can't be recorded, off Windows and macOS.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
#[derive(Debug)]
pub enum MicError {
    Other(String),
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl std::fmt::Display for MicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let MicError::Other(e) = self;
        f.write_str(e)
    }
}

/// What stands for a recording off Windows and macOS: never made, but it has a
/// type of its own (not `()`) and a drop, like a real recorder.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) struct NoRecorder;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl Drop for NoRecorder {
    fn drop(&mut self) {}
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
type Recorder = NoRecorder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Route {
    device: DeviceId,
    request: u64,
}

struct CallAttempt {
    id: String,
    state: AttemptState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptState {
    Tried,
    Disconnected,
    ReturnedToPhone,
}

#[derive(Debug)]
pub enum Departure {
    Finished,
    Disconnected,
    ReturnedToPhone,
}

#[derive(Default)]
struct State {
    route: Option<Route>,
    next_request: u64,
    /// Avoids repeated automatic requests for the same call on this connection.
    attempted_calls: HashMap<DeviceId, CallAttempt>,
    recorder: Option<Recorder>,
    uplink: Option<Arc<MirrorStream>>,
}

impl State {
    fn call_departed(&mut self, device: DeviceId, departure: Departure) -> Option<Route> {
        match departure {
            Departure::Finished => {
                self.attempted_calls.remove(&device);
            }
            Departure::Disconnected => {
                if let Some(call) = self.attempted_calls.get_mut(&device)
                    && call.state != AttemptState::ReturnedToPhone
                {
                    call.state = AttemptState::Disconnected;
                }
            }
            Departure::ReturnedToPhone => {
                if let Some(call) = self.attempted_calls.get_mut(&device) {
                    call.state = AttemptState::ReturnedToPhone;
                }
            }
        }
        self.route.filter(|r| r.device == device)
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Serialize commands so a late stop cannot end a newer route.
static REMOTE: tokio::sync::Mutex<Option<Route>> = tokio::sync::Mutex::const_new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

pub fn device() -> Option<DeviceId> {
    state(|s| s.route.map(|r| r.device))
}

pub fn playing_on_pc(device: DeviceId) -> bool {
    self::device() == Some(device)
}

/// Whether this PC can carry calls from this phone over the paired connection.
pub fn supported(device: DeviceId) -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
        && core_host::node()
            .and_then(|n| n.capabilities(device).ok())
            .is_some_and(|matrix| matrix.state("calls.audio") == Some(FeatureState::Available))
}

/// Moves the active cellular call here. Duplicate state events may ask automatically.
pub fn start(device: DeviceId, automatic: bool) {
    let Some(node) = core_host::node() else { return };
    let Some(call) = crate::calls::active(device).filter(|c| c.app.is_none()) else { return };
    if !supported(device) {
        return;
    }
    let route = state(|s| {
        let attempt = s.attempted_calls.get(&device);
        let reconnecting = attempt.is_some_and(|a| a.state == AttemptState::Disconnected);
        if s.route.is_some() || (automatic && !reconnecting && attempt.is_some_and(|a| a.id == call.id)) {
            return None;
        }
        let route = Route { device, request: s.next_request };
        s.next_request = s.next_request.wrapping_add(1);
        s.route = Some(route);
        s.attempted_calls.insert(device, CallAttempt { id: call.id.clone(), state: AttemptState::Tried });
        Some((route, reconnecting))
    });
    let Some((route, reconnecting)) = route else { return };
    // A call's sound comes first: the test in Settings ends.
    crate::call_audio_test::stop();
    core_host::host().hub.changed(Changes::CALLS);
    core_host::spawn(async move {
        let mut remote = REMOTE.lock().await;
        if state(|s| s.route != Some(route)) {
            return;
        }
        if let Some(previous) = remote.take()
            && (!reconnecting || previous.device != device)
        {
            node.call_audio_stop(previous.device).await;
        }
        if state(|s| s.route != Some(route)) {
            return;
        }
        // Ask for the microphone before the call's sound moves here: macOS asks the first time
        // and waits, and the other party would hear nothing meanwhile.
        if let Some(e) = microphone_refused().await {
            tracing::info!(peer = %device.short(), error = %e, "the PC's microphone isn't allowed");
            if end_route(route) {
                show_message(mic_message(&e));
            }
            return;
        }
        if let Err(e) = node.call_audio_start(device, call.id).await {
            tracing::info!(peer = %device.short(), error = %e, "the phone didn't move the call's sound");
            if end_route(route) {
                node.call_audio_stop(device).await;
                show_message(match e {
                    nectarlink_core::Error::Unsupported => {
                        tr!("Calls", "This phone doesn't let NectarLink reach its calls' sound.")
                    }
                    nectarlink_core::Error::NotFound => tr!("Calls", "That call is over."),
                    e => describe(&e),
                });
            }
            return;
        }
        *remote = Some(route);
        drop(remote);
        // The call plays from these speakers now: not at a volume lowered for it (#1090).
        crate::calls::call_sound_here();
        if state(|s| s.route != Some(route)) {
            return;
        }
        let uplink = match node.call_audio_open(device, true).await {
            Ok(stream) => Arc::new(stream),
            Err(e) => {
                tracing::warn!(peer = %device.short(), error = %e, "can't send the PC's microphone into the call");
                if stop_route(route) {
                    show_message(describe(&e));
                }
                return;
            }
        };
        let recording = uplink.clone();
        let recorded = tokio::task::spawn_blocking(move || {
            let config = MirrorAudioConfig {
                codec: nectarlink_core::MIRROR_PCM.into(),
                rate: nectarlink_core::CALLS_AUDIO_RATE,
                channels: 1,
                routes: None,
                capture: None,
            };
            recording.send(nectarlink_core::PacketKind::Config, 0, config.to_cbor());
            recorder(&recording)
        })
        .await
        .unwrap_or_else(|e| Err(MicError::Other(e.to_string())));
        match recorded {
            Ok(recorder) => {
                let mut recorder = Some(recorder);
                state(|s| {
                    if s.route == Some(route) {
                        s.recorder = recorder.take();
                        s.uplink = Some(uplink.clone());
                    }
                });
                if recorder.is_some() {
                    uplink.close();
                }
            }
            Err(e) => {
                tracing::warn!(peer = %device.short(), error = %e, "can't record the PC's microphone");
                uplink.close();
                if stop_route(route) {
                    show_message(mic_message(&e));
                }
            }
        }
    });
}

/// Why the PC's microphone can't be used, asking for access first (macOS asks the first
/// time); None when it can, and off Windows and macOS, where the sound never moves here.
async fn microphone_refused() -> Option<MicError> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        tokio::task::spawn_blocking(crate::platform::audio_in::request_access).await.ok()?.err()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

/// What to tell the person when the microphone can't be recorded.
pub(crate) fn mic_message(e: &MicError) -> String {
    match e {
        #[cfg(windows)]
        MicError::Denied => tr!(
            "Calls",
            "Windows keeps NectarLink off the microphone. Turn on Settings › Privacy & security › Microphone › Let desktop apps access your microphone, then try again."
        ),
        #[cfg(target_os = "macos")]
        MicError::Denied => tr!(
            "Calls",
            "macOS keeps NectarLink off the microphone. Turn on System Settings › Privacy & Security › Microphone › NectarLink, then try again."
        ),
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        MicError::Missing => tr!("Calls", "No microphone on this PC to talk with."),
        MicError::Other(_) => tr!(
            "Calls",
            "The PC's microphone couldn't be started. Pick another one in Settings › Calls › Microphone for calls, or try again."
        ),
    }
}

/// Records the chosen microphone into `uplink`. Blocks until capture starts.
fn recorder(uplink: &Arc<MirrorStream>) -> Result<Recorder, MicError> {
    let stream = uplink.clone();
    recorder_with(move |time_us, pcm| {
        stream.send(nectarlink_core::PacketKind::Frame, time_us, pcm);
    })
}

/// Records the chosen microphone as a call does: 16 kHz mono 16-bit, each
/// piece handed to `on_pcm` with the time, in microseconds, its sound starts
/// at (counted in samples from the first). The call audio test records
/// through this too. Blocks a moment.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) fn recorder_with(
    mut on_pcm: impl FnMut(u64, Vec<u8>) + Send + 'static,
) -> Result<Recorder, MicError> {
    let rate = nectarlink_core::CALLS_AUDIO_RATE;
    let mut samples = 0u64;
    Recorder::start(chosen_mic(), rate, move |pcm| {
        let time_us = samples * 1_000_000 / u64::from(rate);
        samples += pcm.len() as u64 / 2;
        on_pcm(time_us, pcm);
    })
}

/// There's no recording off Windows and macOS.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn recorder_with(
    _on_pcm: impl FnMut(u64, Vec<u8>) + Send + 'static,
) -> Result<Recorder, MicError> {
    Err(MicError::Other("not on this system".into()))
}

/// The microphone chosen in Settings, if any (kept when other settings save).
static MIC: Mutex<Option<String>> = Mutex::new(None);
static OUTPUT: LazyLock<watch::Sender<Option<String>>> = LazyLock::new(|| watch::channel(None).0);
static PLAYBACK_VOLUME: AtomicU8 = AtomicU8::new(100);

pub fn init(settings: &crate::settings::Settings) {
    *MIC.lock().unwrap_or_else(|e| e.into_inner()) = settings.call_mic.clone();
    OUTPUT.send_replace(settings.call_output.clone());
    PLAYBACK_VOLUME.store(settings.call_playback_volume.min(100), Ordering::Relaxed);
}

pub fn outputs() -> Vec<nectarlink_core::AudioOutputDevice> {
    #[cfg(windows)]
    {
        crate::platform::audio::output_devices()
    }
    #[cfg(not(windows))]
    Vec::new()
}

pub fn chosen_output() -> Option<String> {
    OUTPUT.borrow().clone()
}

/// Moves playback on the next call packet, keeping the call and its microphone open.
pub fn set_output(id: String) {
    let output = (!id.is_empty()).then_some(id);
    let previous = OUTPUT.send_replace(output.clone());
    if previous != output
        && let Err(error) = crate::settings::Settings::update(&core_host::host().data_dir, |settings| {
            settings.call_output = output;
        })
    {
        tracing::warn!(%error, "can't save the call output");
    }
    core_host::host().hub.changed(Changes::CALLS);
}

pub fn volume() -> u8 {
    PLAYBACK_VOLUME.load(Ordering::Relaxed)
}

/// Sets the PC's call playback level and saves the final change.
pub fn set_volume(level: u8, done: bool) {
    let level = level.min(100);
    PLAYBACK_VOLUME.store(level, Ordering::Relaxed);
    if done
        && let Err(error) = crate::settings::Settings::update(&core_host::host().data_dir, |settings| {
            settings.call_playback_volume = level;
        })
    {
        tracing::warn!(%error, "can't save the call volume");
    }
    core_host::host().hub.changed(Changes::CALLS);
}

pub fn chosen_mic() -> Option<String> {
    MIC.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The PC's microphones, and the one calls record: the chosen one while
/// it's there, otherwise the platform default.
pub fn mics() -> (Vec<nectarlink_core::AudioOutputDevice>, Option<String>) {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let devices = crate::platform::audio::input_devices();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let devices: Vec<nectarlink_core::AudioOutputDevice> = Vec::new();
    let chosen = chosen_mic().filter(|id| devices.iter().any(|d| &d.id == id));
    let current = chosen.or_else(|| devices.iter().find(|d| d.is_default).map(|d| d.id.clone()));
    #[cfg(target_os = "linux")]
    let current = current.or_else(|| devices.first().map(|d| d.id.clone()));
    (devices, current)
}

/// Calls record this microphone from now on, the one in progress too.
pub fn set_mic(id: String) {
    {
        let mut current = MIC.lock().unwrap_or_else(|e| e.into_inner());
        if current.as_ref() == Some(&id) {
            return;
        }
        *current = Some(id.clone());
    }
    // Picking a microphone is when macOS may ask for it, not in the middle of a call.
    core_host::spawn(async {
        if let Some(e) = microphone_refused().await {
            show_message(mic_message(&e));
        }
    });
    let saved = crate::settings::Settings::update(&core_host::host().data_dir, |s| s.call_mic = Some(id));
    if let Err(e) = saved {
        tracing::warn!(error = %e, "can't save the call microphone");
    }
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    core_host::spawn(async {
        let _ = tokio::task::spawn_blocking(switch_mic).await;
    });
    core_host::host().hub.changed(Changes::CALLS);
}

/// A call sounding here moves to the microphone just chosen.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn switch_mic() {
    let Some((route, old, uplink)) = state(|s| Some((s.route?, s.recorder.take()?, s.uplink.clone()?)))
    else {
        return;
    };
    drop(old);
    match recorder(&uplink) {
        Ok(recorder) => {
            let mut recorder = Some(recorder);
            state(|s| {
                if s.route == Some(route) && s.recorder.is_none() {
                    s.recorder = recorder.take();
                }
            });
        }
        Err(e) => {
            tracing::warn!(error = %e, "can't record the chosen microphone");
            if stop_route(route) {
                show_message(mic_message(&e));
            }
        }
    }
}

/// Gives the call's sound back to `device` and tells it.
pub fn stop(device: DeviceId) {
    if let Some(route) = state(|s| s.call_departed(device, Departure::ReturnedToPhone)) {
        stop_route(route);
    }
}

fn stop_route(route: Route) -> bool {
    if !end_route(route) {
        return false;
    }
    let Some(node) = core_host::node() else { return true };
    core_host::spawn(async move {
        let mut remote = REMOTE.lock().await;
        if *remote == Some(route) {
            *remote = None;
            node.call_audio_stop(route.device).await;
        }
    });
    true
}

/// Ends the local route and remembers whether another automatic attempt is welcome.
pub fn end(device: DeviceId, departure: Departure) {
    if let Some(route) = state(|s| s.call_departed(device, departure)) {
        end_route(route);
    }
}

fn end_route(route: Route) -> bool {
    let Some((_recorder, uplink)) = state(|s| {
        if s.route != Some(route) {
            return None;
        }
        s.route = None;
        Some((s.recorder.take(), s.uplink.take()))
    }) else {
        return false;
    };
    if let Some(uplink) = uplink {
        uplink.close();
    }
    core_host::host().hub.changed(Changes::CALLS);
    true
}

/// The phone stopped carrying the call's sound by itself while the call went
/// on (#1183): its system stopped letting NectarLink reach the sound. The
/// sound is back on the phone, and the person hears why instead of seeing it
/// flip back with no word.
pub fn lost(device: DeviceId) {
    end(device, Departure::ReturnedToPhone);
    if crate::calls::active(device).is_some() {
        show_message(tr!(
            "Calls",
            "The call's sound went back to the phone because the phone stopped sending it. Some phones don't let apps keep a call's sound."
        ));
    }
}

/// Where the other party plays, while this PC has asked `peer` for the call.
pub fn sink(peer: &DeviceId) -> Option<Arc<dyn MicSink>> {
    let route = state(|s| s.route.filter(|r| &r.device == peer))?;
    Some(Arc::new(Sink { route, player: Mutex::new(None) }))
}

struct Sink {
    route: Route,
    #[cfg(windows)]
    player: Mutex<Option<crate::platform::audio_out::RoutedPlayer>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    player: Mutex<Option<crate::platform::audio_out::Player>>,
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    player: Mutex<Option<()>>,
}

impl MicSink for Sink {
    fn config(&self, config: MirrorAudioConfig) {
        // Plays on the default output (Windows: the one chosen for calls); on speakers
        // the microphone hears the other party too (no echo cancelling), so headphones
        // work best.
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if state(|s| s.route == Some(self.route)) {
            #[cfg(windows)]
            let player = crate::platform::audio_out::RoutedPlayer::start(
                OUTPUT.subscribe(),
                config.rate,
                u16::from(config.channels),
            );
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let player = crate::platform::audio_out::Player::start(config.rate, u16::from(config.channels));
            match player {
                Ok(player) => *self.player.lock().unwrap_or_else(|e| e.into_inner()) = Some(player),
                Err(e) => {
                    tracing::warn!(error = %e, "can't play the call");
                    if stop_route(self.route) {
                        show_message(tr!("Calls", "The PC couldn't play the call."));
                    }
                }
            }
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let _ = config;
    }

    fn audio(&self, _time_us: u64, data: Vec<u8>) {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if state(|s| s.route == Some(self.route))
            && let Some(player) = self.player.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        {
            let mut data = data;
            crate::phone_sound::scale(&mut data, volume());
            player.push(data);
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let _ = data;
    }

    fn ended(&self) {
        self.player.lock().unwrap_or_else(|e| e.into_inner()).take();
        end_route(self.route);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_connection_retries_the_call_unless_its_sound_was_returned() {
        let device = DeviceId([1; 32]);
        let route = Route { device, request: 1 };
        let mut state = State { route: Some(route), ..State::default() };
        state
            .attempted_calls
            .insert(device, CallAttempt { id: "current".into(), state: AttemptState::Tried });
        assert_eq!(state.call_departed(device, Departure::Disconnected), Some(route));
        assert_eq!(state.attempted_calls[&device].state, AttemptState::Disconnected);

        state
            .attempted_calls
            .insert(device, CallAttempt { id: "current".into(), state: AttemptState::Tried });
        assert_eq!(state.call_departed(device, Departure::ReturnedToPhone), Some(route));
        state.route = None;
        assert_eq!(state.call_departed(device, Departure::Disconnected), None);
        assert_eq!(state.attempted_calls[&device].id, "current");
        assert_eq!(state.attempted_calls[&device].state, AttemptState::ReturnedToPhone);
    }
}
