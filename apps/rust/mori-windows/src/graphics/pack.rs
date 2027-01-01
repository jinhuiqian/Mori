//! Build-only. Keep the original sprite sheet coordinates, but map just the
//! referenced tiles into the executable. No PNG decoder or large sheet lives
//! on the launch path. See the native artwork provenance next to the inputs.
use std::{fs, io::Cursor, path::Path};

fn rgba(path: &Path, width: usize, height: usize) -> Vec<u8> {
    println!("cargo:rerun-if-changed={}", path.display());
    let mut reader = png::Decoder::new(Cursor::new(fs::read(path).unwrap()))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(
        (frame.width as usize, frame.height as usize),
        (width, height)
    );
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    assert_eq!(frame.bit_depth, png::BitDepth::Eight);
    pixels
}

// Match the original ResizeImage decode size. Premultiply before filtering,
// including the translucent pixels of the soft outer rim.
fn sheet(src: &Path, w: usize, h: usize, cols: usize, rows: usize) -> Vec<u8> {
    let mut data = rgba(src, w, h);
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
        let a = px[3] as u32;
        for v in &mut px[..3] {
            *v = ((*v as u32 * a + 127) / 255) as u8;
        }
    }
    resize(&data, w, h, cols, rows)
}

fn resize(data: &[u8], w: usize, h: usize, cols: usize, rows: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(cols * rows * 4);
    for y in 0..rows {
        let y0 = y * h;
        for x in 0..cols {
            let x0 = x * w;
            let mut channels = [0u64; 4];
            for j in y0 / rows..(y0 + h).div_ceil(rows) {
                let dy = ((j + 1) * rows).min(y0 + h) - (j * rows).max(y0);
                for i in x0 / cols..(x0 + w).div_ceil(cols) {
                    let dx = ((i + 1) * cols).min(x0 + w) - (i * cols).max(x0);
                    let pixel = (j * w + i) * 4;
                    for k in 0..4 {
                        channels[k] += data[pixel + k] as u64 * (dx * dy) as u64;
                    }
                }
            }
            let area = (w * h) as u64;
            out.extend(channels.map(|v| ((v + area / 2) / area) as u8));
        }
    }
    out
}

// Store independently addressable lossless tiles. Reading one file mark
// must not leave the full decoded PNG atlas alive for the process lifetime.
fn panel_tiles(assets: &Path, out: &Path) {
    let names = include_str!("../../assets/panels.txt");
    let mut bytes = Vec::new();
    let mut index =
        String::from("pub(super) fn panel_tile(key:&str)->Option<&'static [u8]>{match key {\n");
    for (file, cols, rows, light) in [
        ("panels.png", 10, names.lines().count().div_ceil(10), false),
        ("marks-light.png", 7, 2, true),
    ] {
        let stride = cols * 96;
        let source = rgba(&assets.join(file), stride, rows * 96);
        let keys = names
            .lines()
            .filter(|key| !light || key.starts_with("mark:"));
        let mut pixels = Vec::with_capacity(96 * 96 * 4);
        // The rest of panels.png contains legacy glyphs drawn as paths.
        for (i, key) in keys.take(if light { 14 } else { 30 }).enumerate() {
            let (x, y) = (i % cols * 96, i / cols * 96);
            pixels.clear();
            for j in y..y + 96 {
                let at = (j * stride + x) * 4;
                pixels.extend_from_slice(&source[at..at + 96 * 4]);
            }
            let start = bytes.len();
            {
                let mut encoder = png::Encoder::new(&mut bytes, 96, 96);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(&pixels).unwrap();
                writer.finish().unwrap();
            }
            let name = if light {
                format!("light:{key}")
            } else {
                key.to_owned()
            };
            let end = bytes.len();
            index.push_str(&format!(
                "{name:?} => Some(&PANEL_TILES[{start}..{end}]),\n"
            ));
        }
    }
    index.push_str("_=>None,}}\n");
    fs::write(out.join("panel-tiles.rs"), index).unwrap();
    fs::write(out.join("panel-tiles.bin"), bytes).unwrap();
}
pub fn artwork(root: &Path, out: &Path) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    panel_tiles(&assets, out);
    let command = sheet(
        &root.join("assets/native/launcher/command-icons.png"),
        1448,
        1086,
        724,
        543,
    );
    let system = sheet(&assets.join("system-icons.png"), 1619, 972, 810, 486);
    let search = sheet(&assets.join("file-search.png"), 1254, 1254, 160, 160);
    let mut index =
        String::from("fn sprite(key: &str,compact:bool) -> Option<Sprite> { match key {\n");
    let mut small = Vec::new();
    let mut data = Vec::new();
    let mut tile = |key: &str, image: &[u8], stride: usize, [x, y, w, h]: [f32; 4]| {
        // Retain the soft rim outside the logical crop, including fractional edges.
        let x0 = x.floor() as usize - 2;
        let y0 = y.floor() as usize - 2;
        let x1 = (x + w).ceil() as usize + 2;
        let y1 = (y + h).ceil() as usize + 2;
        let from = data.len();
        for row in y0..y1 {
            data.extend_from_slice(&image[(row * stride + x0) * 4..(row * stride + x1) * 4]);
        }
        let at = [x - x0 as f32, y - y0 as f32, w, h];
        let end = data.len();
        let width = x1 - x0;
        // Pack the small UI level separately. A tab or rail opening at 1x
        // need not page in the large artwork or decode another image.
        let height = y1 - y0;
        let sw = width.div_ceil(3);
        let sh = height.div_ceil(3);
        let sx = sw as f32 / width as f32;
        let sy = sh as f32 / height as f32;
        let scaled = [at[0] * sx, at[1] * sy, at[2] * sx, at[3] * sy];
        let start = small.len();
        small.extend(resize(&data[from..end], width, height, sw, sh));
        let stop = small.len();
        index.push_str(&format!("{key:?} => Some(if compact {{ Sprite {{ data:&SMALL[{start}..{stop}], stride:{sw}, rect:{scaled:?} }} }} else {{ Sprite {{ data: &SHEET[{from}..{end}], stride:{width}, rect:{at:?} }} }}),\n"));
    };
    for (name, [x, y, w, h]) in [
        ("screenshot", [40, 44, 320, 312]),
        ("ocr", [390, 44, 322, 312]),
        ("translate", [739, 44, 320, 312]),
        ("send", [1088, 44, 321, 312]),
        ("library", [40, 381, 320, 310]),
        ("clipboard", [390, 381, 321, 310]),
        ("todo", [739, 381, 320, 310]),
        ("devices", [1088, 381, 321, 310]),
        ("mirror", [40, 718, 321, 310]),
        ("inbox", [390, 718, 321, 309]),
        ("settings", [738, 718, 321, 310]),
        ("apps", [1088, 718, 321, 310]),
    ] {
        tile(
            &format!("command:{name}"),
            &command,
            724,
            [x, y, w, h].map(|v| v as f32 * 0.5),
        );
    }
    let sx = 810. / 1619.;
    for (name, [x, y, w, h]) in [
        ("display", [40, 31, 298, 288]),
        ("bluetooth", [353, 32, 295, 287]),
        ("personalization", [663, 32, 295, 287]),
        ("background", [974, 32, 296, 287]),
        ("colors", [1285, 32, 301, 288]),
        ("sound", [40, 334, 299, 289]),
        ("network", [352, 334, 297, 289]),
        ("wifi", [662, 334, 297, 289]),
        ("apps", [973, 334, 298, 289]),
        ("defaults", [1285, 334, 300, 289]),
        ("updates", [37, 636, 301, 291]),
        ("taskbar", [352, 636, 298, 291]),
        ("date", [662, 636, 297, 291]),
        ("mouse", [971, 636, 300, 291]),
        ("storage", [1284, 636, 300, 290]),
    ] {
        tile(
            &format!("system:{name}"),
            &system,
            810,
            [x as f32 * sx, y as f32 * 0.5, w as f32 * sx, h as f32 * 0.5],
        );
    }
    tile(
        "feature:fileSearch",
        &search,
        160,
        [12., 12.8, 132.8, 130.4],
    );
    index.push_str("_ => None, } }\n");
    fs::write(out.join("sprites.rs"), index).unwrap();
    fs::write(out.join("sprites.bgra"), data).unwrap();
    fs::write(out.join("small.bgra"), small).unwrap();
    // Only these two tiles from the previous sheet are still raster artwork.
    let legacy = rgba(&assets.join("atlas.png"), 960, 768);
    let names = include_str!("../../assets/atlas.txt");
    for key in ["command:favorites", "brand"] {
        let i = names.lines().position(|v| v == key).unwrap();
        let (x, y) = (i % 10 * 96, i / 10 * 96);
        let mut bytes = Vec::with_capacity(96 * 96 * 4);
        for j in y..y + 96 {
            bytes.extend_from_slice(&legacy[(960 * j + x) * 4..(960 * j + x + 96) * 4]);
        }
        fs::write(
            out.join(format!("{}.rgba", key.trim_start_matches("command:"))),
            bytes,
        )
        .unwrap();
    }
}
