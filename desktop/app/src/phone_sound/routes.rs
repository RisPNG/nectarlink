// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
//! Per-app endpoint selection for a sound-only session.

use nectarlink_core::{DeviceId, MIRROR_SOUND_ROUTES, MirrorAudioConfig, MirrorAudioRoutes};

use crate::{core_host, i18n::tr, settings::PHONE_APP_OUTPUTS};

pub(crate) fn available(device: DeviceId) -> bool {
    cfg!(any(windows, target_os = "linux"))
        && core_host::node().is_some_and(|node| node.peer_offers(device, MIRROR_SOUND_ROUTES))
}

pub(super) fn request(device: DeviceId, nonce: u64) -> Option<MirrorAudioRoutes> {
    if !cfg!(any(windows, target_os = "linux")) {
        return None;
    }
    let outputs = PHONE_APP_OUTPUTS.borrow();
    let apps = outputs.get(&device.to_string())?;
    (!apps.is_empty()).then(|| MirrorAudioRoutes { nonce, apps: apps.keys().cloned().collect() })
}

pub(super) fn matches_request(request: Option<&MirrorAudioRoutes>, config: &MirrorAudioConfig) -> bool {
    match (request, config.routes.as_ref()) {
        (None, None) => true,
        (Some(request), Some(routes)) => {
            routes.nonce == request.nonce
                && config.channels == 2
                && routes.is_valid()
                && (routes.slots.is_empty()
                    || (routes.slots.len() == request.apps.len() + 1
                        && routes.slots.iter().all(|&slot| usize::from(slot) <= request.apps.len())))
        }
        _ => false,
    }
}

pub(super) fn split_failed_message() -> String {
    tr!(
        "PhoneSound",
        "Couldn't start app audio outputs. Check that NectarLink is Elevated on the phone, then try again."
    )
}

#[cfg(any(windows, target_os = "linux", test))]
fn endpoints(global: Option<String>, app: Option<&str>) -> (Option<String>, Option<String>) {
    match app {
        None => (global, None),
        Some("") => (None, None),
        Some(id) => (Some(id.to_owned()), global.filter(|global| global != id)),
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) use playback::SplitPlayback;

#[cfg(any(windows, target_os = "linux"))]
mod playback {
    use std::sync::Arc;

    use tokio::sync::watch;

    use super::*;
    use crate::{
        platform::audio_out::Player,
        settings::{PHONE_SOUND_OUTPUT, PhoneAppOutputs, phone_sound_volume},
    };

    pub(crate) struct SplitPlayback {
        format: MirrorAudioConfig,
        request: Arc<MirrorAudioRoutes>,
        phone: String,
        players: Vec<Option<Player>>,
        outputs: Vec<(Option<String>, Option<String>)>,
        global_output: watch::Receiver<Option<String>>,
        app_outputs: watch::Receiver<PhoneAppOutputs>,
    }

    impl SplitPlayback {
        pub(crate) fn new(
            device: DeviceId,
            request: Arc<MirrorAudioRoutes>,
            format: MirrorAudioConfig,
        ) -> Self {
            let mut playback = Self {
                players: (0..=request.apps.len()).map(|_| None).collect(),
                outputs: vec![(None, None); request.apps.len() + 1],
                format,
                request,
                phone: device.to_string(),
                global_output: PHONE_SOUND_OUTPUT.subscribe(),
                app_outputs: PHONE_APP_OUTPUTS.subscribe(),
            };
            playback.refresh_endpoints();
            playback
        }

        fn refresh_endpoints(&mut self) {
            let global = self.global_output.borrow_and_update();
            let outputs = self.app_outputs.borrow_and_update();
            let apps = outputs.get(&self.phone);
            for (slot, endpoint) in self.outputs.iter_mut().enumerate() {
                let app = slot.checked_sub(1).and_then(|index| apps?.get(&self.request.apps[index]));
                let updated = endpoints(global.clone(), app.map(String::as_str));
                if *endpoint != updated {
                    *endpoint = updated;
                    self.players[slot] = None;
                }
            }
        }

        pub(crate) fn push(&mut self, mut data: Vec<u8>) {
            let Some(&slot) = data.first() else { return };
            let slot = usize::from(slot);
            if slot >= self.players.len()
                || data.len() <= 1
                || !(data.len() - 1).is_multiple_of(4)
                || crate::mirror::muted()
            {
                return;
            }
            if self.global_output.has_changed().unwrap_or_default()
                || self.app_outputs.has_changed().unwrap_or_default()
            {
                self.refresh_endpoints();
            }
            let player = &mut self.players[slot];
            if player.is_none() {
                let (device, fallback) = self.outputs[slot].clone();
                *player = Player::start_with_fallback(
                    device,
                    fallback,
                    self.format.rate,
                    u16::from(self.format.channels),
                )
                .inspect_err(|e| tracing::warn!(error = %e, slot, "can't play phone app sound"))
                .ok();
            }
            if let Some(player) = player {
                data.remove(0);
                super::super::scale(&mut data, phone_sound_volume());
                player.push(data);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use nectarlink_core::{MIRROR_PCM, MirrorAudioRouteConfig};

    use super::*;

    #[test]
    fn routed_streams_must_match_the_current_request_and_cover_every_app() {
        let request = MirrorAudioRoutes { nonce: 42, apps: vec!["com.example.app".into()] };
        let mut config = MirrorAudioConfig {
            codec: MIRROR_PCM.into(),
            rate: 48_000,
            channels: 2,
            capture: None,
            routes: None,
        };
        assert!(matches_request(None, &config));
        assert!(!matches_request(Some(&request), &config));
        config.routes = Some(MirrorAudioRouteConfig { nonce: 40, slots: vec![0, 1] });
        assert!(!matches_request(Some(&request), &config));
        for (slots, expected) in [(vec![], true), (vec![0], false), (vec![0, 1], true), (vec![0, 2], false)] {
            config.routes = Some(MirrorAudioRouteConfig { nonce: 42, slots });
            assert_eq!(matches_request(Some(&request), &config), expected);
            assert!(!matches_request(None, &config));
        }
    }

    #[test]
    fn app_output_inheritance_is_distinct_from_explicit_system_default() {
        let global = Some("headset".to_owned());
        assert_eq!(endpoints(global.clone(), None), (global.clone(), None));
        assert_eq!(endpoints(global.clone(), Some("")), (None, None));
        assert_eq!(endpoints(global.clone(), Some("speakers")), (Some("speakers".into()), global.clone()));
        assert_eq!(endpoints(global, Some("headset")), (Some("headset".into()), None));
    }
}
