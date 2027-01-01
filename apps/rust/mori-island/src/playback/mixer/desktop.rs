//! Audio-session handles and process identities stay on the MTA worker.
use super::*;
use crate::{
    desktop::{Hit, Track},
    playback::solo,
};
use std::sync::Arc;
#[derive(Clone, Default)]
pub struct AudioRow {
    pub id: u64,
    pub name: Vec<u16>,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
    pub audible: bool,
}
#[derive(Clone, Default)]
pub struct Mix {
    pub current: Option<AudioRow>,
    pub others: Arc<Vec<AudioRow>>,
    pub ticket: u64,
    pub solo: bool,
    pub offset: usize,
    pub(crate) media_pid: u32,
    pub(crate) sampled: i64,
}
struct Bound {
    id: u64,
    file: String,
    key: Vec<u16>,
    pid: u32,
    row: AudioRow,
    media: bool,
}
#[derive(Default)]
pub struct AudioEngine {
    mixer: Mixer,
    solo: solo::Solo,
    items: Vec<Bound>,
    next: u64,
    pinned: Option<u64>,
    primary: Option<u64>,
}
fn matches_source(app: &str, file: &str) -> bool {
    let file = file.to_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    let app = app.to_lowercase();
    !stem.is_empty()
        && (app == file
            || app == stem
            || app.rsplit(['\\', '/']).next() == Some(file.as_str())
            || matches!(
                stem,
                "cloudmusic"
                    | "spotify"
                    | "qqmusic"
                    | "applemusic"
                    | "msedge"
                    | "chrome"
                    | "firefox"
            ) && app.contains(stem))
}
impl AudioEngine {
    pub fn clear(&mut self) {
        self.solo = Default::default();
        self.items.clear();
        self.mixer = Default::default();
        self.primary = None;
        self.pinned = None;
    }
    pub fn has_active_sessions(&self) -> bool {
        !self.items.is_empty()
    }
    pub fn sample(&mut self, track: &mut Track, source: &str, open: bool, now: i64) {
        if cfg!(test) {
            return;
        }
        let Some(lists) = self.mixer.enumerate() else {
            self.clear();
            return;
        };
        self.mixer.process.advance(now);
        let mut channels = Vec::new();
        let inspect = open || solo::mori_island_solo_active(&self.solo);
        let Some(sources) = Mixer::scan(
            Mixer::all_sessions(lists),
            unsafe { GetCurrentProcessId() },
            |pid, fallback| self.mixer.process.resolve_with(pid, fallback),
            inspect,
            |v| {
                if let Some(c) = solo::Channel::retain(v) {
                    channels.push(c)
                }
                true
            },
        ) else {
            self.clear();
            return;
        };
        let mut items = Vec::new();
        for s in sources {
            let file = String::from_utf16_lossy(s.app.file());
            let media = track.id != 0 && matches_source(source, &file);
            if !s.level.active && !media {
                continue;
            }
            let previous = self
                .items
                .iter()
                .find(|v| v.pid == s.pid && v.key == s.app.key)
                .or_else(|| self.items.iter().find(|v| v.key == s.app.key));
            let id = previous.map(|v| v.id).unwrap_or_else(|| {
                self.next = self.next.wrapping_add(1).max(1);
                self.next
            });
            let row = AudioRow {
                id,
                name: if s.app.label.is_empty() {
                    s.app.file().to_vec()
                } else {
                    s.app.label.to_vec()
                },
                volume: s.level.volume,
                muted: s.level.muted,
                peak: s.level.peak,
                audible: s.level.peak > 0.0002 && !s.level.muted,
            };
            items.push(Bound {
                id,
                file,
                key: s.app.key.clone(),
                pid: s.pid,
                row,
                media,
            })
        }
        items.sort_by_key(|a| a.id);
        self.items = items;
        self.present(track, channels, inspect);
        track.mix.sampled = now;
    }
    fn present(&mut self, t: &mut Track, channels: Vec<solo::Channel>, inspect: bool) {
        let mut matching = self.items.iter().filter(|v| v.media);
        let media = matching.next().filter(|_| matching.next().is_none());
        let selected = self
            .pinned
            .and_then(|id| self.items.iter().find(|v| v.id == id));
        if selected.is_none() {
            self.pinned = None
        }
        let app_candidate = || {
            self.items
                .iter()
                .filter(|v| !v.media && (v.row.audible || Some(v.id) == self.primary))
                .max_by(|a, b| {
                    a.row
                        .audible
                        .cmp(&b.row.audible)
                        .then_with(|| (Some(a.id) == self.primary).cmp(&(Some(b.id) == self.primary)))
                        .then_with(|| a.row.peak.total_cmp(&b.row.peak))
                })
        };
        let primary = if let Some(v) = selected {
            Some(v)
        } else if t.id != 0 && t.playing {
            media
        } else {
            // An actively sounding app (such as a game) takes precedence over a
            // paused or dormant media player session.
            app_candidate().or(media)
        };
        self.primary = primary.map(|v| v.id);
        if let Some(v) = primary.filter(|v| !v.media) {
            let player = if v.file.is_empty() {
                format!("app:{}", v.id).into()
            } else {
                v.file.as_str().into()
            };
            *t = Track {
                id: v.id | (1 << 62),
                player,
                title: String::from_utf16_lossy(&v.row.name),
                artist: "应用音频".into(),
                playing: v.row.audible,
                app_only: true,
                ..Default::default()
            };
        }
        if t.title.is_empty() {
            self.solo = Default::default();
            return;
        }
        let media_pid = primary
            .filter(|v| v.media && (v.file.eq_ignore_ascii_case("cloudmusic.exe")
                || t.qq_music() && v.file.eq_ignore_ascii_case("qqmusic.exe")))
            .map_or(0, |v| v.pid);
        if !inspect {
            t.mix.media_pid = media_pid;
            t.mix.current = primary.map(|v| v.row.clone());
            return;
        }
        let key = primary.map_or(&[][..], |v| v.key.as_slice());
        self.solo.refresh_mixer(key, &channels);
        let mut other = self
            .items
            .iter()
            .filter(|v| Some(v.id) != self.primary)
            .collect::<Vec<_>>();
        other.sort_by_key(|v| (!v.media, v.id));
        t.mix = Mix {
            media_pid,
            sampled: 0,
            current: primary.map(|v| v.row.clone()),
            others: Arc::new(other.into_iter().map(|v| v.row.clone()).collect()),
            ticket: solo::mori_island_solo_ticket(&self.solo),
            solo: solo::mori_island_solo_active(&self.solo),
            offset: 0,
        };
    }
    /// Use only an unambiguous process match when ranking OS media
    /// sessions. A browser may have several independent audio channels.
    pub fn affinity(&self, app: &str) -> (bool, bool, bool) {
        let mut found = self
            .items
            .iter()
            .filter(|item| matches_source(app, &item.file));
        let Some(item) = found.next() else {
            return (false, false, false);
        };
        if found.next().is_some() {
            return (false, false, false);
        }
        (
            self.pinned == Some(item.id),
            item.row.audible,
            item.row.muted,
        )
    }
    pub fn act(&mut self, hit: Hit, ratio: f32) -> bool {
        let id = match hit {
            Hit::Gain(id) | Hit::Mute(id) | Hit::Focus(id) => id,
            Hit::Solo(_) => self.primary.unwrap_or(0),
            _ => return false,
        };
        let Some(v) = self.items.iter().find(|r| r.id == id) else {
            return false;
        };
        if cfg!(test) {
            return false;
        }
        let (pid, key, media, muted) = (v.pid, v.key.clone(), v.media, v.row.muted);
        match hit {
            Hit::Focus(_) => {
                if !self.mixer.has_session(pid, &key) {
                    return false;
                }
                self.pinned = (!media).then_some(id);
                self.solo = Default::default();
                true
            }
            Hit::Gain(_) => self.mixer.write(&key, Some(ratio), false),
            Hit::Mute(_) => self.mixer.write(&key, None, !muted),
            Hit::Solo(ticket) => {
                if !self.mixer.has_session(pid, &key) {
                    return false;
                }
                unsafe { solo::mori_island_solo_toggle(&mut self.solo, Text::borrow(&key), ticket) }
            }
            _ => false,
        }
    }
}
#[test]
fn mixed_sources_retain_selection_without_redirecting_actions() {
    let mut engine = AudioEngine::default();
    let bound = |id, media| Bound {
        id,
        file: format!("player{id}.exe"),
        key: vec![id as u16],
        pid: id as u32,
        row: AudioRow {
            id,
            name: format!("App {id}").encode_utf16().collect(),
            audible: true,
            ..Default::default()
        },
        media,
    };
    engine.items = vec![bound(1, true), bound(2, false)];
    let mut t = Track {
        id: 77,
        title: "song".into(),
        playing: true,
        ..Default::default()
    };
    engine.present(&mut t, vec![], true);
    assert!(!t.app_only);
    assert_eq!(t.mix.others[0].id, 2);
    // When the media player is paused, an audible game/app becomes primary.
    t.playing = false;
    engine.present(&mut t, vec![], true);
    assert!(t.app_only && t.playing && t.player.as_ref() == "player2.exe");
    assert_eq!(t.mix.others[0].id, 1);
    // Resuming media restores media focus unless the app was explicitly pinned.
    let mut resumed = Track {
        id: 77,
        title: "song".into(),
        playing: true,
        ..Default::default()
    };
    engine.present(&mut resumed, vec![], true);
    assert!(!resumed.app_only);
    engine.pinned = Some(2);
    engine.present(&mut resumed, vec![], true);
    assert!(resumed.app_only);
    engine.items.pop();
    assert!(!engine.act(Hit::Mute(2), 0.));
    assert!(matches_source("CloudMusic", "cloudmusic.exe"));
    assert!(!matches_source("myapp", "app.exe"));
}
