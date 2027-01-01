use super::super::{
    native::{Board, Image, Text, Typography},
    surface::mori_selection_eyes_v1,
};
use super::Target;
use windows_sys::Win32::Foundation::HWND;

pub(super) struct Scene {
    content: Content,
    pub dpi: f64,
}
enum Content {
    Eyes(Image),
    Consent(Box<Consent>),
}

// A separate, non-activating confirmation is only used after a translate
// click if copying the source would destroy an unrecoverable clipboard.
struct Consent {
    board: Board,
    warning: Text,
    cancel: Text,
    allow: Text,
}
impl Consent {
    const WIDTH: f32 = 254.;
    const HEIGHT: f32 = 80.;
    const CANCEL: [f32; 4] = [37., 39., 62., 31.];
    const ALLOW: [f32; 4] = [106., 39., 136., 31.];
    fn new(dpi: f32) -> Option<Self> {
        let face = Typography::new(13., 400)?;
        let label = |s: &str| face.line(&s.encode_utf16().collect::<Vec<_>>());
        Some(Self {
            board: Board::new(
                (Self::WIDTH * dpi).ceil() as i32,
                (Self::HEIGHT * dpi).ceil() as i32,
                dpi,
            )?,
            warning: label("当前剪贴板内容无法还原")?,
            cancel: label("取消")?,
            allow: label("替换剪贴板并翻译")?,
        })
    }
    fn hit(x: f32, y: f32) -> Target {
        for (bounds, target) in [
            (Self::CANCEL, Target::Cancel),
            (Self::ALLOW, Target::Confirm),
        ] {
            let [left, top, w, h] = bounds;
            if (left..left + w).contains(&x) && (top..top + h).contains(&y) {
                return target;
            }
        }
        Target::None
    }
    fn render(&self, hover: Target) -> bool {
        let c = &self.board;
        c.begin();
        c.round(0., 0., Self::WIDTH, Self::HEIGHT, 13., 0x181a22, 1., false);
        c.round(
            0.5,
            0.5,
            Self::WIDTH - 1.,
            Self::HEIGHT - 1.,
            12.5,
            0xffffff,
            0.15,
            true,
        );
        c.text(
            &self.warning,
            16.,
            20. - self.warning.height * 0.5,
            0xf1f4fb,
        );
        for (target, bounds, text, ink) in [
            (Target::Cancel, Self::CANCEL, &self.cancel, 0xc2c9d7),
            (Target::Confirm, Self::ALLOW, &self.allow, 0x93f1da),
        ] {
            let [x, y, w, h] = bounds;
            if hover == target || target == Target::Confirm {
                c.round(
                    x,
                    y,
                    w,
                    h,
                    8.,
                    ink,
                    if hover == target { 0.18 } else { 0.09 },
                    false,
                );
            }
            c.text(
                text,
                x + (w - text.width) * 0.5,
                y + (h - text.height) * 0.5,
                ink,
            );
        }
        c.end()
    }
}
impl Scene {
    pub fn new(dpi: f64, confirmation: bool) -> Option<Self> {
        let content = if confirmation {
            Content::Consent(Box::new(Consent::new(dpi as f32)?))
        } else {
            let side = (52. * dpi).ceil() as i32;
            Content::Eyes(Image::new(side, side)?)
        };
        Some(Self { content, dpi })
    }
    pub fn size(&self) -> (f64, f64) {
        match self.content {
            Content::Eyes(_) => (52., 52.),
            Content::Consent(_) => (Consent::WIDTH as f64, Consent::HEIGHT as f64),
        }
    }
    pub fn hit(&self, x: f32, y: f32, zoom: f32) -> Target {
        match self.content {
            Content::Eyes(_)
                if rounded(x - 26., y - 26., 17. * zoom, 17. * zoom, 11. * zoom) <= 0. =>
            {
                Target::Eyes
            }
            Content::Eyes(_) => Target::None,
            Content::Consent(_) => Consent::hit(x, y),
        }
    }
    pub fn render(&mut self, hover: Target, zoom: f32, opacity: f32) -> bool {
        match &mut self.content {
            Content::Eyes(img) => {
                img.pixels().fill(0);
                paint_eyes(
                    img,
                    26.,
                    26.,
                    self.dpi as f32,
                    hover == Target::Eyes,
                    zoom,
                    opacity,
                );
                true
            }
            Content::Consent(dialog) => dialog.render(hover),
        }
    }
    pub fn image(&self) -> &Image {
        match &self.content {
            Content::Eyes(image) => image,
            Content::Consent(dialog) => &dialog.board.image,
        }
    }
    pub fn present(&self, hwnd: HWND, x: f64, y: f64, alpha: u8) -> bool {
        self.image().present(
            hwnd,
            (x * self.dpi).round() as i32,
            (y * self.dpi).round() as i32,
            alpha,
        )
    }
}

#[inline]
fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let dx = x.abs() - w + r;
    let dy = y.abs() - h + r;
    let ax = dx.max(0.0);
    let ay = dy.max(0.0);
    dx.max(dy).min(0.0) + (ax * ax + ay * ay).sqrt() - r
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn curve(x: f32, y: f32, start: f32, baseline: f32, span: f32, control: f32) -> f32 {
    let (mut ax, mut ay) = (start, baseline);
    let mut min = f32::MAX;
    for i in 1..=10 {
        let t = i as f32 * 0.1;
        let bx = start + span * t;
        let by = baseline + 2.0 * t * (1.0 - t) * (control - baseline);
        let (dx, dy) = (bx - ax, by - ay);
        let p = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let (sx, sy) = (x - ax - dx * p, y - ay - dy * p);
        min = min.min(sx * sx + sy * sy);
        (ax, ay) = (bx, by);
    }
    min.sqrt()
}

fn shadow(distance: f32) -> f32 {
    // Gaussian edge coverage at radius 12, sampled in device-independent
    // pixels. This avoids creating a second bitmap to blur on every frame.
    const LEVELS: [f32; 13] = [
        66.0, 53.0, 41.0, 30.0, 21.0, 14.0, 9.0, 6.0, 3.0, 2.0, 1.0, 0.0, 0.0,
    ];
    let d = distance.abs().min(11.0);
    let i = d as usize;
    let shade = lerp(LEVELS[i], LEVELS[i + 1], d - i as f32);
    if distance > 0.0 {
        shade
    } else {
        132.0 - shade
    }
}

fn paint_eyes(
    image: &mut Image,
    center: f32,
    cy: f32,
    dpi: f32,
    smile: bool,
    scale: f32,
    opacity: f32,
) {
    let frame = mori_selection_eyes_v1(0, 0, if smile { 1 } else { 0 }, 1);
    let factor = scale * dpi;
    let w = image.w as usize;
    let begin = (((center - 27.0) * dpi).floor().max(0.0) as usize).min(w);
    let end = (((center + 27.0) * dpi).ceil() as usize).min(w);
    let aa = |d: f32| (0.5 - d * factor).clamp(0.0, 1.0);
    for (row, scan) in image.pixels().chunks_exact_mut(w).enumerate() {
        let y = (row as f32 + 0.5 - cy * dpi) / factor;
        if y.abs() > 30. {
            for pixel in &mut scan[begin..end] {
                if *pixel == 0x01000000 {
                    *pixel = 0;
                }
            }
            continue;
        }
        let body = ((y + 15.0) / 30.0).clamp(0.0, 1.0);
        let rim = ((y + 16.0) / 32.0).clamp(0.0, 1.0);
        let rim_alpha = if smile {
            lerp(112.0, 56.0, rim)
        } else {
            lerp(62.0, 20.0, rim)
        };
        let rim_rgb = if smile {
            [
                lerp(255.0, 168.0, rim),
                lerp(255.0, 224.0, rim),
                lerp(255.0, 82.0, rim),
            ]
        } else {
            [255.0; 3]
        };
        let fill = [
            lerp(42.0, 24.0, body),
            lerp(32.0, 18.0, body),
            lerp(30.0, 17.0, body),
        ];
        for (i, pixel) in scan[begin..end].iter_mut().enumerate() {
            let x = ((i + begin) as f32 + 0.5 - center * dpi) / factor;
            let dst = pixel.to_le_bytes();
            if dst[3] == 255 {
                continue;
            }
            let outside = aa(rounded(x, y, 17.0, 17.0, 11.5));
            let ring = aa(rounded(x, y, 16.0, 16.0, 10.5));
            let inside = aa(rounded(x, y, 15.0, 15.0, 9.5));
            let halo = (outside - ring).max(0.0) * 112.0 / 255.0;
            let edge = (ring - inside).max(0.0) * rim_alpha / 255.0;
            let blur = if inside >= 1.0 {
                0.0
            } else {
                shadow(rounded(x, y - 3.0, 15.5, 15.5, 10.0)) / 255.0
            };
            let base = halo + (1.0 - halo) * blur;
            let alpha = inside + edge + (1.0 - inside - edge) * base;
            let mut ink = 0.0;
            if x.abs() < 11.0 && y.abs() < 7.0 {
                let sx = x + frame.width as f32 / 2.0;
                let sy = y + frame.height as f32 / 2.0;
                let left = if x < 0.0 { frame.left } else { frame.right } as f32;
                let span = frame.span as f32;
                let extent = frame.extent as f32;
                let baseline = frame.y as f32;
                ink = if smile {
                    aa(curve(sx, sy, left, baseline, span, extent) - frame.stroke as f32 / 2.0)
                } else {
                    aa(rounded(
                        sx - left - span / 2.0,
                        sy - baseline - extent / 2.0,
                        span / 2.0,
                        extent / 2.0,
                        frame.radius as f32,
                    ))
                };
            }
            // The 1/255 hit surface sits behind the eyes, not over them.
            let opacity = if dst == [0, 0, 0, 1] {
                opacity
            } else {
                opacity * (1.0 - dst[3] as f32 / 255.0)
            };
            let mut out = dst;
            for c in 0..3 {
                let color = lerp(inside * fill[c] + edge * rim_rgb[c], 255.0, ink);
                out[c] = (color * opacity + dst[c] as f32).round() as u8;
            }
            out[3] = if dst == [0, 0, 0, 1] {
                (254.0 * alpha * opacity + 1.0).round() as u8
            } else {
                (255.0 * alpha * opacity + dst[3] as f32).round() as u8
            };
            *pixel = u32::from_le_bytes(out);
        }
    }
}
