//! Playback panel, multi-source mixer and queue. All hit rectangles come
//! from the same layout as the native input controls. The media worker
//! retains application icons and album artwork between panel paints.
use crate::{
    audio::{timeline, Tick},
    panel_draw::*,
};
use std::ffi::c_void;
pub(crate) mod desktop;

#[repr(C)]
struct Source {
    title: Text,
    subtitle: Text,
    action_x: f32,
    slider_w: f32,
    slider_x: f32,
    mute_x: f32,
    text_end: f32,
    volume: f32,
    peak: f32,
    index: i32,
    play: bool,
    action: bool,
    has_volume: bool,
    muted: bool,
    playing: bool,
    audible: bool,
    row_hot: bool,
    mute_hot: bool,
    slider_hot: bool,
    action_hot: bool,
}

#[repr(C)]
struct Track {
    title: Text,
    artist: Text,
    number: i32,
    hot: bool,
    pending: bool,
}

type Icon = extern "C" fn(*mut c_void, i32, *const R, f32) -> bool;

#[repr(C)]
pub struct Deck {
    title: Text,
    subtitle: Text,
    mode_label: Text,
    notice: Text,
    lyrics: R,
    fold: R,
    queue_toggle: R,
    mode: R,
    track: R,
    centers: [f32; 3],
    levels: [f32; 3],
    transport_y: f32,
    timeline_y: f32,
    action_y: f32,
    volume_y: f32,
    volume_right: f32,
    volume: f32,
    scrub: f32,
    duration: i32,
    elapsed: i32,
    top: i32,
    bottom: i32,
    overflow: i32,
    start: i32,
    queue_h: i32,
    pitch: f32,
    from_bottom: f32,
    thumb_y: f32,
    thumb_h: f32,
    media: bool,
    compact: bool,
    playing: bool,
    muted: bool,
    available: bool,
    focus: bool,
    lyrics_on: bool,
    queue_open: bool,
    lyrics_hot: bool,
    fold_hot: bool,
    queue_hot: bool,
    mode_hot: bool,
    mode_control: bool,
    netease: bool,
    show_volume: bool,
    mute_hot: bool,
    slider_hot: bool,
    mixer: bool,
    solo_button: bool,
    solo: bool,
    solo_hot: bool,
    queue: bool,
    requested: bool,
    thumb: bool,
    hot: [bool; 3],
    sources: *const Source,
    num_sources: usize,
    tracks: *const Track,
    num_tracks: usize,
    context: *mut c_void,
    icon: Icon,
}

const _: () = {
    assert!(std::mem::size_of::<Source>() == 80 && std::mem::size_of::<Track>() == 40);
    assert!(std::mem::offset_of!(Deck, media) == 240);
    assert!(std::mem::offset_of!(Deck, sources) == 272 && std::mem::size_of::<Deck>() == 320);
};

// Meters sit over the cached lettering and controls on the native desktop.
// The C entry point continues drawing them in a single pass.
struct LiveMeter {
    x: f32,
    y: f32,
    height: f32,
    ink: u32,
    source: Option<usize>,
    clip: Option<R>,
}
impl LiveMeter {
    fn draw(&self, g: &Graphics, levels: [f32; 3], peak: Option<f32>, opacity: f32) -> Option<()> {
        let bars = if let Some(value) = peak {
            let peak = (value.max(0.).sqrt() * 1.15).clamp(0.22, 1.);
            [
                (levels[0] * peak / levels[1].max(0.35)).clamp(0.18, 1.),
                peak.clamp(0.24, 1.),
                (levels[2] * peak / levels[0].max(0.35)).clamp(0.18, 1.),
            ]
        } else {
            levels
        };
        let draw = |g: &Graphics| {
            meter(
                g,
                self.x,
                self.y,
                bars,
                reveal(self.ink, opacity),
                self.height,
            )
        };
        if let Some(b) = self.clip {
            g.clipped(b, draw)
        } else {
            draw(g)
        }
    }
}
struct Player<'a> {
    d: &'a Deck,
    // Native presentation metadata only. Keep the public Deck ABI stable.
    queue_position: Option<(i32, i32)>,
    meters: Option<&'a std::cell::RefCell<Vec<LiveMeter>>>,
    g: Graphics,
    w: f32,
    scale: f32,
    opacity: f32,
}

fn clock(seconds: i32) -> String {
    let hour = seconds / 3600;
    let min = seconds / 60 % 60;
    let sec = seconds % 60;
    if hour > 0 {
        format!("{hour}:{min:02}:{sec:02}")
    } else {
        format!("{min}:{sec:02}")
    }
}

pub(crate) fn transport(
    g: &Graphics,
    which: usize,
    playing: bool,
    x: f32,
    y: f32,
    tint: u32,
) -> Option<()> {
    let ink = Brush::solid(tint)?;
    if which == 1 && playing {
        for dx in [-4.5, 1.5] {
            g.round(&ink, r(x + dx, y - 5.75, 3., 11.5), 0.75)?;
        }
        return Some(());
    }
    let dir = if which == 0 { -1. } else { 1. };
    let center = if which == 1 { x + 0.75 } else { x - dir };
    g.polygon(
        &ink,
        [
            (center - dir * 4., y - 5.6),
            (center + dir * 5., y),
            (center - dir * 4., y + 5.6),
        ],
    );
    if which != 1 {
        g.round(&ink, r(x + dir * 6. - 1., y - 5.6, 2., 11.2), 0.6)?;
    }
    Some(())
}

pub(crate) fn meter(
    g: &Graphics,
    x: f32,
    y: f32,
    levels: [f32; 3],
    tint: u32,
    maximum: f32,
) -> Option<()> {
    let brush = Brush::solid(tint)?;
    g.bars(
        &brush,
        levels.into_iter().enumerate().map(|(i, level)| {
            let h = (3. + level * (maximum - 3.)).clamp(3., maximum);
            r(x + i as f32 * 3.55, y - h * 0.5, 2.05, h)
        }),
    )
}

impl Player<'_> {
    fn live_meter(
        &self,
        x: f32,
        y: f32,
        ink: u32,
        height: f32,
        source: Option<(usize, f32)>,
        list: bool,
    ) -> Option<()> {
        let d = self.d;
        let clip = (list && d.overflow != 0)
            .then(|| r(0., d.top as f32, self.w - 9., (d.bottom - d.top) as f32));
        let bars = LiveMeter {
            x,
            y,
            ink,
            height,
            source: source.map(|v| v.0),
            clip,
        };
        if let Some(meters) = self.meters {
            meters.borrow_mut().push(bars);
            Some(())
        } else {
            bars.draw(&self.g, d.levels, source.map(|v| v.1), self.opacity)
        }
    }
    fn color(&self, argb: u32) -> u32 {
        reveal(argb, self.opacity)
    }
    fn icon(&self, index: i32, rect: R) -> Option<()> {
        (self.d.icon)(self.d.context, index, &rect, self.opacity).then_some(())
    }

    fn header(&self) -> Option<()> {
        let (g, d, w) = (&self.g, self.d, self.w);
        let c = |ink| self.color(ink);
        let top = d.bottom as f32 + 6.;
        let cover = if d.compact {
            44.
        } else if w < 352. {
            60.
        } else {
            84.
        };
        if d.media {
            self.icon(
                -1,
                r(18., top + if d.compact { 5. } else { 8. }, cover, cover),
            )?;
        } else {
            self.icon(-2, r(14., top + 10., 34., 34.))?;
        }
        let x = if d.media { 18. + cover + 14. } else { 58. };
        let end = if d.lyrics.w > 0. {
            d.lyrics.x - 6.
        } else {
            w - if !d.media {
                52.
            } else if d.queue_toggle.w > 0. {
                92.
            } else {
                54.
            }
        };
        let width = (end - x).max(1.);
        let size = if !d.media {
            14.
        } else if d.compact {
            16.
        } else {
            18.5
        };
        let h = if d.compact {
            24.
        } else if d.media {
            32.
        } else {
            23.
        };
        g.strong(
            d.title,
            size,
            r(x, top + if d.media { 2. } else { 5. }, width, h),
            c(0xfff7fafd),
            NEAR,
        );
        let sub = if d.compact {
            27.
        } else if d.media {
            31.
        } else {
            28.
        };
        g.text(
            d.subtitle,
            if d.media { 12. } else { 11. },
            r(x, top + sub, width, 18.),
            c(0xffb4bdc7),
            NEAR,
        );
        if d.media {
            if d.lyrics.w > 0. {
                let hot = d.focus || d.lyrics_hot;
                let b = d.lyrics;
                let chip = r(b.x, b.y + 2., b.w, b.h - 4.);
                let tint = if d.lyrics_on {
                    argb(if hot { 62 } else { 39 }, 94, 247, 205)
                } else {
                    argb(if hot { 32 } else { 14 }, 255, 255, 255)
                };
                g.round(&Brush::solid(c(tint))?, chip, 9.)?;
                g.strong(
                    "歌词",
                    13.,
                    chip,
                    c(if d.lyrics_on { 0xff89fcda } else { 0xffdee2ed }),
                    CENTER,
                );
                if d.focus {
                    g.outline(&Stroke::pen(c(0xdc95f5e1), 1.35)?, chip, 9.)?;
                }
            }
            let y = d.action_y;
            for (fold, hot, b) in [
                (true, d.fold_hot, d.fold),
                (false, d.queue_hot, d.queue_toggle),
            ] {
                if b.w <= 0. {
                    continue;
                }
                let x = b.mid().0;
                let active = !fold && d.queue_open;
                if hot || active {
                    g.round(&Brush::solid(c(0x1cffffff))?, b, 9.)?;
                }
                let ink = c(if active { 0xff80f3d5 } else { 0xffced3e0 });
                let pen = Stroke::pen(ink, 1.5)?.soft_caps().joins();
                if fold {
                    g.lines(&pen, [(x - 5., y - 2.), (x, y + 3.), (x + 5., y - 2.)]);
                } else {
                    let dot = Brush::solid(ink)?;
                    for offset in [-5., 0., 5.] {
                        g.disk(&dot, r(x - 7., y + offset - 1., 2., 2.));
                        g.line(&pen, x - 2., y + offset, x + 6., y + offset);
                    }
                }
            }
            for (i, x) in d.centers.iter().copied().enumerate() {
                if x < 0. {
                    continue;
                }
                let y = d.transport_y;
                let hot = d.available && d.hot[i];
                let ink = if i == 1 {
                    let tint = if !d.available {
                        0xff222228
                    } else if hot {
                        0xffffffff
                    } else {
                        0xffeef0f4
                    };
                    g.disk(&Brush::solid(c(tint))?, r(x - 17.5, y - 17.5, 35., 35.));
                    if d.available {
                        0xff0a0a0c
                    } else {
                        0xff66666e
                    }
                } else {
                    if hot {
                        g.disk(&Brush::solid(c(0x1cffffff))?, r(x - 14., y - 14., 28., 28.));
                    }
                    if !d.available {
                        0xff5c5e66
                    } else if hot {
                        0xffffffff
                    } else {
                        0xffe0e2e8
                    }
                };
                transport(g, i, d.playing, x, y, c(ink))?;
            }
            if d.mode_label.len > 0 {
                if d.mode_control {
                    let color = argb(if d.mode_hot { 43 } else { 21 }, 130, 240, 213);
                    g.pill(&Brush::solid(c(color))?, d.mode)?;
                }
                g.text(
                    d.mode_label,
                    12.,
                    d.mode,
                    c(if d.mode_control {
                        0xffa3edda
                    } else {
                        0xffdae1e9
                    }),
                    if d.mode_control { CENTER } else { FAR },
                );
            }
            self.timeline()?;
        } else if d.playing && !d.muted {
            self.live_meter(w - 32., top + 27., 0xff66ecc4, 15., None, false)?;
        }
        if d.show_volume {
            self.volume()?;
        }
        Some(())
    }

    fn timeline(&self) -> Option<()> {
        let (g, d, w) = (&self.g, self.d, self.w);
        let a = (self.opacity * 255.) as u8;
        let y = d.timeline_y;
        if d.duration < 1 {
            if d.netease {
                g.pill(
                    &Brush::solid(argb((a as f32 * 0.21) as u8, 174, 208, 205))?,
                    r(56., y - 1., w - 112., 2.),
                )?;
            }
            return Some(());
        }
        let track = d.track;
        let ratio = if d.scrub >= 0. {
            d.scrub
        } else {
            (d.elapsed as f32 / d.duration as f32).clamp(0., 1.)
        };
        let inset = if d.compact { 48. } else { 17. };
        let label = track.x - inset - 7.;
        let ink = argb(a, 196, 203, 214);
        let elapsed = if d.scrub >= 0. {
            (d.scrub * d.duration as f32).round() as i32
        } else {
            d.elapsed
        };
        g.digits(clock(elapsed), 11., r(inset, y - 9., label, 18.), ink, NEAR);
        g.digits(
            clock(d.duration),
            11.,
            r(w - inset - label, y - 9., label, 18.),
            ink,
            FAR,
        );
        let mut ticks = [Tick::default(); 88];
        let count = timeline(&mut ticks, track.x, track.w, self.scale) as usize;
        let played = Brush::solid(argb(a, 120, 237, 207))?;
        let progress = ratio * count as f32;
        let ahead = Brush::solid(argb((a as f32 * 0.27) as u8, 255, 255, 255))?;
        // Full bars have only two paints. Blend just the travelling edge.
        let progress = progress.clamp(0., count as f32);
        let boundary = progress.floor() as usize;
        let area = |tick: &Tick| r(tick.left, y - tick.height * 0.5, tick.width, tick.height);
        g.bars(&played, ticks[..boundary].iter().map(area))?;
        let amount = progress.fract();
        if amount > 0. && boundary < count && ticks[boundary].width > 0. {
            let partial = Brush::solid(argb(
                (a as f32 * (0.27 + amount * 0.73)).round() as u8,
                (255. - 135. * amount) as u8,
                (255. - 18. * amount) as u8,
                (255. - 48. * amount) as u8,
            ))?;
            g.pill(&partial, area(&ticks[boundary]))?;
        }
        let unplayed = (progress.ceil() as usize).min(count);
        g.bars(&ahead, ticks[unplayed..count].iter().map(area))?;
        if d.scrub >= 0. {
            g.disk(
                &Brush::solid(ink)?,
                r(track.x + track.w * ratio - 4., y - 4., 8., 8.),
            );
        }
        Some(())
    }
    fn volume(&self) -> Option<()> {
        let (g, d) = (&self.g, self.d);
        let c = |ink| self.color(ink);
        let y = d.volume_y + 13.;
        if d.mute_hot {
            g.disk(&Brush::solid(c(0x18ffffff))?, r(11., y - 12., 24., 24.));
        }
        g.speaker(
            23.,
            y,
            d.muted,
            d.volume,
            c(if d.muted { 0xff9498a2 } else { 0xffe8ebf2 }),
            0.88,
        )?;
        let x = 42.;
        let width = (d.volume_right - x).max(40.);
        let hot = d.slider_hot;
        let volume = d.volume.clamp(0., 1.);
        let h = if hot { 5.2 } else { 4.2 };
        g.pill(&Brush::solid(c(0x24ffffff))?, r(x, y - h * 0.5, width, h))?;
        if volume > 0.005 {
            let fill = if d.muted {
                0xff868a94
            } else if hot {
                0xff3ee0a2
            } else {
                0xff95eecb
            };
            g.pill(
                &Brush::solid(c(fill))?,
                r(x, y - h * 0.5, (width * volume).max(h), h),
            )?;
        }
        let cx = x + width * volume;
        let radius = if hot { 5.6 } else { 4.2 };
        if hot && !d.muted {
            g.disk(
                &Brush::solid(c(0x363ee0a2))?,
                r(
                    cx - radius - 2.2,
                    y - radius - 2.2,
                    (radius + 2.2) * 2.,
                    (radius + 2.2) * 2.,
                ),
            );
        }
        g.disk(
            &Brush::solid(c(0xffffffff))?,
            r(cx - radius, y - radius, radius * 2., radius * 2.),
        );
        g.digits(
            format!("{}%", (d.volume * 100.).round() as i32),
            11.,
            r(d.volume_right + 4., d.volume_y, 36., 26.),
            c(0xffc6cad4),
            FAR,
        );
        Some(())
    }

    fn mixer(&self, sources: &[Source]) -> Option<()> {
        let (g, d, w) = (&self.g, self.d, self.w);
        let c = |ink| self.color(ink);
        let top = (d.start + d.queue_h) as f32;
        g.strong(
            "其他音源",
            12.,
            r(16., top + 4., w - 102., 24.),
            c(0xffc1c8d3),
            NEAR,
        );
        if d.solo_button {
            let button = r(w - 80., top + 3., 68., 26.);
            let bg = if d.solo {
                argb(if d.solo_hot { 56 } else { 36 }, 62, 224, 162)
            } else {
                argb(if d.solo_hot { 44 } else { 22 }, 255, 255, 255)
            };
            g.pill(&Brush::solid(c(bg))?, button)?;
            g.text(
                if d.solo {
                    "恢复其他"
                } else {
                    "只听当前"
                },
                12.,
                button,
                c(if d.solo { 0xff81eec4 } else { 0xffe8ebf2 }),
                CENTER,
            );
        }
        for (i, src) in sources.iter().enumerate() {
            let slot = top + 32. + i as f32 * d.pitch;
            let y = slot + (d.pitch - 42.) * 0.5;
            if src.row_hot {
                g.round(
                    &Brush::solid(c(0x12ffffff))?,
                    r(8., slot + 2., w - 16., d.pitch - 4.),
                    9.,
                )?;
            }
            self.icon(src.index, r(17., y + 12., 18., 18.))?;
            let mid = y + 21.;
            if src.has_volume {
                if src.play {
                    if src.mute_hot {
                        g.disk(
                            &Brush::solid(c(0x1affffff))?,
                            r(src.mute_x, y + 11., 20., 20.),
                        );
                    }
                    g.speaker(
                        src.mute_x + 10.,
                        mid,
                        src.muted,
                        src.volume,
                        c(if src.muted { 0xff868a94 } else { 0xffd2d6e0 }),
                        0.72,
                    )?;
                }
                let hot = src.slider_hot;
                let v = src.volume.clamp(0., 1.);
                let h = if hot { 4.4 } else { 3.4 };
                g.pill(
                    &Brush::solid(c(0x22ffffff))?,
                    r(src.slider_x, mid - h * 0.5, src.slider_w, h),
                )?;
                if v > 0.005 {
                    let fill = if src.muted {
                        0xff868a94
                    } else if hot {
                        0xff3ee0a2
                    } else {
                        0xffd6dae2
                    };
                    g.pill(
                        &Brush::solid(c(fill))?,
                        r(src.slider_x, mid - h * 0.5, (src.slider_w * v).max(h), h),
                    )?;
                }
                if hot {
                    g.disk(
                        &Brush::solid(c(0xffffffff))?,
                        r(src.slider_x + src.slider_w * v - 4.2, mid - 4.2, 8.4, 8.4),
                    );
                }
            }
            if src.action {
                let x = src.action_x + 13.;
                g.disk(
                    &Brush::solid(c(if src.action_hot {
                        0x2affffff
                    } else {
                        0x16ffffff
                    }))?,
                    r(x - 12., mid - 12., 24., 24.),
                );
                if src.play {
                    transport(g, 1, src.playing, x, mid, c(0xfff4f6fa))?;
                } else {
                    g.speaker(
                        x,
                        mid,
                        src.muted,
                        src.volume,
                        c(if src.muted { 0xff9498a2 } else { 0xfff4f6fa }),
                        0.78,
                    )?;
                }
            }
            g.text(
                src.title,
                12.5,
                r(41., y + 5., (src.text_end - 41.).max(28.), 17.),
                c(0xffe5e8ee),
                NEAR,
            );
            let mut x = 41.;
            if src.audible {
                self.live_meter(x, y + 29., 0xff5cdfaf, 8.5, Some((i, src.peak)), true)?;
                x += 13.;
            }
            g.text(
                src.subtitle,
                11.,
                r(x, y + 22., (src.text_end - x).max(10.), 14.),
                c(0xffb4bdc9),
                NEAR,
            );
        }
        Some(())
    }

    fn queue(&self, tracks: &[Track]) -> Option<()> {
        let (g, d, w) = (&self.g, self.d, self.w);
        let c = |ink| self.color(ink);
        let y = d.start as f32;
        if d.mixer {
            let bottom = y + d.queue_h as f32;
            g.line(
                &Stroke::pen(c(0x16ffffff), 0.8)?,
                12.,
                bottom,
                w - 12.,
                bottom,
            );
        }
        g.strong(
            if d.requested {
                "正在切歌"
            } else {
                "播放队列"
            },
            13.,
            r(19., y + 4., w - 38., 24.),
            c(0xffe3e8f2),
            NEAR,
        );
        if let Some((position, count)) = self.queue_position.filter(|_| w >= 274.) {
            g.text(
                format!("正在播放  {position} / {count}"),
                11.5,
                r(104., y + 4., w - 128., 24.),
                c(0xffb4bdc7),
                FAR,
            );
        }
        for (i, t) in tracks.iter().enumerate() {
            let top = y + 32. + i as f32 * 34.;
            if t.hot || t.pending {
                g.round(
                    &Brush::solid(c(if t.pending { 0x163ee0a2 } else { 0x12ffffff }))?,
                    r(8., top + 2., w - 16., 30.),
                    8.,
                )?;
            }
            if t.pending {
                self.live_meter(15., top + 17., 0xff3ee0a2, 11., None, true)?;
            } else if t.hot {
                transport(g, 1, false, 21., top + 17., c(0xffe8eaf0))?;
            } else {
                g.digits(
                    t.number.to_string(),
                    11.,
                    r(10., top, 32., 34.),
                    c(0xff9ba1af),
                    CENTER,
                );
            }
            let artist = if t.artist.len == 0 {
                0.
            } else {
                (w * 0.32).min(150.)
            };
            g.text(
                t.title,
                13.,
                r(48., top, w - 70. - artist, 34.),
                c(if t.pending { 0xff8fefd6 } else { 0xffe9ecf3 }),
                NEAR,
            );
            if artist > 0. {
                g.text(
                    t.artist,
                    11.5,
                    r(w - artist - 18., top, artist - 6., 34.),
                    c(0xffabb2c0),
                    FAR,
                );
            }
        }
        Some(())
    }

    fn draw(&self, sources: &[Source], tracks: &[Track]) -> Option<()> {
        let (g, d, w) = (&self.g, self.d, self.w);
        let c = |ink| self.color(ink);
        self.header()?;
        let rows = |_: &Graphics| {
            if d.mixer {
                self.mixer(sources)?;
            }
            if d.queue {
                self.queue(tracks)?;
            }
            Some(())
        };
        let top = d.top as f32;
        let bottom = d.bottom as f32;
        if d.overflow != 0 {
            g.clipped(r(0., top, w - 9., bottom - top), rows)?;
            if d.from_bottom < d.overflow as f32 && d.start + d.queue_h != d.top {
                let fade =
                    Brush::gradient((0., top), (0., top + 14.), c(0xfc14151b), c(0x0014151b))?;
                g.fill(&fade, r(0., top, w - 9., 14.));
            }
            if d.from_bottom > 0. {
                let fade = Brush::gradient(
                    (0., bottom - 18.),
                    (0., bottom),
                    c(0x000e0e12),
                    c(0xfc0e0e12),
                )?;
                g.fill(&fade, r(0., bottom - 18., w - 9., 18.));
            }
            let thumb = argb(if d.thumb { 195 } else { 112 }, 213, 220, 229);
            g.round(
                &Brush::solid(c(thumb))?,
                r(w - 6., d.thumb_y, 3., d.thumb_h),
                1.5,
            )?;
        } else {
            rows(g)?;
        }
        if d.mixer || d.queue {
            g.line(
                &Stroke::pen(c(0x16ffffff), 0.8)?,
                12.,
                bottom,
                w - 12.,
                bottom,
            );
        }
        if d.notice.len > 0 {
            let bar = r(12., 6., w - 24., 22.);
            g.pill(&Brush::solid(c(0xf61a1b22))?, bar)?;
            g.pill_rim(
                &Stroke::pen(c(0x1effffff), 0.7)?,
                r(bar.x + 0.35, bar.y + 0.35, bar.w - 0.7, bar.h - 0.7),
            )?;
            g.text(d.notice, 12., bar, c(0xffe2e6ee), CENTER);
        }
        Some(())
    }
}

/// # Safety
/// The Win32 UI thread holds the GDI+ surface, all labels and rows, and the
/// synchronous icon callback's context alive until this paint returns.
#[no_mangle]
pub unsafe extern "C" fn mori_island_player(
    graphics: *mut c_void,
    width: f32,
    scale: f32,
    opacity: f32,
    deck: &Deck,
) -> bool {
    let Some(g) = (unsafe { Graphics::borrowed(graphics, scale) }) else {
        return false;
    };
    let Some(sources) = (unsafe { rows(deck.sources, deck.num_sources) }) else {
        return false;
    };
    let Some(tracks) = (unsafe { rows(deck.tracks, deck.num_tracks) }) else {
        return false;
    };
    Player {
        d: deck,
        queue_position: None,
        meters: None,
        g,
        w: width,
        scale,
        opacity: opacity.clamp(0., 1.),
    }
    .draw(sources, tracks)
    .is_some()
}
unsafe fn rows<'a, T>(p: *const T, n: usize) -> Option<&'a [T]> {
    if n == 0 {
        return Some(&[]);
    }
    if p.is_null() || !p.is_aligned() || n > 4096 {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(p, n) })
}
