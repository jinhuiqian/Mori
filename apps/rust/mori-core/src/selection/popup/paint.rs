use super::super::{
    native::{color, Board, Text},
    surface::mori_selection_eyes_v1,
};
use super::{layout::*, model::*};
use windows::{
    Foundation::Numerics::Matrix3x2,
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::DWRITE_HIT_TEST_METRICS,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    },
};

#[derive(Clone, Copy, PartialEq)]
pub struct Animation {
    pub skeleton: f32,
    pub output: f32,
    pub eyes: i32,
}

pub struct Scene {
    pub board: Board,
    backdrop: ID2D1Bitmap,
    pub dpi: f64,
}

fn point(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}
fn rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}
fn coverage(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let u = x.abs() - w + r;
    let v = y.abs() - h + r;
    (u.max(0.0) * u.max(0.0) + v.max(0.0) * v.max(0.0)).sqrt() + u.max(v).min(0.0) - r
}

// This bitmap contains only the original rim, paper and shadow. It is
// independent of private content and regenerated only on size/DPI changes.
fn background(board: &Board, layout: &Layout, dpi: f32) -> Option<ID2D1Bitmap> {
    let w = board.image.w as usize;
    let h = board.image.h as usize;
    let mut pixels = vec![0u32; w * h];
    let half = layout.width / 2.0;
    let mid = layout.height / 2.0;
    let aa = |v: f32| (0.5 - v * dpi).clamp(0.0, 1.0);
    for (row, scan) in pixels.chunks_exact_mut(w).enumerate() {
        let y = (row as f32 + 0.5) / dpi;
        let t = ((y - 20.0) / (layout.height - 40.0)).clamp(0.0, 1.0);
        let fill = [34.0 - 10.0 * t, 26.0 - 8.0 * t, 24.0 - 7.0 * t];
        let shine = 56.0 - 38.0 * t;
        for (i, p) in scan.iter_mut().enumerate() {
            let x = (i as f32 + 0.5) / dpi - half;
            let d = coverage(x, y - mid, half - 20.0, mid - 20.0, 13.5);
            let inside = aa(d);
            if inside == 1.0 {
                *p = u32::from_le_bytes([
                    fill[0].round() as u8,
                    fill[1].round() as u8,
                    fill[2].round() as u8,
                    255,
                ]);
                continue;
            }
            let ring = aa(d - 1.0);
            let halo = (aa(d - 2.0) - ring) * 136.0 / 255.0;
            let blur = coverage(x, y - mid - 7.0, half - 19.5, mid - 19.5, 14.0);
            let shadow = 0.56 / (1.0 + (blur * 0.216).exp());
            let alpha = halo + (1.0 - halo) * shadow;
            let edge = (ring - inside) * shine;
            let mut out = [0; 4];
            for c in 0..3 {
                out[c] = (fill[c] * inside + edge).round() as u8;
            }
            out[3] =
                (255.0 * inside + edge + (255.0 * (1.0 - inside) - edge) * alpha).round() as u8;
            *p = u32::from_le_bytes(out);
        }
    }
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0 * dpi,
        dpiY: 96.0 * dpi,
    };
    unsafe {
        board
            .target
            .CreateBitmap(
                D2D_SIZE_U {
                    width: w as u32,
                    height: h as u32,
                },
                Some(pixels.as_ptr().cast()),
                (w * 4) as u32,
                &props,
            )
            .ok()
    }
}

impl Scene {
    pub fn new(layout: &Layout, dpi: f64) -> Option<Self> {
        let board = Board::new(
            (layout.width as f64 * dpi).ceil() as i32,
            (layout.height as f64 * dpi).ceil() as i32,
            dpi as f32,
        )?;
        let backdrop = background(&board, layout, dpi as f32)?;
        Some(Self {
            board,
            backdrop,
            dpi,
        })
    }
    pub fn fits(&self, l: &Layout, dpi: f64) -> bool {
        self.dpi == dpi
            && self.board.image.w == (l.width as f64 * dpi).ceil() as i32
            && self.board.image.h == (l.height as f64 * dpi).ceil() as i32
    }
    fn round(&self, r: Rect, radius: f32, c: u32, alpha: f32, stroke: bool) {
        if r.w > 0.0 && r.h > 0.0 && alpha > 0.0 {
            self.board
                .round(r.x, r.y, r.w, r.h, radius, c, alpha, stroke);
        }
    }
    fn text(&self, text: &Text, x: f32, y: f32, c: u32, alpha: f32) {
        unsafe {
            self.board.brush.SetColor(&color(c, alpha));
            self.board.target.DrawTextLayout(
                point(x, y),
                &text.shape,
                &self.board.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }
    fn icon(&self, icon: Icon, r: Rect, ink: u32, opacity: f32) -> Option<()> {
        let (points, x, y, scale): (&[(f32, f32)], f32, f32, f32) = match icon {
            Icon::Pin => (
                &[
                    (16., 12.),
                    (16., 4.),
                    (17., 4.),
                    (17., 2.),
                    (7., 2.),
                    (7., 4.),
                    (8., 4.),
                    (8., 12.),
                    (6., 14.),
                    (6., 16.),
                    (11.2, 16.),
                    (11.2, 22.),
                    (12.8, 22.),
                    (12.8, 16.),
                    (18., 16.),
                    (18., 14.),
                ],
                12.,
                12.,
                0.6,
            ),
            Icon::Check => (
                &[
                    (9., 16.17),
                    (4.83, 12.),
                    (3.41, 13.41),
                    (9., 19.),
                    (21., 7.),
                    (19.59, 5.59),
                ],
                12.2,
                12.3,
                12. / 17.59,
            ),
            Icon::Close => (
                &[
                    (19., 6.41),
                    (17.59, 5.),
                    (12., 10.59),
                    (6.41, 5.),
                    (5., 6.41),
                    (10.59, 12.),
                    (5., 17.59),
                    (6.41, 19.),
                    (12., 13.41),
                    (17.59, 19.),
                    (19., 17.59),
                    (13.41, 12.),
                ],
                12.,
                12.,
                11.5 / 14.,
            ),
            Icon::Chevron(up) => (
                &[
                    (3., 8.),
                    (12., 17.),
                    (21., 8.),
                    (19., 6.),
                    (12., 13.),
                    (5., 6.),
                ],
                12.,
                11.5,
                if up { -12. / 18. } else { 12. / 18. },
            ),
            Icon::Copy => {
                self.round(
                    Rect::new(r.mid_x() - 3.0, r.mid_y() - 3.3, 7.1, 8.8),
                    0.8,
                    ink,
                    opacity,
                    true,
                );
                self.round(
                    Rect::new(r.mid_x() - 5.15, r.mid_y() - 6.0, 7.5, 1.1),
                    0.3,
                    ink,
                    opacity,
                    false,
                );
                self.round(
                    Rect::new(r.mid_x() - 5.15, r.mid_y() - 6.0, 1.1, 8.7),
                    0.3,
                    ink,
                    opacity,
                    false,
                );
                return Some(());
            }
        };
        let at = |(px, py): (f32, f32)| {
            point(r.mid_x() + (px - x) * scale, r.mid_y() + (py - y) * scale)
        };
        unsafe {
            let geometry = self
                .board
                .target
                .GetFactory()
                .ok()?
                .CreatePathGeometry()
                .ok()?;
            let sink = geometry.Open().ok()?;
            sink.BeginFigure(at(points[0]), D2D1_FIGURE_BEGIN_FILLED);
            for &p in &points[1..] {
                sink.AddLine(at(p));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().ok()?;
            self.board.brush.SetColor(&color(ink, opacity));
            self.board
                .target
                .FillGeometry(&geometry, &self.board.brush, None);
        }
        Some(())
    }

    fn eyes(&self, expression: i32) -> Option<()> {
        let frame =
            mori_selection_eyes_v1(1, expression, if expression & 3 == 3 { 1 } else { 2 }, 1);
        for x in [frame.left, frame.right] {
            let x = 38.0 + x as f32;
            let y = 37.0 + frame.y as f32;
            if frame.stroke == 0.0 {
                self.round(
                    Rect::new(x, y, frame.span as f32, frame.extent as f32),
                    frame.radius as f32,
                    0xffffff,
                    1.0,
                    false,
                );
            } else {
                let mut a = point(x, y);
                let span = frame.span as f32;
                for i in 1..=10 {
                    let t = i as f32 * 0.1;
                    let b = point(
                        x + t * span,
                        y + 2.0 * (frame.extent - frame.y) as f32 * t * (1.0 - t),
                    );
                    unsafe {
                        self.board.brush.SetColor(&color(0xffffff, 1.0));
                        self.board.target.DrawLine(
                            a,
                            b,
                            &self.board.brush,
                            frame.stroke as f32,
                            None,
                        );
                    }
                    self.round(
                        Rect::new(a.x - 0.95, a.y - 0.95, 1.9, 1.9),
                        0.95,
                        0xffffff,
                        1.0,
                        false,
                    );
                    a = b;
                }
                self.round(
                    Rect::new(a.x - 0.95, a.y - 0.95, 1.9, 1.9),
                    0.95,
                    0xffffff,
                    1.0,
                    false,
                );
            }
        }
        Some(())
    }

    fn section(&self, section: &Section, view: &View, opacity: f32) {
        let area = section.rect;
        let scroll = view.scroll(section.at);
        unsafe {
            self.board
                .target
                .PushAxisAlignedClip(&rect(area), D2D1_ANTIALIAS_MODE_ALIASED);
        }
        let start = section
            .runs
            .partition_point(|run| run.y + run.text.height < scroll);
        for run in section.runs[start..]
            .iter()
            .take_while(|run| run.y < scroll + area.h)
        {
            let x = area.x + run.x;
            let y = area.y + run.y - scroll;
            if section.at == Area::Output {
                if let Some((start, end)) = view.selected() {
                    let lo = start.max(run.start);
                    let hi = end.min(run.start + run.length);
                    if hi > lo {
                        let mut needed = 0u32;
                        let mut hit = [DWRITE_HIT_TEST_METRICS::default(); 32];
                        let first = (lo - run.start) as u32;
                        let len = (hi - lo) as u32;
                        let paint = |hits: &[DWRITE_HIT_TEST_METRICS]| {
                            for m in hits {
                                self.round(
                                    Rect::new(m.left, m.top, m.width, m.height),
                                    0.0,
                                    ACCENT,
                                    82.0 / 255.0,
                                    false,
                                );
                            }
                        };
                        unsafe {
                            if run
                                .text
                                .shape
                                .HitTestTextRange(first, len, x, y, Some(&mut hit), &mut needed)
                                .is_ok()
                            {
                                paint(&hit[..needed as usize]);
                            } else if needed > 32 && needed <= 131_072 {
                                let mut hits =
                                    vec![DWRITE_HIT_TEST_METRICS::default(); needed as usize];
                                if run
                                    .text
                                    .shape
                                    .HitTestTextRange(
                                        first,
                                        len,
                                        x,
                                        y,
                                        Some(&mut hits),
                                        &mut needed,
                                    )
                                    .is_ok()
                                {
                                    paint(&hits[..needed as usize]);
                                }
                            }
                        }
                    }
                }
            }
            self.text(&run.text, x, y, run.color, opacity);
        }
        unsafe {
            self.board.target.PopAxisAlignedClip();
        }
        if let Some(thumb) = section.thumb(view) {
            self.round(thumb, 2.5, 0x565c6b, opacity, false);
        }
    }

    pub fn render(&self, layout: &Layout, view: &View, anim: &Animation) -> bool {
        unsafe {
            self.board.target.BeginDraw();
            self.board.target.Clear(Some(&color(0, 0.0)));
            self.board.target.SetTransform(&Matrix3x2::identity());
            self.board.target.DrawBitmap(
                &self.backdrop,
                None,
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        for op in &layout.items {
            match op {
                Primitive::Fill(r, radius, c, a) => self.round(*r, *radius, *c, *a, false),
                Primitive::Stroke(r, radius, c, a) => self.round(*r, *radius, *c, *a, true),
                Primitive::Button(r, radius, id, c, a) => {
                    if *id > 0 && *id == view.hover {
                        let surface = if *id == view.pressed {
                            0x32384a
                        } else {
                            0x262a37
                        };
                        self.round(*r, *radius, surface, 1.0, false);
                    } else {
                        self.round(*r, *radius, *c, *a, false);
                    }
                    if *id > 0 && *id == view.keyboard {
                        self.round(r.inset(0.5), *radius, ACCENT, 0.75, true);
                    }
                }
                Primitive::Skeleton(r) => self.round(*r, 5.0, 0x232632, anim.skeleton, false),
                Primitive::Label(text, x, y, c, a) => self.text(text, *x, *y, *c, *a),
                Primitive::Icon(icon, r, c, a) => {
                    let _ = self.icon(*icon, *r, *c, *a);
                }
                Primitive::Eyes => {
                    let _ = self.eyes(anim.eyes);
                }
                Primitive::Lines(lines) => self.section(
                    lines,
                    view,
                    if lines.at == Area::Output {
                        anim.output
                    } else {
                        1.0
                    },
                ),
            }
        }
        unsafe {
            self.board.target.SetTransform(&Matrix3x2::identity());
        }
        self.board.end()
    }
}
