//! The capsule uses a circular crop. The open player uses the original
//! rounded square. Prepare premultiplied edges once at the real device size.
use super::*;
use crate::panel_draw::{argb, copy_layer};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(crate) struct CoverCache {
    image: Weak<Artwork>,
    side: i32,
    pixels: Vec<u8>,
    tint: u32,
}
impl CoverCache {
    fn prepare(&mut self, image: &Arc<Artwork>, side: i32, radius: f32) -> bool {
        if !(1..=512).contains(&side)
            || !(1..=512).contains(&image.h)
            || !(1..=512).contains(&image.w)
            || image.bytes.len() != (image.w * image.h * 4) as usize
        {
            return false;
        }
        if self.side == side && std::ptr::eq(self.image.as_ptr(), Arc::as_ptr(image)) {
            return true;
        }
        self.side = 0;
        self.pixels.resize((side * side * 4) as usize, 0);
        let input = crate::panel::Image {
            pixels: &image.bytes,
            width: image.w,
            height: image.h,
        };
        // The decoder and the native painter both use premultiplied BGRA.
        if unsafe { copy_layer(&input, side, side, self.pixels.as_mut_ptr(), true) }.is_none() {
            return false;
        }
        let half = side as f32 * 0.5;
        let radius = radius.min(half);
        let inner = half - radius;
        let mut sum = [0u64; 4];
        for (i, p) in self.pixels.chunks_exact_mut(4).enumerate() {
            let dx = ((i as i32 % side) as f32 + 0.5 - half).abs() - inner;
            let dy = ((i as i32 / side) as f32 + 0.5 - half).abs() - inner;
            if dx > 0. && dy > 0. {
                let alpha = ((radius + 0.5 - dx.hypot(dy)).clamp(0., 1.) * 256.).round() as u32;
                for v in p.iter_mut() {
                    *v = ((u32::from(*v) * alpha + 128) >> 8) as u8;
                }
            }
            for (slot, &v) in sum.iter_mut().zip(p.iter()) {
                *slot += u64::from(v);
            }
        }
        let component = |i: usize| (sum[i] * 255 / sum[3].max(1)).min(255) as u8;
        self.tint = argb(90, component(2), component(1), component(0));
        self.side = side;
        self.image = Arc::downgrade(image);
        true
    }
    unsafe fn blit(&self, dc: *mut GpGraphics, b: R) -> bool {
        // The caller supplies a live GDI+ context, the cached backing
        // storage remains borrowed until the native image is released.
        unsafe {
            let mut image = null_mut();
            if GdipCreateBitmapFromScan0(
                self.side,
                self.side,
                self.side * 4,
                0xe200b,
                self.pixels.as_ptr(),
                &mut image,
            ) != 0
            {
                return false;
            }
            let ok = GdipDrawImageRect(dc, image.cast(), b.x, b.y, b.w, b.h) == 0;
            GdipDisposeImage(image.cast());
            ok
        }
    }
}

pub(crate) struct Icon<'a> {
    pub dc: *mut GpGraphics,
    pub scale: f32,
    pub art: Option<&'a Arc<Artwork>>,
    pub cache: &'a mut CoverCache,
}
impl Icon<'_> {
    pub fn draw(&mut self, b: R, large: bool, speaker: bool) -> bool {
        self.paint(b, large, speaker).is_some()
    }
    fn paint(&mut self, mut b: R, large: bool, speaker: bool) -> Option<()> {
        let g = unsafe { Graphics::borrowed(self.dc.cast(), self.scale) }?;
        let side = (b.w * self.scale).round() as i32;
        let radius = if large {
            14_f32.min(b.w * 0.22)
        } else {
            b.w * 0.5
        };
        let prepared = !speaker
            && self
                .art
                .is_some_and(|a| self.cache.prepare(a, side, radius * self.scale));
        if large {
            let tint = if prepared {
                self.cache.tint
            } else {
                argb(68, 58, 154, 158)
            };
            g.glow_at(
                r(b.x - 126., b.y - 97., b.w + 295., b.h + 203.),
                (b.x + 30., b.y + 10.),
                tint,
                0x00161b1f,
            )?;
        }
        let (x, y) = b.mid();
        if prepared {
            b.x = (b.x * self.scale).round() / self.scale;
            b.y = (b.y * self.scale).round() / self.scale;
            b.w = side as f32 / self.scale;
            b.h = b.w;
            if !unsafe { self.cache.blit(self.dc, b) } {
                return None;
            }
            if !large && side >= 24 {
                let hole = r(x - 3.5, y - 3.5, 7., 7.);
                g.disk(&Brush::solid(0xf5191b23)?, hole);
                g.ellipse(&Stroke::pen(0x94ffffff, 0.85)?, hole);
            }
        } else {
            if large {
                g.round(
                    &Brush::gradient((b.x, b.y), (b.end(), b.bottom()), 0xfa2f474c, 0xfa0c121b)?,
                    b,
                    radius,
                )?;
                for i in 0..6 {
                    let rad = b.w * (0.27 + 0.026 * i as f32);
                    g.ellipse(
                        &Stroke::pen(argb(if i % 2 == 1 { 42 } else { 20 }, 156, 234, 221), 0.7)?,
                        r(x - rad, y - rad, 2. * rad, 2. * rad),
                    );
                }
            }
            let d = if large { 32_f32.min(b.w * 0.46) } else { b.w };
            let badge = r(x - d * 0.5, y - d * 0.5, d, d);
            g.round(&Brush::solid(0x22ffffff)?, badge, d * 0.22)?;
            if speaker {
                g.speaker(x, y, false, 0.8, 0xffe4edf4, d / 26.)?
            } else {
                // The monochrome badge stays consistent across fallback fonts.
                g.translated(x, y, d / 26., |g| {
                    let ink = Brush::solid(0xffedf2fc)?;
                    let pen = Stroke::pen(0xffedf2fc, 1.75)?.caps().joins();
                    g.line(&pen, -0.5, -6., -0.5, 3.6);
                    g.bezier(&pen, [(-0.5, -6.), (0.3, -3.3), (5.8, -3.5), (4., 1.4)]);
                    g.disk(&ink, r(-5.5, 1., 5.8, 4.8));
                    Some(())
                })?
            }
            if !large {
                return Some(());
            }
        }
        g.outline(&Stroke::pen(0x2af6fdff, 0.8)?, b, radius)
    }
}
