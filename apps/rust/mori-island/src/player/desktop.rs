use super::*;
use crate::desktop::{label, Hit, Icon, Model, Track as Song};
use windows_sys::Win32::Graphics::GdiPlus::GpGraphics;
mod layout;
pub(crate) use layout::hit;
use layout::DeckLayout;
extern "C" fn cover(context: *mut c_void, index: i32, b: *const R, _: f32) -> bool {
    unsafe {
        let icon = &mut *context.cast::<Icon>();
        icon.draw(*b, index == -1, index >= 0 || index == -2)
    }
}
/// The settled deck is reused until something visible changes. The
/// presenting clock is in milliseconds, the painted time is in seconds.
/// Keep covers and queues shared; levels are drawn separately every tick.
pub(crate) struct Frame {
    size: (i32, i32, u32),
    song: Song,
    notice: String,
    hot: Hit,
    lyrics: bool,
    meters: Vec<LiveMeter>,
}

impl Frame {
    pub(crate) fn matches(&self, m: &Model, size: (i32, i32, u32)) -> bool {
        let a = &self.song;
        let b = m.track;
        let second = |s: &Song| s.view.position.unwrap_or(s.elapsed) / 1000;
        let same_source = |a: &crate::AudioRow, b: &crate::AudioRow| {
            a.id == b.id
                && a.volume == b.volume
                && a.muted == b.muted
                && a.audible == b.audible
                && a.name == b.name
        };
        self.size == size
            && self.hot == m.hot
            && self.lyrics == m.lyrics
            && self.notice == m.notice
            && a.id == b.id
            && a.playing == b.playing
            && a.length == b.length
            && second(a) == second(b)
            && a.app_only == b.app_only
            && a.toggle == b.toggle
            && a.previous == b.previous
            && a.next == b.next
            && a.title == b.title
            && a.artist == b.artist
            && a.mode == b.mode
            && a.can_cycle == b.can_cycle
            && a.has_queue == b.has_queue
            && a.netease_id == b.netease_id
            && a.view.peek == b.view.peek
            && a.view.strip_volume == b.view.strip_volume
            && a.view.lyrics_on == b.view.lyrics_on
            && a.view.requested_song == b.view.requested_song
            && a.view.room == b.view.room
            && a.view.scroll == b.view.scroll
            && a.view.scrub == b.view.scrub
            && a.view.thumb.is_some() == b.view.thumb.is_some()
            && std::sync::Arc::ptr_eq(&a.queue, &b.queue)
            && match (&a.cover, &b.cover) {
                (None, None) => true,
                (Some(x), Some(y)) => std::sync::Arc::ptr_eq(x, y),
                _ => false,
            }
            && a.mix.ticket == b.mix.ticket
            && a.mix.solo == b.mix.solo
            && match (&a.mix.current, &b.mix.current) {
                (None, None) => true,
                (Some(x), Some(y)) => same_source(x, y),
                _ => false,
            }
            && a.mix.others.len() == b.mix.others.len()
            && a.mix
                .others
                .iter()
                .zip(b.mix.others.iter())
                .all(|(x, y)| same_source(x, y))
    }
    pub(crate) fn animated(&self) -> bool {
        !self.meters.is_empty()
    }
    pub(crate) fn overlay(
        &self,
        g: &Graphics,
        m: &Model,
        levels: [f32; 3],
        alpha: f32,
    ) -> Option<()> {
        for bar in &self.meters {
            let peak = bar
                .source
                .and_then(|i| m.track.mix.others.get(i))
                .map(|row| row.peak);
            bar.draw(g, levels, peak, alpha)?;
        }
        Some(())
    }
}

pub(crate) fn draw(
    g: Graphics,
    dc: *mut GpGraphics,
    size: (i32, i32, u32),
    density: f32,
    m: &Model,
    album: &mut crate::desktop::CoverCache,
) -> Option<Frame> {
    let scale = size.2 as f32 / 96.;
    let w = size.0 as f32 / scale;
    let t = m.track;
    let title = t.title.encode_utf16().collect::<Vec<_>>();
    let master = t.mix.current.as_ref();
    let source = master
        .map(|v| String::from_utf16_lossy(&v.name))
        .unwrap_or_default();
    let sub = if !m.notice.is_empty() {
        m.notice.to_owned()
    } else if master.is_some_and(|v| v.muted) {
        if source.is_empty() {
            "已静音".into()
        } else {
            format!("{source} · 已静音")
        }
    } else if t.app_only {
        if t.playing {
            "应用音频 · 发声中".into()
        } else {
            "应用音频".into()
        }
    } else if t.artist.is_empty() {
        source
    } else if source.is_empty() || t.artist == source {
        t.artist.clone()
    } else {
        format!("{} · {source}", t.artist)
    }
    .encode_utf16()
    .collect::<Vec<_>>();
    let mut icon = crate::desktop::Icon {
        dc,
        art: t.cover.as_ref(),
        cache: album,
        scale: density,
    };
    let layout = DeckLayout::new(t, w);
    let notes = ["发声中", "已静音", "已暂停"].map(|s| {
        if layout.mixer {
            s.encode_utf16().collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    });
    let mix = t
        .mix
        .others
        .iter()
        .take(if layout.mixer { usize::MAX } else { 0 })
        .enumerate()
        .map(|(i, v)| Source {
            title: label(&v.name),
            subtitle: label(
                &notes[if v.muted {
                    1
                } else if v.audible {
                    0
                } else {
                    2
                }],
            ),
            action_x: w - 38.,
            slider_w: 82.,
            slider_x: w - 128.,
            mute_x: 0.,
            text_end: w - 134.,
            volume: v.volume,
            peak: v.peak,
            index: i as i32,
            play: false,
            action: true,
            has_volume: true,
            muted: v.muted,
            playing: v.audible,
            audible: v.audible && !v.muted,
            row_hot: m.hot == Hit::Focus(v.id),
            mute_hot: false,
            slider_hot: m.hot == Hit::Gain(v.id),
            action_hot: m.hot == Hit::Mute(v.id),
        })
        .collect::<Vec<_>>();

    let rows = t
        .queue
        .iter()
        .filter(|s| layout.queue > 0 && !s.current)
        .map(|s| super::Track {
            title: label(&s.title),
            artist: label(&s.artist),
            number: s.index + 1,
            pending: t.view.requested_song == Some(s.id),
            hot: m.hot == Hit::SelectSong(s.id),
        })
        .collect::<Vec<_>>();
    let mode = match t.mode {
        1 => "列表循环",
        2 => "单曲循环",
        3 => "随机播放",
        4 => "顺序播放",
        5 => "心动模式",
        _ if t.can_cycle => "切换模式",
        _ => "",
    }
    .encode_utf16()
    .collect::<Vec<_>>();
    let d = Deck {
        title: label(&title),
        subtitle: label(&sub),
        mode_label: label(&mode),
        notice: Text::default(),
        lyrics: layout.lyrics,
        fold: layout.fold,
        queue_toggle: layout.toggle,
        mode: layout.mode,
        track: layout.track,
        centers: layout.centers,
        levels: [0.; 3],
        transport_y: layout.transport_y,
        timeline_y: layout.timeline_y,
        action_y: layout.action_y,
        volume_y: layout.volume_y,
        volume_right: layout.volume_right,
        volume: master.map_or(0., |r| r.volume),
        scrub: t.view.scrub.unwrap_or(-1.),
        duration: t.length / 1000,
        elapsed: t.view.position.unwrap_or(t.elapsed) / 1000,
        top: layout.top,
        bottom: layout.bottom,
        overflow: layout.overflow,
        start: layout.start,
        queue_h: layout.queue,
        pitch: layout.pitch,
        from_bottom: layout.scroll as f32,
        thumb_y: layout.thumb_y,
        thumb_h: layout.thumb_h,
        media: !t.app_only,
        compact: layout.compact,
        playing: t.playing,
        muted: master.is_some_and(|r| r.muted),
        available: true,
        focus: false,
        lyrics_on: m.lyrics,
        queue_open: !rows.is_empty(),
        lyrics_hot: m.hot == Hit::Lyrics,
        fold_hot: m.hot == Hit::Close,
        queue_hot: m.hot == Hit::Queue,
        mode_hot: m.hot == Hit::Mode,
        mode_control: t.can_cycle,
        netease: t.has_queue,
        show_volume: layout.volume,
        mute_hot: master.is_some_and(|v| m.hot == Hit::Mute(v.id)),
        slider_hot: master.is_some_and(|v| m.hot == Hit::Gain(v.id)),
        mixer: layout.mixer,
        solo_button: t.mix.ticket != 0,
        solo: t.mix.solo,
        solo_hot: m.hot == Hit::Solo(t.mix.ticket),
        queue: !rows.is_empty(),
        requested: t.view.requested_song.is_some(),
        thumb: t.view.thumb.is_some() || m.hot == Hit::ScrollAudio,
        hot: [
            m.hot == Hit::Previous,
            m.hot == Hit::Play,
            m.hot == Hit::Next,
        ],
        sources: mix.as_ptr(),
        num_sources: mix.len(),
        tracks: std::ptr::null(),
        num_tracks: 0,
        context: (&mut icon as *mut crate::desktop::Icon).cast(),
        icon: cover,
    };
    let meters = std::cell::RefCell::new(Vec::new());
    Player {
        d: &d,
        queue_position: t.queue_position(),
        meters: Some(&meters),
        g,
        w,
        scale,
        opacity: 1.,
    }
    .draw(&mix, &rows)?;
    Some(Frame {
        size,
        song: t.clone(),
        notice: m.notice.to_owned(),
        hot: m.hot,
        lyrics: m.lyrics,
        meters: meters.into_inner(),
    })
}
