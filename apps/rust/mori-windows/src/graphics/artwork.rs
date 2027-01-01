//! Original coloured artwork. Source rectangles use texture coordinates, not
//! rounded bounding boxes. Sample at physical pixel centres exactly once.
mod feature;
use super::icon_scale::Footprint;

static SHEET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sprites.bgra"));
static SMALL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/small.bgra"));
struct Sprite {
    data: &'static [u8],
    stride: usize,
    rect: [f32; 4],
}
include!(concat!(env!("OUT_DIR"), "/sprites.rs"));
static PANEL_TILES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/panel-tiles.bin"));
include!(concat!(env!("OUT_DIR"), "/panel-tiles.rs"));

#[test]
fn packed_panel_icons_match_every_source_pixel() {
    let names = include_str!("../../assets/panels.txt");
    let height = names.lines().count().div_ceil(10) as u32 * 96;
    let panels =
        super::icon_scale::color_rows(include_bytes!("../../assets/panels.png"), height).unwrap();
    let (_, _, light) = super::rgba(include_bytes!("../../assets/marks-light.png")).unwrap();
    for (sheet, cols, alternate) in [(&panels, 10, false), (&light, 7, true)] {
        for (i, key) in names
            .lines()
            .filter(|key| !alternate || key.starts_with("mark:"))
            .take(if alternate { 14 } else { 30 })
            .enumerate()
        {
            let name = if alternate {
                format!("light:{key}")
            } else {
                key.to_owned()
            };
            let (w, h, rgba) = super::rgba(panel_tile(&name).unwrap()).unwrap();
            assert_eq!((w, h), (96, 96));
            for y in 0..96 {
                let at = ((i / cols * 96 + y) * cols + i % cols) * 96 * 4;
                assert_eq!(
                    &rgba[y * 384..(y + 1) * 384],
                    &sheet[at..at + 384],
                    "{name} row {y}"
                );
            }
        }
    }
    assert!(panel_tile("not-an-icon").is_none());
}

pub(super) fn render(
    key: &str,
    side: u32,
    placement: Option<Footprint>,
    tint: Option<u32>,
    quiet: bool,
) -> Option<Vec<u8>> {
    let (extent, xp, yp) = placement.map_or((side as f32, 0., 0.), Footprint::geometry);
    let span = extent * (30. / 32.);
    if tint.is_none() {
        if let Some(pixels) = feature::draw(key, side, span, xp, yp, quiet) {
            return Some(pixels);
        }
    }
    let compact = span <= 32.;
    let sprite = sprite(
        match key {
            "feature:apps" => "command:apps",
            "feature:inbox" => "command:inbox",
            "feature:library" => "command:library",
            _ => key,
        },
        compact,
    )?;
    // A 160 px sprite spans about 19 physical pixels on a 1x display.
    // Fixed four-texel interpolation skips entire strokes at that scale.
    let mut output = super::icon_scale::minify(
        sprite.data,
        sprite.stride,
        sprite.rect,
        side,
        (span, xp, yp),
        if compact { 0.83 } else { 0.9 },
    );
    if let Some(rgb) = tint {
        for pixel in output.chunks_exact_mut(4) {
            let a = u32::from(pixel[3]);
            for (c, channel) in pixel[..3].iter_mut().enumerate() {
                *channel = ((((rgb >> (c * 8)) & 255) * a + 127) / 255) as u8;
            }
        }
    }
    if quiet {
        super::icon_scale::quiet(&mut output);
    }
    Some(output)
}

#[test]
fn native_sprites_cover_the_catalog_and_keep_premultiplied_edges() {
    for key in include_str!("../../assets/atlas.txt")
        .lines()
        .take(27)
        .chain([
            "feature:folder",
            "feature:clipboardText",
            "feature:clipboardLink",
            "feature:clipboardCode",
            "feature:cleanup",
            "feature:fileSearch",
            "feature:library",
            "feature:apps",
            "feature:inbox",
        ])
    {
        for scale in [1., 1.25, 1.5, 2.] {
            let (_, n, shape) = Footprint::place(401., 61., 19. * (32. / 30.), scale);
            let p = render(key, n, Some(shape), None, true).unwrap();
            assert_eq!(p.len(), (4 * n * n) as usize);
            assert!(p.chunks_exact(4).all(|v| v[..3].iter().all(|&c| c <= v[3])));
            assert!(p.chunks_exact(4).any(|v| v[3] > 230), "{key}");
            assert_eq!(p[3], 0);
        }
    }
}
