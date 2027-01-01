//! Desktop shell in device-independent pixels. Layout and vector artwork
//! are independent of the windowing toolkit. The compositor replays a fixed
//! number of commands and keeps the original text, icon and focus layers.
pub(super) mod disk;
use crate::chrome::{BUTTON, HEIGHT};

const METRICS: usize = 16;
pub(super) const INPUT: usize = 32;
pub(super) const STEP: usize = 16;
const MAX_COMMANDS: usize = 4;
pub(super) const BUFFER: usize = INPUT + STEP * MAX_COMMANDS;

pub(super) fn metrics(b: &mut [f64]) -> bool {
    if b.len() != METRICS || !b[..3].iter().all(|v| v.is_finite() && *v >= 0.) {
        return false;
    }
    let (width, height, scale) = (b[0], b[1], b[2].max(1.));
    let gutter = (width / 46.).clamp(12., 24.);
    let pad = (width / 46.).clamp(14., 30.);
    let rail_pad = (pad * 0.72).clamp(12., 21.);
    let short = height / scale < 390.;
    let (top, bottom) = if short { (2., 8.) } else { (8., 18.) };
    let inner = (width - 2. * gutter).max(0.);
    let rail = (inner * 0.244).clamp(248. * scale.min(1.4), 308. * scale);
    let body = (inner - 2. * pad).max(0.);
    let split = (inner - rail - 2. * pad).max(0.);
    // The content can scale without scaling every button and gutter.
    let text_factor = 1. + (scale - 1.) * 0.25;
    b.copy_from_slice(&[
        gutter,
        pad,
        rail_pad,
        rail,
        inner,
        (height - top - bottom).max(0.),
        top,
        bottom,
        body,
        split,
        text_factor,
        if short { 1. } else { 0. },
        if width < 760. { 13. } else { 16. },
        0.75,
        16.,
        14.,
    ]);
    true
}

#[derive(Clone, Copy)]
struct Color([f64; 4]);
const WHITE: Color = Color([1.; 4]);
const BLACK: Color = Color([0., 0., 0., 1.]);
impl Color {
    fn mix(self, to: Self, t: f64) -> Self {
        Self(std::array::from_fn(|i| {
            self.0[i] + (to.0[i] - self.0[i]) * t
        }))
    }
    fn alpha(mut self, a: f64) -> Self {
        self.0[3] = a;
        self
    }
    fn gray(r: u8, g: u8, b: u8) -> Self {
        Self([r as f64 / 255., g as f64 / 255., b as f64 / 255., 1.])
    }
}

struct Palette {
    canvas: Color,
    ink: Color,
    line: Color,
    soft: Color,
    surface: Color,
    accent: Color,
    shadow: Color,
}
impl Palette {
    fn read(b: &[f64]) -> Self {
        let color = |slot: usize| {
            let i = 4 + slot * 4;
            Color([b[i], b[i + 1], b[i + 2], b[i + 3]])
        };
        Self {
            canvas: color(0),
            ink: color(1),
            line: color(2),
            soft: color(3),
            surface: color(4),
            accent: color(5),
            shadow: color(6),
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy)]
enum Op {
    Fill = 1,
    Gradient,
    Rim,
    Line,
    Outline,
    Polyline,
}
struct Scene<'a> {
    out: &'a mut [f64],
    used: usize,
    w: f64,
    h: f64,
}
impl Scene<'_> {
    fn push(&mut self, op: Op, xy: [f64; 4], r: f64, amount: f64, a: Color, b: Color) {
        let at = INPUT + self.used * STEP;
        let cmd = &mut self.out[at..at + STEP];
        self.used += 1;
        cmd[0] = op as u8 as f64;
        cmd[1..5].copy_from_slice(&xy);
        cmd[5] = r;
        cmd[6] = amount;
        cmd[7..11].copy_from_slice(&a.0);
        cmd[11..15].copy_from_slice(&b.0);
    }
    fn full(&self) -> [f64; 4] {
        [0., 0., self.w, self.h]
    }
    fn fill(&mut self, r: f64, c: Color) {
        self.push(Op::Fill, self.full(), r, 0., c, c)
    }
    fn gradient(&mut self, r: f64, top: Color, bottom: Color, stop: f64) {
        self.push(Op::Gradient, self.full(), r, stop, top, bottom);
    }
    fn shadow(&mut self, r: f64, dy: f64, blur: f64, c: Color) {
        self.push(Op::Fill, [0., dy, self.w, self.h + dy], r, blur, c, c);
    }
    fn rim(&mut self, r: f64, width: f64, c: Color) {
        self.push(Op::Rim, self.full(), r, width, c, c);
    }
    fn line(&mut self, xy: [f64; 4], c: Color) {
        self.push(Op::Line, xy, 0., 1., c, c);
    }
    fn glyph(&mut self, kind: u32, ink: Color) {
        match kind {
            6 => self.line([1., 6., 11., 6.], ink),
            7 => self.push(Op::Outline, [1.5, 1.5, 10.5, 10.5], 0., 1., ink, ink),
            8 => {
                self.push(Op::Outline, [1.5, 4.5, 7.5, 10.5], 0., 1., ink, ink);
                let at = INPUT + self.used * STEP;
                self.used += 1;
                let cmd = &mut self.out[at..at + STEP];
                cmd[0] = Op::Polyline as u8 as f64;
                cmd[1..11].copy_from_slice(&[4.5, 3., 4.5, 1.5, 10.5, 1.5, 10.5, 7.5, 9., 7.5]);
                cmd[11..15].copy_from_slice(&ink.0);
                cmd[15] = 1.;
            }
            9 => {
                self.line([1.5, 1.5, 10.5, 10.5], ink);
                self.line([10.5, 1.5, 1.5, 10.5], ink);
            }
            _ => {}
        }
    }
}

pub(super) const CANVAS_STOP: f64 = 0.28;
pub(super) fn draw(kind: u32, flags: u32, data: &mut [f64]) -> i32 {
    if data.len() != BUFFER || flags > 3 || !data[..INPUT].iter().all(|v| v.is_finite()) {
        return 0;
    }
    let (w, h, r) = (data[0], data[1], data[2]);
    if w <= 0. || h <= 0. || r < 0. {
        return 0;
    }
    let dark = flags & 1 != 0;
    let rtl = flags & 2 != 0;
    let p = Palette::read(data);
    let shadow = if dark { BLACK } else { p.shadow };
    let mut scene = Scene {
        out: data,
        w,
        h,
        used: 0,
    };
    match kind {
        1 => scene.gradient(
            0.,
            p.canvas.mix(p.accent, if dark { 0.015 } else { 0.026 }),
            p.canvas,
            CANVAS_STOP,
        ),
        2 => {
            if dark {
                scene.shadow(24., 2., 8., BLACK.alpha(0.34));
                scene.fill(24., Color::gray(19, 19, 23));
            } else {
                scene.shadow(24., 1., 0., WHITE.alpha(0.72));
                scene.gradient(24., p.soft.mix(p.ink, 0.055), p.soft.mix(p.ink, 0.028), 1.);
            }
            scene.rim(24., 1., p.line.alpha(if dark { 0.95 } else { 0.82 }));
        }
        3 => {
            scene.shadow(
                20.,
                2.,
                if dark { 10. } else { 8. },
                shadow.alpha(if dark { 0.36 } else { 0.075 }),
            );
            scene.shadow(20., 1., 2., shadow.alpha(if dark { 0.22 } else { 0.05 }));
            scene.fill(
                20.,
                if dark {
                    Color::gray(32, 32, 38)
                } else {
                    p.surface
                },
            );
            scene.rim(20., 0.5, p.ink.alpha(if dark { 0.10 } else { 0.045 }));
        }
        4 => {
            scene.shadow(
                r,
                3.,
                if dark { 18. } else { 12. },
                shadow.alpha(if dark { 0.32 } else { 0.035 }),
            );
            scene.shadow(r, 1., 2., shadow.alpha(if dark { 0.24 } else { 0.04 }));
            scene.fill(r, p.surface);
            scene.rim(
                r,
                1.,
                if dark {
                    WHITE.alpha(0.075)
                } else {
                    p.line.alpha(0.88)
                },
            );
        }
        5 => {
            scene.fill(0., p.surface.mix(p.canvas, if dark { 0.30 } else { 0.53 }));
            let divider = if dark {
                WHITE.alpha(0.065)
            } else {
                p.line.alpha(0.65)
            };
            let x = if rtl { 0. } else { w - 0.8 };
            scene.push(Op::Fill, [x, 0., x + 0.8, h], 0., 0., divider, divider);
        }
        6..=9 => scene.glyph(kind, p.ink),
        _ => return 0,
    }
    scene.used as i32
}

/// # Safety
/// One exclusively borrowed, aligned Float64List. No allocation, retained
/// pointer, platform call or callback during this leaf invocation.
#[no_mangle]
pub unsafe extern "C" fn mori_workspace_shell_v1(
    kind: u32,
    flags: u32,
    ptr: *mut f64,
    len: usize,
) -> i32 {
    if ptr.is_null() || !ptr.is_aligned() {
        return 0;
    }
    match (kind, len) {
        (0, METRICS) => metrics(unsafe { std::slice::from_raw_parts_mut(ptr, len) }) as i32,
        (10, 2) => {
            let data = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
            data.copy_from_slice(&[BUTTON as f64, HEIGHT as f64]);
            1
        }
        (1..=9, BUFFER) => draw(kind, flags, unsafe {
            std::slice::from_raw_parts_mut(ptr, len)
        }),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_short_and_accessible_layouts() {
        for w in [420., 759.75, 760., 1100., 1440., 2160.] {
            for scale in [1., 1.25, 1.6, 2.5] {
                let mut m = [0.; METRICS];
                m[..3].copy_from_slice(&[w, 390. * scale, scale]);
                assert!(metrics(&mut m));
                assert_eq!((m[6], m[7], m[11]), (8., 18., 0.));
                assert_eq!(m[12], if w < 760. { 13. } else { 16. });
                assert_eq!(m[9], (m[4] - m[3] - 2. * m[1]).max(0.));
                m[..3].copy_from_slice(&[w, 390. * scale - 0.1, scale]);
                assert!(metrics(&mut m));
                assert_eq!((m[6], m[7], m[11]), (2., 8., 1.));
            }
        }
    }
    #[test]
    fn all_layers_fit_the_bound_and_the_divider_mirrors() {
        for flags in 0..4 {
            for kind in 1..=9 {
                let mut b = [0.; BUFFER];
                b[..3].copy_from_slice(&[256., 46., 16.]);
                let count = draw(kind, flags, &mut b);
                assert_eq!(count, [0, 1, 3, 4, 4, 2, 1, 1, 2, 2][kind as usize]);
                if kind == 5 {
                    assert_eq!(b[INPUT + STEP + 1], if flags & 2 != 0 { 0. } else { 255.2 });
                }
            }
        }
        assert_eq!(draw(5, 0, &mut [0.; 16]), 0);
    }
}
