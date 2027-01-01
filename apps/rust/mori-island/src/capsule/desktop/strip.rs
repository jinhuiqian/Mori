//! Music occupies only its measured span. A dormant player, a system
//! sound or a browser tab that has never played does not take taskbar space.
use super::*;

#[derive(Default)]
struct AudioGate {
    player: std::sync::Arc<str>,
    played: bool,
    started: Option<u64>,
    sustained: bool,
    paused: Option<u64>,
}
impl AudioGate {
    fn visible(&mut self, track: &Track, now: u64, hold: bool) -> bool {
        if track.id == 0 || track.title.is_empty() {
            if self.played || !self.player.is_empty() {
                *self = Self::default();
            }
            return false;
        }
        if self.player != track.player {
            self.player = track.player.clone();
            self.played = false;
            self.started = None;
            self.sustained = false;
            self.paused = None;
        }
        if track.playing {
            self.played = true;
            let first = *self.started.get_or_insert(now);
            if !track.app_only || now.saturating_sub(first) >= 1_500 {
                self.sustained = true;
            }
            self.paused = None;
            return true;
        }
        if !self.played {
            return false;
        }
        if hold || track.mix.solo {
            self.paused = Some(now);
        }
        let start = *self.paused.get_or_insert(now);
        let linger = if !track.app_only {
            12_000
        } else if self.sustained {
            10_000
        } else {
            2_500
        };
        if now.saturating_sub(start) < linger {
            true
        } else {
            self.started = None;
            self.sustained = false;
            false
        }
    }
}

#[derive(Default)]
pub(super) struct MediaStrip {
    gate: AudioGate,
    title: String,
    units: Vec<u16>,
    dpi: i32,
    measured: Option<f32>,
    initialized: bool,
    from: f32,
    current: f32,
    target: i32,
    since: Option<u64>,
}
impl MediaStrip {
    pub(super) fn title(&mut self, track: &Track) -> &[u16] {
        if track.title != self.title {
            self.title.clone_from(&track.title);
            self.units.clear();
            self.units.extend(track.title.encode_utf16().take(256));
            self.dpi = 0;
        }
        &self.units
    }
    pub(super) fn span(&mut self, track: &Track, dpi: i32) -> i32 {
        self.title(track);
        // Pausing changes the transport glyph, not its side or hit target.
        // Let the visibility gate collapse the whole strip after inactivity.
        if self.dpi != dpi {
            self.dpi = dpi;
            self.measured = crate::panel_draw::measure_caption(&self.units, dpi);
        }
        if track.app_only {
            let Some(width) = self.measured else {
                return 140;
            };
            return ((38. + 17. + 8.5 + 8. + width).ceil() as i32).clamp(108, 176);
        }
        let Some(width) = self.measured else {
            return 200;
        };
        let fixed = 38. + 9. + 30. + if track.toggle { 40. } else { 8.5 };
        ((fixed + width).ceil() as i32).clamp(
            if track.toggle {
                SEPARATE_TRANSPORT
            } else {
                112
            },
            200,
        )
    }
    fn sample(&mut self, target: i32, dpi: i32, now: u64, animate: bool) -> (i32, f32) {
        let change = target != self.target;
        if !self.initialized || !animate {
            self.initialized = true;
            self.since = None;
            self.current = target as f32;
        } else if change {
            self.from = self.current;
            self.since = ((target - self.target).abs() > px(3, dpi)).then_some(now);
        }
        self.target = target;
        if let Some(start) = self.since {
            let (n, opacity, live) = crate::motion::media_transition(
                self.from,
                target as f32,
                dpi,
                now.saturating_sub(start),
            );
            if live {
                self.current = n;
                return (n.round() as i32, opacity);
            }
            self.since = None;
        }
        self.current = target as f32;
        (target, if target > 0 { 1. } else { 0. })
    }
}
impl View {
    pub fn media_moving(&self) -> bool {
        self.media.since.is_some() || self.count_motion.since.is_some()
    }
    /// Interpolate only the media segment. The right-hand hit targets keep
    /// their physical positions, even if the strip runs out of available room.
    pub fn layout(
        &mut self,
        space: i32,
        h: i32,
        dpi: i32,
        track: &Track,
        rec: Option<Recording>,
        activity: &Activity,
        now: u64,
        hold: bool,
        animate: bool,
    ) -> Layout {
        let visible = self.media.gate.visible(track, now, hold);
        let span = if visible {
            self.media.span(track, dpi)
        } else {
            0
        };
        let mut layout = Layout::sized(space, h, dpi, rec, activity, span);
        let target = layout.parts.media;
        let (width, alpha) = self.media.sample(
            target,
            dpi,
            now,
            animate && rec.is_none() && !activity.moving(),
        );
        let base = layout.w - target;
        layout.parts.media = width.min((space - base).max(0));
        layout.w = base + layout.parts.media;
        layout.media_active = visible && layout.parts.media >= px(74, dpi);
        layout.media_alpha = if !visible && track.title.is_empty() {
            0.
        } else {
            alpha
        };
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_playback_plate_preserves_live_pixels_and_is_released_on_pause() {
        let mut cached = View::new().unwrap();
        let mut direct = View::new().unwrap();
        // A moving span bypasses only the plate cache when the sampled
        // layout is supplied directly, giving us a full redraw to compare.
        direct.media.since = Some(900);
        let mut track = Track {
            id: 4,
            title: "背景与波形".into(),
            playing: true,
            toggle: true,
            length: 120000,
            ..Default::default()
        };
        for (now, dpi, hot) in [
            (1000, 96, false),
            (1023, 96, false),
            (1046, 96, true),
            (1070, 120, false),
            (1095, 120, false),
            (1120, 96, false),
            (1145, 96, false),
            (1170, 96, false),
            (1195, 96, false),
            (1220, 96, false),
            (1460, 96, false),
            (1490, 96, false),
            (1510, 96, false),
        ] {
            track.playing = now < 1510;
            track.view.position = Some(((now - 900) * 117) as i32);
            if now == 1145 {
                track.title = "下一首歌名".into();
            }
            if matches!(now, 1170 | 1195) {
                track.cover = Some(std::sync::Arc::new(Artwork {
                    w: 36,
                    h: 36,
                    bytes: [now as u8, 97, 192, 255].repeat(36 * 36),
                }));
            }
            let l = Layout::new(520, 36 * dpi / 96, dpi, &track, None);
            let model = Model {
                track: &track,
                recording: None,
                count: if now < 1220 { 3 } else { 2 },
                done: 1,
                overdue: false,
                hot: if hot { Hit::Eyes } else { Hit::None },
                pressed: Hit::None,
                motion: true,
                panel: Panel::Closed,
                lyrics: false,
                notice: "",
                devices: None,
                transfer: None,
            };
            for view in [&mut cached, &mut direct] {
                view.compact(l, &model, now, 0, (l.w - 10, l.h / 2), 500.)
                    .unwrap();
            }
            assert!(direct.playing_plate.is_none());
            assert_eq!(cached.playing_plate.is_some(), track.playing);
            if let Some(plate) = &cached.playing_plate {
                assert!(plate.pixels.capacity() <= PlaybackPlate::LIMIT);
            }
            assert!(
                cached.strip.pixels_for(l.w, l.h).unwrap()
                    == direct.strip.pixels_for(l.w, l.h).unwrap(),
                "frame {now}"
            );
        }
    }

    #[test]
    fn local_clock_retains_lyrics_without_queue_and_panel_closing_does_not_damage_its_pixels() {
        let mut v = View::new().unwrap();
        let t = Track {
            id: 7,
            title: "本地计时".into(),
            playing: true,
            toggle: true,
            netease_id: Some(123),
            length: 90000,
            ..Default::default()
        };
        // Logs can supply timing even with no Windows transport session.
        assert_eq!(Panel::Player.hit(399., 30., 488., &t), Hit::Lyrics);
        assert_eq!(Panel::Player.hit(355., 30., 488., &t), Hit::None);
        let anchor = [228, 420, 516, 456];
        let bounds = [76, 255, 564, 400];
        let model = Model {
            track: &t,
            recording: None,
            count: 2,
            done: 1,
            overdue: false,
            hot: Hit::None,
            pressed: Hit::None,
            motion: true,
            panel: Panel::Player,
            lyrics: false,
            notice: "",
            devices: None,
            transfer: None,
        };
        let content = |v: &View| unsafe {
            std::slice::from_raw_parts(v.content.pixels, 488 * 145 * 4).to_vec()
        };
        let _ = v.panel(&model, anchor, bounds, 96, 1.).unwrap();
        let original = content(&v);
        for q in [0.9, 0.78, 0.56, 0.31] {
            let _ = v.panel(&model, anchor, bounds, 96, q).unwrap();
            assert!(v.player_frame.is_some());
            assert!(content(&v) == original);
        }
        let _ = v.panel(&model, anchor, bounds, 96, 0.68).unwrap();
        // Reversing the reveal reuses intact artwork until a visible
        // input changes. A stale player key must not survive a toggle.
        assert!(content(&v) == original);
        let mut next = t.clone();
        next.view.position = Some(780);
        let mut changed = Model {
            track: &next,
            ..model
        };
        assert!(v
            .player_frame
            .as_ref()
            .unwrap()
            .matches(&changed, (488, 145, 96)));
        changed.hot = Hit::Play;
        assert!(!v
            .player_frame
            .as_ref()
            .unwrap()
            .matches(&changed, (488, 145, 96)));
        v.panel(&changed, anchor, bounds, 96, 1.).unwrap();
        assert!(content(&v) != original);
        changed.hot = Hit::None;
        let mut advanced = next.clone();
        advanced.view.position = Some(24000);
        changed.track = &advanced;
        v.panel(&changed, anchor, bounds, 96, 1.).unwrap();
        assert!(content(&v) != original);
        let mut replacement = advanced.clone();
        replacement.title = "第二段".into();
        changed.track = &replacement;
        assert!(!v
            .player_frame
            .as_ref()
            .unwrap()
            .matches(&changed, (488, 145, 96)));
        // Audio-only levels live in the overlay. They must change the
        // presented frame without being baked into the cached art.
        let audio = Track {
            app_only: true,
            playing: true,
            title: "测试音源".into(),
            ..Default::default()
        };
        changed.track = &audio;
        let output = |v: &View, box_: [i32; 4]| unsafe {
            std::slice::from_raw_parts(v.back.pixels, (box_[2] * box_[3] * 4) as usize).to_vec()
        };
        v.levels = [0.1; 3];
        let (_, box_) = v.panel(&changed, anchor, bounds, 96, 1.).unwrap();
        let cached = content(&v);
        let low = output(&v, box_);
        v.levels = [0.95; 3];
        v.panel(&changed, anchor, bounds, 96, 1.).unwrap();
        assert!(output(&v, box_) != low);
        assert!(content(&v) == cached);
        v.clear_panel();
        assert!(v.player_frame.is_none() && v.panel_samples.pixels.is_null());
        assert_eq!(v.saved_edge.capacity(), 0);
    }
    #[test]
    fn paused_players_are_local_to_the_source_and_only_linger_after_playback() {
        let mut gate = AudioGate::default();
        let mut t = Track {
            id: 1,
            title: "Audio".into(),
            player: "one".into(),
            ..Default::default()
        };
        assert!(!gate.visible(&t, 0, true));
        t.playing = true;
        assert!(gate.visible(&t, 1, false));
        t.playing = false;
        assert!(gate.visible(&t, 2, false));
        assert!(gate.visible(&t, 12_001, false));
        assert!(!gate.visible(&t, 12_002, false));
        assert!(gate.visible(&t, 12_003, true));
        assert!(gate.visible(&t, 24_002, false));
        t.mix.solo = true;
        assert!(gate.visible(&t, 25_000, false));
        t.player = "two".into();
        assert!(!gate.visible(&t, 25_001, false));
        // App-only audio (such as a game) stays hidden until audible, retracts
        // quickly after a short blip, and lingers across brief loading gaps
        // once sustained audio is observed.
        t.mix.solo = false;
        t.app_only = true;
        t.player = "game.exe".into();
        t.playing = false;
        assert!(!gate.visible(&t, 25_002, false));
        t.playing = true;
        assert!(gate.visible(&t, 25_003, false));
        t.playing = false;
        assert!(gate.visible(&t, 25_100, false));
        assert!(gate.visible(&t, 27_599, false));
        assert!(!gate.visible(&t, 27_600, false));
        t.playing = true;
        assert!(gate.visible(&t, 30_000, false));
        assert!(gate.visible(&t, 32_000, false));
        t.playing = false;
        assert!(gate.visible(&t, 32_100, false));
        assert!(gate.visible(&t, 42_099, false));
        assert!(!gate.visible(&t, 42_100, false));
    }
    #[test]
    fn pause_keeps_the_same_control_on_constrained_taskbars() {
        let mut v = View::new().unwrap();
        let a = Activity::default();
        for dpi in [96, 108, 120, 144, 168, 192] {
            for width in [244, 287, 298, 376] {
                let mut t = Track {
                    id: 3,
                    title: "通勤播客".into(),
                    playing: true,
                    toggle: true,
                    ..Default::default()
                };
                let space = px(width, dpi);
                let h = px(36, dpi);
                let before = v.layout(space, h, dpi, &t, None, &a, 100, false, false);
                let at = (0..before.parts.media)
                    .find(|&x| before.hit(x, h / 2, &t) == Hit::Play)
                    .unwrap();
                t.playing = false;
                let after = v.layout(space, h, dpi, &t, None, &a, 500, true, true);
                assert_eq!(after.w, before.w);
                assert_eq!(after.hit(at, h / 2, &t), Hit::Play);
                assert!(!v.media_moving());
            }
        }
    }
    #[test]
    fn title_and_controls_use_the_measured_span_and_hold_the_right_edge() {
        let mut v = View::new().unwrap();
        let mut t = Track {
            id: 1,
            title: "iiiiiiiiii".into(),
            playing: true,
            toggle: true,
            ..Default::default()
        };
        let a = Activity::default();
        for dpi in [96, 120, 144, 192] {
            let space = px(460, dpi);
            let h = px(36, dpi);
            let short = v.layout(space, h, dpi, &t, None, &a, 0, false, false);
            assert!(v.media.measured.is_some());
            t.title = "WWWWWWWWWW".into();
            let first = v.layout(space, h, dpi, &t, None, &a, 20, false, true);
            assert!(v.media_moving());
            let mid = v.layout(space, h, dpi, &t, None, &a, 105, false, true);
            let last = v.layout(space, h, dpi, &t, None, &a, 300, false, true);
            assert_eq!(first.w, short.w);
            assert!(mid.w > first.w && mid.w < last.w);
            assert!(!v.media_moving());
            for l in [short, mid, last] {
                assert_eq!(l.hit(l.w - h / 2, h / 2, &t), Hit::Eyes);
                assert_eq!(l.hit(l.w - h - px(20, dpi), h / 2, &t), Hit::Tasks);
                assert_eq!(l.hit(l.parts.media - px(16, dpi), h / 2, &t), Hit::Play);
            }
            t.playing = false;
            let paused = v.layout(space, h, dpi, &t, None, &a, 400, false, false);
            assert_eq!(paused.parts.media, last.parts.media);
            assert_eq!(
                paused.hit(last.parts.media - px(16, dpi), h / 2, &t),
                Hit::Play
            );
            assert!(!v.media_moving());
            let end = v.layout(space, h, dpi, &t, None, &a, 12_400, false, true);
            assert_eq!(end.hit(8, 8, &t), Hit::None);
            let folded = v.layout(space, h, dpi, &t, None, &a, 12_618, false, true);
            assert_eq!(folded.parts.media, 0);
            assert!(!v.media_moving());
            t.title = "iiiiiiiiii".into();
            t.playing = true;
        }
    }
}
