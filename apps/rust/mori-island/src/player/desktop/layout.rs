//! One DIP layout for painting, resizing, scrolling and media controls.
//! Tall lists move independently of the transport nearest the taskbar.
use super::*;

pub(super) struct DeckLayout {
    pub compact: bool,
    pub volume: bool,
    pub hero: i32,
    pub top: i32,
    pub start: i32,
    pub bottom: i32,
    pub queue: i32,
    pub mixer: bool,
    pub pitch: f32,
    pub overflow: i32,
    pub scroll: i32,
    pub thumb_y: f32,
    pub thumb_h: f32,
    pub transport_y: f32,
    pub timeline_y: f32,
    pub volume_y: f32,
    pub volume_right: f32,
    pub action_y: f32,
    pub centers: [f32; 3],
    pub mode: R,
    pub fold: R,
    pub lyrics: R,
    pub toggle: R,
    pub track: R,
}

impl DeckLayout {
    pub fn new(t: &Song, w: f32) -> Self {
        let timeline = t.length >= 1000 || t.has_queue;
        let media = !t.app_only;
        let volume = t.mix.current.is_some() && !t.view.strip_volume;
        let compact = t.view.peek && timeline && media && volume;
        let hero = if compact {
            146
        } else {
            (if !media {
                63
            } else if timeline {
                145
            } else {
                108
            }) + if volume { 32 } else { 0 }
        };
        let n = t.mix.others.len() as i32;
        let mixer = !compact && (n > 0 || t.mix.solo);
        let rows = if mixer { 40 + 42 * n } else { 0 };
        let queue = t.queue_height();
        let top = if rows + queue > 0 { 6 } else { 0 };
        let room = if t.view.room > 0 {
            (t.view.room - hero - top).max(44)
        } else {
            rows + queue
        };
        let shrink = (rows - room).clamp(0, 6 * n);
        let pitch = 42. - shrink as f32 / n.max(1) as f32;
        let total = queue + rows - shrink;
        let visible = total.min(room);
        let bottom = top + visible;
        let overflow = total - visible;
        let scroll = t.view.scroll.clamp(0, overflow);
        let start = top - overflow + scroll;
        let rail = (visible - 14) as f32;
        let (thumb_y, thumb_h) = if overflow > 0 {
            let h = (rail * visible as f32 / total as f32).clamp(16., rail);
            (
                top as f32 + 7. + (rail - h) * (1. - scroll as f32 / overflow as f32),
                h,
            )
        } else {
            (0., 0.)
        };
        let y = bottom as f32 + 6.;
        let transport_y = y + if compact { 70. } else { 72. };
        let timeline_y = y + if compact { 70. } else { 118. };
        let volume_y = y + hero as f32 - 43.;
        let volume_right = w - if compact && (t.can_cycle || t.mode != 0) {
            150.
        } else {
            60.
        };
        let action_y = y + if compact { 26. } else { 23. };
        let gutter =
            (if compact { 53. } else { 21. }) + if t.length >= 3_600_000 { 62. } else { 40. };
        let track = r(gutter, timeline_y - 17., (w - 2. * gutter).max(1.), 34.);
        let mode = r(
            w - 95.,
            if compact {
                volume_y - 1.
            } else {
                transport_y - 14.
            },
            77.,
            28.,
        );
        let fold = r(w - 49., action_y - 16., 34., 32.);
        let toggle = if t.has_queue {
            r(w - 85., action_y - 16., 34., 32.)
        } else {
            R::default()
        };
        let lyrics = if t.supports_lyrics() {
            r(
                w - if t.has_queue { 139. } else { 103. },
                action_y - 16.,
                50.,
                32.,
            )
        } else {
            R::default()
        };
        let mut centers = [-1.; 3];
        if media {
            if compact {
                if t.previous {
                    centers[0] = 26.;
                }
                if t.next {
                    centers[2] = w - 26.;
                }
            } else {
                let mut x = 139_f32.min(w - 204.);
                for (i, enabled) in [t.previous, t.toggle, t.next].into_iter().enumerate() {
                    if enabled {
                        centers[i] = x;
                        x += if w < 352. { 41. } else { 44. };
                    }
                }
            }
        }
        Self {
            compact,
            volume,
            hero,
            top,
            start,
            bottom,
            queue,
            mixer,
            pitch,
            overflow,
            scroll,
            thumb_y,
            thumb_h,
            transport_y,
            timeline_y,
            volume_y,
            volume_right,
            action_y,
            centers,
            mode,
            fold,
            lyrics,
            toggle,
            track,
        }
    }
}

impl Song {
    // Match the actual SMTC AppUserModelID or executable, never a song,
    // window title, or an unrelated browser tab containing "QQMusic".
    pub fn qq_source(source: &str) -> bool {
        let app = source.rsplit(['\\', '/']).next().unwrap_or_default();
        app.eq_ignore_ascii_case("Tencent.QQMusic")
            || app.eq_ignore_ascii_case("QQMusic.exe")
            || app.eq_ignore_ascii_case("QQMusic")
    }
    pub fn qq_music(&self) -> bool {
        !self.app_only && self.id != 0 && !self.video && Self::qq_source(&self.player)
    }
    pub fn supports_lyrics(&self) -> bool {
        !self.app_only && self.id != 0 && !self.video
            && (self.has_queue || self.netease_id.is_some() || self.qq_music())
    }
    /// Only stationary buttons may be pressed on the last frames of the
    /// opening contour. Lists, scrubbers and live device rows stay locked.
    pub fn opening_button(&self, w: f32, target: Hit) -> Option<[f32; 4]> {
        let layout = DeckLayout::new(self, w);
        let b = match target {
            Hit::Queue => layout.toggle,
            Hit::Lyrics => layout.lyrics,
            Hit::Close => layout.fold,
            Hit::Previous | Hit::Play | Hit::Next => {
                let i = match target {
                    Hit::Previous => 0,
                    Hit::Play => 1,
                    _ => 2,
                };
                let x = layout.centers[i];
                if x < 0. {
                    return None;
                }
                r(x - 19., layout.transport_y - 19., 38., 38.)
            }
            _ => return None,
        };
        (b.w > 0. && b.h > 0.).then_some([b.x, b.y, b.w, b.h])
    }
    /// UI Automation is only requested for an open, settled player. Use
    /// DeckLayout for both the displayed and the scroll-clipped row bounds.
    pub fn accessible_buttons(&self, w: f32) -> Vec<crate::desktop::AccessibleButton> {
        let layout = DeckLayout::new(self, w);
        let mut rows = Vec::new();
        let mut add = |action: Hit, name: String, b: R, list: bool| {
            let (top, bottom) = if list {
                (layout.top as f32, layout.bottom as f32)
            } else {
                (0., (layout.bottom + layout.hero) as f32)
            };
            let x = b.x.max(0.);
            let y = b.y.max(top);
            let width = (b.x + b.w).min(w) - x;
            let height = (b.y + b.h).min(bottom) - y;
            if width > 0.
                && height > 0.
                && hit(x + width * 0.5, y + height * 0.5, w, self) == action
            {
                rows.push(crate::desktop::AccessibleButton::new(
                    action,
                    name,
                    [x, y, width, height],
                ));
            }
        };
        add(
            Hit::Lyrics,
            if self.view.lyrics_on {
                "关闭歌词"
            } else {
                "打开歌词"
            }
            .into(),
            layout.lyrics,
            false,
        );
        add(
            Hit::Queue,
            if self.has_queue && layout.queue > 0 {
                "收起播放列表"
            } else {
                "查看播放列表"
            }
            .into(),
            layout.toggle,
            false,
        );
        add(Hit::Close, "收起音乐面板".into(), layout.fold, false);
        if self.can_cycle {
            add(Hit::Mode, "切换播放模式".into(), layout.mode, false);
        }
        for (x, (hit, label)) in layout.centers.into_iter().zip([
            (Hit::Previous, "上一首"),
            (
                Hit::Play,
                if self.playing {
                    "暂停播放"
                } else {
                    "播放"
                },
            ),
            (Hit::Next, "下一首"),
        ]) {
            if x >= 0. {
                add(
                    hit,
                    label.into(),
                    r(x - 19., layout.transport_y - 19., 38., 38.),
                    false,
                );
            }
        }
        let mute = |src: &crate::AudioRow| {
            format!(
                "{}，{}",
                if src.muted { "取消静音" } else { "静音" },
                String::from_utf16_lossy(&src.name)
            )
        };
        if let Some(src) = self.mix.current.as_ref().filter(|_| layout.volume) {
            add(
                Hit::Mute(src.id),
                mute(src),
                r(7., layout.volume_y - 3., 32., 32.),
                false,
            );
        }
        if layout.queue > 0 {
            for (i, entry) in self.queue.iter().filter(|v| !v.current).enumerate() {
                let top = (layout.start + 32) as f32 + 34. * i as f32;
                if top >= layout.bottom as f32 {
                    break;
                }
                if top + 34. <= layout.top as f32 || entry.id == 0 {
                    continue;
                }
                add(
                    Hit::SelectSong(entry.id),
                    format!(
                        "播放 {}，{}",
                        String::from_utf16_lossy(&entry.title),
                        String::from_utf16_lossy(&entry.artist)
                    ),
                    r(8., top, w - 17., 34.),
                    true,
                );
            }
        }
        if layout.mixer {
            let y = (layout.start + layout.queue) as f32;
            if self.mix.ticket != 0 {
                add(
                    Hit::Solo(self.mix.ticket),
                    if self.mix.solo {
                        "取消独听"
                    } else {
                        "独听"
                    }
                    .into(),
                    r(w - 82., y + 1., 72., 30.),
                    true,
                );
            }
            for (i, src) in self.mix.others.iter().enumerate() {
                let top = y + 32. + i as f32 * layout.pitch;
                if top >= layout.bottom as f32 {
                    break;
                }
                if top + layout.pitch <= layout.top as f32 {
                    continue;
                }
                add(
                    Hit::Focus(src.id),
                    format!("切换音源，{}", String::from_utf16_lossy(&src.name)),
                    r(8., top + 2., w - 142., layout.pitch - 4.),
                    true,
                );
                add(
                    Hit::Mute(src.id),
                    mute(src),
                    r(w - 42., top + layout.pitch * 0.5 - 16., 32., 32.),
                    true,
                )
            }
        }
        rows
    }
    pub(super) fn queue_position(&self) -> Option<(i32, i32)> {
        let row = self.queue.iter().find(|row| row.current)?;
        if row.index < 0 || row.index >= row.queue_count {
            return None;
        }
        Some((row.index + 1, row.queue_count))
    }
    pub fn queue_height(&self) -> i32 {
        if self.view.peek || !self.has_queue {
            return 0;
        }
        let visible = self.queue.iter().filter(|s| !s.current).count() as i32;
        if visible > 0 {
            42 + 34 * visible
        } else {
            0
        }
    }
    pub fn player_height(&self) -> i32 {
        let l = DeckLayout::new(self, 488.);
        l.bottom + l.hero
    }
    pub fn gain(&self, id: u64, x: f32, width: f32) -> f32 {
        let (a, b) = if self.mix.current.as_ref().is_some_and(|r| r.id == id) {
            (42., DeckLayout::new(self, width).volume_right)
        } else {
            (width - 128., width - 46.)
        };
        ((x - a) / (b - a).max(1.)).clamp(0., 1.)
    }
    pub fn seek_position(&self, x: f32, width: f32) -> f32 {
        let rail = DeckLayout::new(self, width).track;
        ((x - rail.x) / rail.w).clamp(0., 1.)
    }
    /// Scrollable rows consume the wheel even when a slider happens to
    /// be under the pointer. The primary speaker's mute state is separate.
    pub fn wheel_audio(
        &mut self,
        hit: Hit,
        delta: i32,
        panel_y: Option<f32>,
    ) -> Option<(u64, f32)> {
        let target = if let Some(y) = panel_y {
            let l = DeckLayout::new(self, 488.);
            if l.overflow > 0 && (l.top as f32..l.bottom as f32).contains(&y) {
                // Precision touchpads emit fractions of a wheel notch.
                let raw = delta
                    .saturating_mul(42)
                    .saturating_add(self.view.wheel_remainder);
                let next = l.scroll.saturating_add(raw / 120).clamp(0, l.overflow);
                self.view.wheel_remainder = if next == 0 && raw < 0 || next == l.overflow && raw > 0
                {
                    0
                } else {
                    raw % 120
                };
                self.view.scroll = next;
                return None;
            }
            let (Hit::Gain(id) | Hit::Mute(id)) = hit else {
                return None;
            };
            id
        } else {
            if !matches!(hit, Hit::Music | Hit::Play | Hit::Gain(_) | Hit::Mute(_)) {
                return None;
            }
            self.mix.current.as_ref()?.id
        };
        let row = self
            .mix
            .current
            .iter()
            .chain(self.mix.others.iter())
            .find(|v| v.id == target)?;
        let mut value = 0.;
        crate::interaction::mori_island_wheel(row.volume, delta, &mut value)
            .then_some((target, value))
    }
    pub fn set_gain(&mut self, id: u64, next: f32) {
        if let Some(row) = self.mix.current.as_mut().filter(|v| v.id == id) {
            row.volume = next;
        } else if let Some(i) = self.mix.others.iter().position(|r| r.id == id) {
            std::sync::Arc::make_mut(&mut self.mix.others)[i].volume = next;
        }
    }
    pub fn scroll_audio(&mut self, delta: i32) {
        let l = DeckLayout::new(self, 488.);
        self.view.wheel_remainder = 0;
        self.view.scroll = l.scroll.saturating_add(delta).clamp(0, l.overflow);
    }
    pub fn present_list(&mut self, prev: &Self) {
        self.view = prev.view;
        let different = self.id != prev.id
            || (!std::sync::Arc::ptr_eq(&self.queue, &prev.queue) && self.queue != prev.queue);
        if different {
            self.view.thumb = None;
            self.view.wheel_remainder = 0;
            // The mixer is bottom-anchored. Keep the queue at the same
            // distance from the top while its labels or current song change.
            self.view.scroll = if self.queue_height() == 0 {
                0
            } else {
                let max = DeckLayout::new(self, 488.).overflow;
                if prev.queue_height() == 0 || self.player != prev.player {
                    max
                } else {
                    let before = DeckLayout::new(prev, 488.);
                    if before.scroll == 0 && before.overflow > 0 {
                        0
                    } else {
                        (max - (before.overflow - before.scroll)).max(0)
                    }
                }
            };
        }
    }
    pub fn move_thumb(&mut self, y: f32) {
        self.view.wheel_remainder = 0;
        let l = DeckLayout::new(self, 488.);
        let offset = *self.view.thumb.get_or_insert_with(|| {
            if (l.thumb_y..l.thumb_y + l.thumb_h).contains(&y) {
                y - l.thumb_y
            } else {
                l.thumb_h * 0.5
            }
        });
        let travel = ((l.bottom - l.top - 14) as f32 - l.thumb_h).max(1.);
        self.view.scroll = ((1. - (y - offset - l.top as f32 - 7.) / travel).clamp(0., 1.)
            * l.overflow as f32)
            .round() as i32;
    }
}

#[test]
fn remembered_lyrics_dont_leak_into_video_controls() {
    let mut t = Song {
        id: 81,
        playing: true,
        length: 50000,
        player: "douyin.exe".into(),
        ..Default::default()
    };
    t.view.lyrics_on = true;
    for w in [340., 456., 488.] {
        assert_eq!(DeckLayout::new(&t, w).lyrics.w, 0.);
        assert_ne!(hit(w - 78., 29., w, &t), Hit::Lyrics);
        assert!(!t.accessible_buttons(w).iter().any(|v| v.hit == Hit::Lyrics));
    }
    for source in ["Tencent.QQMusic", "QQMusic", r"C:\Tencent\QQMusic.exe"] {
        t.player = source.into();
        assert!(t.qq_music() && t.supports_lyrics());
        assert!(!t.has_queue);
        for width in [340., 456., 488.] {
            let deck = DeckLayout::new(&t, width);
            let (x, y) = deck.lyrics.mid();
            assert_eq!(hit(x, y, width, &t), Hit::Lyrics);
            assert!(t.accessible_buttons(width).iter().any(|b| b.hit == Hit::Lyrics));
        }
    }
    t.video = true;
    assert!(!t.supports_lyrics());
    t.video = false;
    for app in ["QQ.exe", "QQMusicHelper.exe", "chrome.exe", "other.qqmusic", "QQMusic.exe.bak"] {
        t.player = app.into();
        assert!(!t.supports_lyrics());
    }
    t.player = "cloudmusic.exe".into();
    t.netease_id = Some(8);
    assert_eq!(hit(410., 29., 488., &t), Hit::Lyrics);
    assert!(t
        .accessible_buttons(488.)
        .iter()
        .any(|v| v.hit == Hit::Lyrics));
    t.view.lyrics_on = false;
    t.netease_id = None;
    t.has_queue = true;
    assert!(t.supports_lyrics());
    t.app_only = true;
    assert!(!t.supports_lyrics());
}

pub(crate) fn hit(x: f32, y: f32, w: f32, t: &Song) -> Hit {
    let l = DeckLayout::new(t, w);
    let inside = |b: R| x >= b.x && y >= b.y && x < b.x + b.w && y < b.y + b.h;
    if y < l.bottom as f32 {
        if y < l.top as f32 {
            return Hit::None;
        }
        if l.overflow > 0 && x >= w - 9. {
            return Hit::ScrollAudio;
        }
        let dy = y - l.start as f32;
        if dy < l.queue as f32 {
            if dy >= 32. && (8.0..w - 8.).contains(&x) {
                if let Some(s) = t
                    .queue
                    .iter()
                    .filter(|s| !s.current)
                    .nth(((dy - 32.) / 34.) as usize)
                    .filter(|s| s.id != 0)
                {
                    return Hit::SelectSong(s.id);
                }
            }
            return Hit::None;
        }
        let dy = dy - l.queue as f32;
        if dy < 32. {
            return if t.mix.ticket != 0 && x >= w - 82. && x < w - 10. && (1.0..31.).contains(&dy) {
                Hit::Solo(t.mix.ticket)
            } else {
                Hit::None
            };
        }
        let i = ((dy - 32.) / l.pitch) as usize;
        if let Some(v) = t.mix.others.get(i) {
            let mid = dy - 32. - (i as f32 + 0.5) * l.pitch;
            if x >= w - 42. && x < w - 10. && mid.abs() <= 16. {
                return Hit::Mute(v.id);
            }
            if x >= w - 128. && x < w - 46. && mid.abs() <= 13. {
                return Hit::Gain(v.id);
            }
            if x >= 8. && x < w - 134. && mid.abs() < l.pitch * 0.5 - 2. {
                return Hit::Focus(v.id);
            }
        }
        return Hit::None;
    }
    if let Some(src) = t.mix.current.as_ref().filter(|_| l.volume) {
        if inside(r(7., l.volume_y - 3., 32., 32.)) {
            return Hit::Mute(src.id);
        }
        if inside(r(
            42.,
            l.volume_y - 1.,
            (l.volume_right - 42.).max(40.),
            28.,
        )) {
            return Hit::Gain(src.id);
        }
    }
    if t.app_only {
        return Hit::None;
    }
    if inside(l.toggle) {
        return Hit::Queue;
    }
    if t.can_cycle && inside(l.mode) {
        return Hit::Mode;
    }
    if inside(l.lyrics) {
        return Hit::Lyrics;
    }
    if inside(l.fold) {
        return Hit::Close;
    }
    if t.seek && t.length >= 1000 && inside(l.track) {
        return Hit::Seek;
    }
    for (i, center) in l.centers.into_iter().enumerate() {
        if center >= 0. && inside(r(center - 19., l.transport_y - 19., 38., 38.)) {
            return [Hit::Previous, Hit::Play, Hit::Next][i];
        }
    }
    Hit::None
}
