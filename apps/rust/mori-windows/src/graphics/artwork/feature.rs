//! Small Mori pictograms from the 40-unit design grid. Evaluate the
//! curved edges at the destination phase, before tint or compositing.
//! All of this happens only on a target-local bitmap cache miss.
type Ink = [f32; 3];

fn rgb(c: u32) -> Ink {
    [
        c as u8 as f32,
        (c >> 8) as u8 as f32,
        (c >> 16) as u8 as f32,
    ]
}
fn mix(a: Ink, b: Ink, t: f32) -> Ink {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn round(x: f32, y: f32, cx: f32, cy: f32, w: f32, h: f32, r: f32) -> f32 {
    let x = (x - cx).abs() - w * 0.5 + r;
    let y = (y - cy).abs() - h * 0.5 + r;
    (x.max(0.).powi(2) + y.max(0.).powi(2)).sqrt() + x.max(y).min(0.) - r
}
fn line(x: f32, y: f32, [ax, ay, bx, by]: [f32; 4]) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
    ((x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2)).sqrt()
}
fn plate(x: f32, y: f32) -> f32 {
    round(x, y, 20., 19.5, 38., 37., 10.)
}
fn bookmark(x: f32, y: f32) -> f32 {
    let notch = (y - 25.5 - (x - 20.).abs() * 0.6875) * 0.82404;
    round(x, y, 20., 20., 16., 25., 2.).max(notch).max(y - 31.)
}
fn paper(x: f32, y: f32) -> f32 {
    round(x, y, 20., 20., 18., 24., 3.)
}
fn back(x: f32, y: f32) -> f32 {
    // The tab rises on a quadratic. The right edge falls in by one
    // design unit between y=17 and y=28.
    let t = ((x - 17.) * 0.25).clamp(0., 1.);
    let top = (11. + 3. * t * t - y) / (1. + (1.5 * t).powi(2)).sqrt();
    let tab = round(x, y, 15., 16., 14., 10., 3.).max(top);
    let body = round(x, y, 20.5, 21., 25., 14., 3.).max((x - 33.) + (y - 17.) / 11.);
    body.min(tab)
}
fn front(x: f32, y: f32) -> f32 {
    round(x, y, 20.5, 23.5, 25., 13., 3.)
}
fn code(x: f32, y: f32) -> f32 {
    let u = (x - 20.).abs();
    let v = (y - 19.8).abs();
    line(u, v, [6.5, 5.8, 11.7, 0.]).min(line(x, y, [22.8, 12., 17.2, 28.])) - 1.4
}
fn link<const RIGHT: bool, const SHADOW: bool>(x: f32, y: f32) -> f32 {
    let (x, y) = (x - 20., y - 20.);
    let (u, v) = (0.7775727 * x - 0.628793 * y, 0.628793 * x + 0.7775727 * y);
    let cy = if SHADOW { 0.9 } else { 0. };
    let cx = if RIGHT { 5.5 } else { -5.5 };
    round(u, v, cx, cy, 15., 10., 5.).abs() - 1.5
}
fn bristle(x: f32, y: f32, [ax, ay, bx, by]: [f32; 4]) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len = dx.hypot(dy);
    let u = (x - ax) * dx + (y - ay) * dy;
    let v = (y - ay) * dx - (x - ax) * dy;
    // The broom bristles have flat ends, unlike the rounded handle.
    (v.abs() / len - 0.65).max((-u / len).max(u / len - len))
}
fn broom(x: f32, y: f32) -> f32 {
    // Three straight edges and the rounded lower edge of the brush.
    let u = (x - 8.).clamp(0., 13.);
    let t = (8. - (64. - 3. * u).sqrt()) / 3.;
    let floor = 27. + 14. * t - 10. * t * t;
    ((14. - x) * 0.759 + (20. - y) * 0.651)
        .max((19. - x) * 0.514 + (17. - y) * 0.857)
        .max((x - y - 2.) * std::f32::consts::FRAC_1_SQRT_2)
        .max((x - 26.) * 0.814 + (y - 24.) * 0.581)
        .max(y - floor)
}

// The phone frame in the full-size artwork is only 0.65 px at 1x.
// Use the same monitor / foot / phone silhouettes on the small grid,
// fitting opposing edges together before integrating each rounded corner.
#[derive(Clone, Copy)]
struct Frame {
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    radius: f32,
}
impl Frame {
    fn distance(self, x: f32, y: f32) -> f32 {
        round(x, y, self.cx, self.cy, self.w, self.h, self.radius)
    }
}
struct Devices {
    monitor: Frame,
    phone: Frame,
    stem: Frame,
    foot: Frame,
    stroke: f32,
}
impl Devices {
    fn new(side: u32, span: f32, dx: f32, dy: f32) -> Self {
        let scale = span / 40.;
        let half = side as f32 * 0.5;
        let fit = |v: f32, phase: f32| {
            let screen = half + phase + (v - 20.) * scale;
            v + (screen.round() - screen) * 0.9 / scale
        };
        let frame = |l: f32, t: f32, r: f32, b: f32, radius: f32| {
            let (l, t, r, b) = (fit(l, dx), fit(t, dy), fit(r, dx), fit(b, dy));
            Frame {
                cx: (l + r) * 0.5,
                cy: (t + b) * 0.5,
                w: r - l,
                h: b - t,
                radius,
            }
        };
        let monitor = frame(6.4, 8.9, 30., 26.9, 2.55);
        let phone = frame(23.5, 14., 34., 32.1, 2.5);
        let stroke = (1. / scale).max(1.65);
        let mut foot = frame(12., 29., 21.6, 31.8, 1.1);
        foot.h = stroke;
        foot.cy = fit(31.8, dy) - stroke * 0.5;
        let stem = Frame {
            cx: foot.cx,
            cy: (monitor.cy + monitor.h * 0.5 + foot.cy) * 0.5,
            w: 5.1,
            h: foot.cy - monitor.cy - monitor.h * 0.5 + stroke,
            radius: 0.45,
        };
        Self {
            monitor,
            phone,
            stem,
            foot,
            stroke,
        }
    }

    fn draw(&self, p: &mut Pixel) {
        let frame = mix(rgb(0xffffff), rgb(0xd9e8ff), (p.y - 8.) / 26.);
        p.paint(
            rgb(0xa4c3fa),
            p.coverage(|x, y| self.stem.distance(x, y), 0., 0.),
        );
        p.paint(frame, p.coverage(|x, y| self.foot.distance(x, y), 0., 0.));
        for (screen, top, base) in [
            (self.monitor, 0x37a0ff, 0x0665ef),
            (self.phone, 0x55bfff, 0x087afe),
        ] {
            let outline = |x, y| screen.distance(x, y);
            p.paint(rgb(0x1231a5), 0.57 * p.blur(outline, 0.8, 0.82));
            p.paint(frame, p.coverage(outline, 0., 0.));
            let shade = (p.y - screen.cy) / screen.h + 0.5;
            p.paint(
                mix(rgb(top), rgb(base), shade),
                p.coverage(outline, 0., -self.stroke),
            );
        }
    }
}

struct Pixel {
    x: f32,
    y: f32,
    scale: f32,
    out: [f32; 4],
}
type Path = fn(f32, f32) -> f32;
impl Pixel {
    fn paint(&mut self, color: Ink, alpha: f32) {
        if alpha <= 0. {
            return;
        }
        for (c, v) in self.out.iter_mut().zip(color.into_iter().chain([255.])) {
            *c += (v - *c) * alpha;
        }
    }
    fn coverage(&self, shape: impl Fn(f32, f32) -> f32, dy: f32, offset: f32) -> f32 {
        let (x, y) = (self.x, self.y - dy);
        let d = (shape(x, y) - offset) * self.scale;
        if d.abs() > 0.85 {
            return if d < 0. { 1. } else { 0. };
        }
        // Integrate a subpixel square. Linear coverage is exact for
        // horizontal and vertical strokes even at fractional DPI.
        let q = 0.25 / self.scale;
        let mut sum = 0.;
        for i in [-q, q] {
            for j in [-q, q] {
                sum += (0.5 - (shape(x + i, y + j) - offset) * 2. * self.scale).clamp(0., 1.);
            }
        }
        sum * 0.25
    }
    fn blur(&self, shape: impl Fn(f32, f32) -> f32, dy: f32, sigma: f32) -> f32 {
        let d = shape(self.x, self.y - dy) * self.scale;
        let width = (1. + 12. * (sigma * self.scale).powi(2)).sqrt();
        let t = (0.5 - d / width).clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
    fn base(&mut self, light: Ink, dark: Ink) {
        let (x, y) = (self.x - 1., self.y - 1.);
        self.paint(dark, 0.27 * self.blur(plate, 1., 0.65));
        self.paint(
            mix(light, dark, (38. * x + 37. * y) / 2813.),
            self.coverage(plate, 0., 0.),
        );
        let w = (self.coverage(plate, 0., -0.05) - self.coverage(plate, 0., -0.85)).max(0.);
        let t = (x / 19.).clamp(0., 2.);
        let a = if t < 1. {
            0.55 - 0.42 * t
        } else {
            0.13 - 0.03 * (t - 1.)
        };
        self.paint(mix(rgb(0xffffff), dark, t - 1.), w * a);
    }
    fn face(&mut self, shape: Path, dark: Ink, base: u32, x: f32, width: f32) {
        self.paint(dark, 0.81 * self.blur(shape, 1.15, 0.75));
        self.paint(
            mix(rgb(0xfffefb), rgb(base), (self.x - x) / width),
            self.coverage(shape, 0., 0.),
        );
    }
    fn stroke(&mut self, shape: Path, dark: Ink) {
        self.paint(dark, 0.83 * self.coverage(shape, 0.9, 0.));
        self.paint(rgb(0xfffff9), self.coverage(shape, 0., 0.));
    }
}

pub(super) fn draw(
    key: &str,
    side: u32,
    span: f32,
    dx: f32,
    dy: f32,
    quiet: bool,
) -> Option<Vec<u8>> {
    let (top, bottom) = match key {
        "command:mirror" if (16.0..=32.).contains(&span) => (0x647fff, 0x1239f7),
        "command:favorites" => (0xffb938, 0xe07b00),
        "feature:folder" => (0xffc547, 0xed8b04),
        "feature:clipboardText" => (0xffaa40, 0xeb7111),
        "feature:clipboardLink" => (0x36c9ec, 0x008dc1),
        "feature:clipboardCode" => (0x697bf4, 0x3d46c2),
        "feature:cleanup" => (0x29c8ad, 0x008875),
        _ => return None,
    };
    let scale = span / 40.;
    let mid = side as f32 * 0.5 - 0.5;
    let devices = (key == "command:mirror").then(|| Devices::new(side, span, dx, dy));
    let light = rgb(top);
    let dark = rgb(bottom);
    let mut result = Vec::with_capacity(side as usize * side as usize * 4);
    for j in 0..side {
        let y = (j as f32 - mid - dy) / scale + 20.;
        for i in 0..side {
            let x = (i as f32 - mid - dx) / scale + 20.;
            let mut p = Pixel {
                x,
                y,
                scale,
                out: [0.; 4],
            };
            p.base(light, dark);
            match key {
                "command:mirror" => devices.as_ref()?.draw(&mut p),
                "command:favorites" => p.face(bookmark, dark, 0xffe9b8, 12., 16.),
                "feature:folder" => {
                    p.face(back, dark, 0xffd88b, 8., 25.);
                    p.face(front, dark, 0xffedc2, 8., 25.);
                }
                "feature:clipboardText" => {
                    p.face(paper, dark, 0xffedcc, 11., 18.);
                    let a = p.coverage(
                        |x, y| {
                            let top = round(x, y, 20., 15.1, 10., 2.2, 1.1);
                            let middle = round(x, y, 20., 20.1, 10., 2.2, 1.1);
                            let end = round(x, y, 18., 25.1, 6., 2.2, 1.1);
                            top.min(middle).min(end)
                        },
                        0.,
                        0.,
                    );
                    p.paint(rgb(0xd97b2c), a);
                }
                "feature:clipboardLink" => {
                    // Each link has its own shadow in the rotated coordinate
                    // system. Drawing a folded contour erased the crossings.
                    p.paint(dark, 0.83 * p.coverage(link::<false, true>, 0., 0.));
                    p.paint(rgb(0xfffff9), p.coverage(link::<false, false>, 0., 0.));
                    p.paint(dark, 0.83 * p.coverage(link::<true, true>, 0., 0.));
                    p.paint(rgb(0xfffff9), p.coverage(link::<true, false>, 0., 0.));
                }
                "feature:clipboardCode" => p.stroke(code, dark),
                _ => {
                    p.face(broom, dark, 0xcaeee4, 8., 18.);
                    p.stroke(|x, y| line(x, y, [22., 19., 30., 11.]) - 2., dark);
                    p.paint(
                        rgb(0x87cabe),
                        p.coverage(
                            |x, y| {
                                bristle(x, y, [16., 22., 12., 27.]).min(bristle(
                                    x,
                                    y,
                                    [20., 25., 17., 30.],
                                ))
                            },
                            0.,
                            0.,
                        ),
                    );
                }
            }
            result.extend(p.out.map(|c| c.round() as u8));
        }
    }
    if quiet {
        super::super::icon_scale::quiet(&mut result);
    }
    Some(result)
}
