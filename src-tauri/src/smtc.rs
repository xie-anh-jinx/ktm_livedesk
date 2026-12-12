//! Windows System Media Transport Controls (SMTC) listener.
//! Monitors active media sessions (Spotify, browsers, media players) and emits
//! `now-playing` JSON `{ "Title": "...", "Artist": "..." }` to `window.livelyCurrentTrack`.

use serde::Serialize;

#[allow(dead_code)]
#[derive(Clone, Serialize, PartialEq, Eq)]
pub struct NowPlayingPayload {
    #[serde(rename = "Title")]
    pub title: String,
    #[serde(rename = "Artist")]
    pub artist: String,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::NowPlayingPayload;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tauri::{AppHandle, Emitter};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    fn fetch_current_track(
        manager: &GlobalSystemMediaTransportControlsSessionManager,
    ) -> Option<NowPlayingPayload> {
        let session = manager.GetCurrentSession().ok()?;
        let playback = session.GetPlaybackInfo().ok()?;
        let status = playback.PlaybackStatus().ok()?;
        if status != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
            return None;
        }

        let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let title = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
        let artist = props
            .Artist()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();

        if title.trim().is_empty() && artist.trim().is_empty() {
            return None;
        }

        Some(NowPlayingPayload {
            title: if title.trim().is_empty() {
                "Now Playing".to_string()
            } else {
                title
            },
            artist: if artist.trim().is_empty() {
                "Windows Media".to_string()
            } else {
                artist
            },
        })
    }

    pub fn start(app: AppHandle, stop_flag: Arc<AtomicBool>) {
        std::thread::Builder::new()
            .name("livedesk-smtc".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut last_sent: Option<NowPlayingPayload> = None;
                let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;

                while !stop_flag.load(Ordering::Relaxed) {
                    if manager.is_none() {
                        manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                            .ok()
                            .and_then(|op| op.join().ok());
                    }

                    if let Some(ref mgr) = manager {
                        if let Some(track) = fetch_current_track(mgr) {
                            if last_sent.as_ref() != Some(&track) {
                                last_sent = Some(track.clone());
                                let _ = app.emit("now-playing", track);
                            }
                        }
                    }

                    std::thread::sleep(Duration::from_millis(1000));
                }
                CoUninitialize();
            })
            .ok();
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use tauri::AppHandle;

    pub fn start(_app: AppHandle, _stop_flag: Arc<AtomicBool>) {}
}

pub use imp::start;
