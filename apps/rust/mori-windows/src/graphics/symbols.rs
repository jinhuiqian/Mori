//! Use the original Material outlines, not pre-rasterized glyphs stretched
//! to fit a new DPI. Paths are immutable per Direct2D factory. Color, hover,
//! press and scale share the same cached path.
use super::*;
use std::sync::OnceLock;

type Index = HashMap<&'static str, &'static [u8]>;

fn index() -> &'static Index {
    static SYMBOLS: OnceLock<Index> = OnceLock::new();
    SYMBOLS.get_or_init(|| {
        let mut bytes: &[u8] = include_bytes!("../../assets/symbols.bin");
        let mut entries = HashMap::new();
        while let Some(&[n, low, high]) = bytes.first_chunk::<3>() {
            let rest = &bytes[3..];
            let Some((name, rest)) = rest.split_at_checked(n as usize) else {
                break;
            };
            let Some((commands, rest)) =
                rest.split_at_checked(u16::from_le_bytes([low, high]) as usize)
            else {
                break;
            };
            let Ok(key) = std::str::from_utf8(name) else {
                break;
            };
            entries.insert(key, commands);
            bytes = rest;
        }
        entries
    })
}

fn point(p: &mut &[u8]) -> Option<D2D_POINT_2F> {
    let (&[a, b, c, d], rest) = p.split_first_chunk::<4>()?;
    *p = rest;
    Some(D2D_POINT_2F {
        x: i16::from_le_bytes([a, b]) as f32 / 8192.,
        y: i16::from_le_bytes([c, d]) as f32 / 8192.,
    })
}

fn path(target: &ID2D1RenderTarget, mut commands: &[u8]) -> Option<ID2D1PathGeometry> {
    unsafe {
        let shape = target.GetFactory().ok()?.CreatePathGeometry().ok()?;
        let sink = shape.Open().ok()?;
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        while let Some((&command, remaining)) = commands.split_first() {
            commands = remaining;
            match command {
                0 => sink.EndFigure(D2D1_FIGURE_END_CLOSED),
                1 => sink.BeginFigure(point(&mut commands)?, D2D1_FIGURE_BEGIN_FILLED),
                2 => sink.AddLine(point(&mut commands)?),
                3 => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: point(&mut commands)?,
                    point2: point(&mut commands)?,
                    point3: point(&mut commands)?,
                }),
                _ => return None,
            }
        }
        sink.Close().ok()?;
        Some(shape)
    }
}

#[derive(Default)]
pub(super) struct Symbols {
    shapes: HashMap<&'static str, ID2D1PathGeometry>,
    joins: Option<ID2D1StrokeStyle>,
}

impl Symbols {
    fn get(
        &mut self,
        target: &ID2D1RenderTarget,
        key: &str,
        stroke: bool,
    ) -> Option<(&ID2D1PathGeometry, Option<&ID2D1StrokeStyle>)> {
        let (&key, &data) = index().get_key_value(key)?;
        if stroke && self.joins.is_none() {
            self.joins = unsafe {
                target
                    .GetFactory()
                    .ok()?
                    .CreateStrokeStyle(
                        &D2D1_STROKE_STYLE_PROPERTIES {
                            lineJoin: D2D1_LINE_JOIN_ROUND,
                            miterLimit: 1.,
                            ..Default::default()
                        },
                        None,
                    )
                    .ok()
            };
        }
        let glyph = match self.shapes.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(path(target, data)?),
        };
        Some((glyph, self.joins.as_ref()))
    }
}

impl Canvas {
    pub(super) fn symbol(&mut self, key: &str, x: f32, y: f32, size: f32, tint: Color) -> bool {
        // A 1.5/24 stem is below a device pixel at small sizes. Thicken
        // the outline very slightly rather than scaling the entire mark.
        let pixels = size * self.display_scale();
        let weight = if pixels > 0. {
            ((19. - pixels) * 0.025).clamp(0., 0.2) / pixels
        } else {
            0.
        };
        self.fill_symbol(key, x, y, size, tint, weight)
    }
    pub(crate) fn toolbar_mark(&mut self, key: &str, x: f32, y: f32, em: f32, tint: Color) {
        // Optical compensation is in physical pixels. Resizing the glyph
        // would change the icon grid and misalign the corners.
        let key = format!("material:{key}");
        let stroke = 0.5 / self.display_scale();
        if !self.fill_symbol(&key, x + stroke * 0.5, y, em, tint, stroke / em) {
            self.icon(&key, x, y, em, Some(tint))
        }
    }
    /// The projection toolbar uses light Material silhouettes on black.
    /// Match the physical stem coverage of the original small UI face.
    /// Snap the resting em baseline only, so a press still scales smoothly.
    pub(crate) fn mirror_mark(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        em: f32,
        zoom: f32,
        tint: Color,
    ) {
        let baseline = (y + em * 0.5) * self.scale;
        let anchor = y + (baseline.ceil() - baseline) / self.scale;
        let body = em * zoom;
        let weight = 0.66 * zoom / (body * self.scale);
        self.fill_symbol(key, x, anchor, body, tint, weight);
    }
    fn fill_symbol(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        size: f32,
        tint: Color,
        weight: f32,
    ) -> bool {
        let Some((glyph, joins)) = self.symbols.get(&self.target, key, weight > 0.) else {
            return false;
        };
        let (left, top) = (x - size / 2., y - size / 2.);
        unsafe {
            let mut t = Matrix3x2::default();
            self.target.GetTransform(&mut t);
            self.target.SetTransform(&Matrix3x2 {
                M11: t.M11 * size,
                M12: t.M12 * size,
                M21: t.M21 * size,
                M22: t.M22 * size,
                M31: t.M11 * left + t.M21 * top + t.M31,
                M32: t.M12 * left + t.M22 * top + t.M32,
            });
            self.brush.SetColor(&color(tint, 1.));
            self.target.FillGeometry(glyph, &self.brush, None);
            if weight > 0. {
                self.target.DrawGeometry(glyph, &self.brush, weight, joins)
            }
            self.target.SetTransform(&t);
        }
        true
    }
}

#[test]
fn every_material_symbol_renders_from_its_native_outline() {
    let rows = index().len().div_ceil(20);
    let mut c = Canvas::new(640, (rows * 32) as _, 1.25, &crate::data::fonts()).unwrap();
    c.start(0xffffff);
    let names = include_str!("../../assets/atlas.txt")
        .lines()
        .skip(28)
        .chain(
            include_str!("../../assets/panels.txt")
                .lines()
                .filter(|s| s.starts_with("material:")),
        )
        .chain(include_str!("../../assets/extra_symbols.txt").lines());
    let mut count = 0;
    for (i, key) in names.enumerate() {
        let x = (i % 20) as f32 * 25.6 + 12.8;
        let y = (i / 20) as f32 * 25.6 + 12.8;
        assert!(
            c.symbol(key, x, y, 18., 0x1d2a42),
            "outline missing for {key}"
        );
        count += 1;
    }
    assert_eq!(count, index().len());
    assert!(c.finish());
    let buffer = c.snapshot().unwrap();
    for i in 0..count {
        let first = 4 * (i / 20 * 32 * 640 + i % 20 * 32);
        assert!(
            (0..32).any(|y| {
                let start = first + 4 * y * 640;
                buffer[start..start + 32 * 4].iter().any(|v| *v < 160)
            }),
            "empty symbol {i}"
        );
    }
}
