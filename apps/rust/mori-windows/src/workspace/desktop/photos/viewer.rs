//! Native image viewport shared by history, task attachments and documents.
//! Bounds and offsets are in DIPs. A drag is bound to the open view.
use super::super::{clip, history::Button as Gallery};
use super::*;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};

struct PreparedView {
    target: ID2D1RenderTarget,
    bitmap: ID2D1Bitmap,
    source: (u32, u32),
    requested: (u32, u32),
    filtered: bool,
}
fn preview_resolution(
    source: (u32, u32),
    display: (f32, f32),
    last: Option<(u32, u32)>,
) -> (u32, u32) {
    let (sw, sh) = source;
    let ratio = (display.0 / sw.max(1) as f32).max(display.1 / sh.max(1) as f32);
    if !ratio.is_finite() || ratio >= 0.80 {
        return source;
    }
    let desired = |v: u32| ((v as f32 * ratio).round() as u32).max(1).min(v);
    let target = (desired(sw), desired(sh));
    if let Some(previous) = last {
        let factor = target.0.max(target.1) as f32 / previous.0.max(previous.1).max(1) as f32;
        // Keep the uploaded image through pans, tiny resizes and fractional
        // wheel deltas. Replace it only when its detail level changes.
        if (0.76..=1.11).contains(&factor) {
            return previous;
        }
    }
    target
}
pub(in super::super) struct Viewport {
    pub area: R,
    pub scale: f32,
    width: f32,
    height: f32,
    left: f32,
    top: f32,
    grab: Option<[f32; 4]>,
    moved: bool,
    pub tall: bool,
    prepared: Option<PreparedView>,
}
impl Default for Viewport {
    fn default() -> Self {
        Self {
            area: Default::default(),
            scale: 1.,
            width: 0.,
            height: 0.,
            left: 0.,
            top: 0.,
            grab: None,
            moved: false,
            tall: false,
            prepared: None,
        }
    }
}
impl Viewport {
    pub fn replace_pixels(&mut self) {
        self.prepared = None;
    }
    pub fn layout(&mut self, area: R, width: f32, height: f32, tall: bool) {
        let first = self.width <= 0. || self.height <= 0.;
        let prior = self.area;
        self.area = area;
        if !first && (prior != area || width != self.width || height != self.height) {
            self.grab = None;
            self.left *= width / self.width;
            if tall {
                self.top = area.h / 2. + (self.top - prior.h / 2.) * height / self.height;
            } else {
                self.top *= height / self.height;
            }
        }
        self.width = width;
        self.height = height;
        if tall && (first || !self.tall) {
            self.top = self.range().1;
        }
        self.tall = tall;
        self.clamp();
    }
    fn clamp(&mut self) {
        let (x, y) = self.range();
        self.left = self.left.clamp(-x, x);
        self.top = self.top.clamp(-y, y);
    }
    fn range(&self) -> (f32, f32) {
        (
            (self.width * self.scale - self.area.w).max(0.) / 2.,
            (self.height * self.scale - self.area.h).max(0.) / 2.,
        )
    }
    pub fn reset(&mut self, tall: bool) {
        self.grab = None;
        self.scale = 1.;
        self.left = 0.;
        self.top = if tall { self.range().1 } else { 0. };
    }
    pub fn zoom(&mut self, x: f32, y: f32, steps: f32, max: f32) {
        let old = self.scale;
        self.scale = (old * 1.25f32.powf(steps)).clamp(1., max);
        let ratio = self.scale / old;
        let (cx, cy) = self.area.mid();
        self.left = self.left * ratio + (x - cx) * (1. - ratio);
        self.top = self.top * ratio + (y - cy) * (1. - ratio);
        self.clamp();
    }
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.left += dx;
        self.top += dy;
        self.clamp();
    }
    pub fn can_pan(&self) -> bool {
        let (x, y) = self.range();
        x > 0.01 || y > 0.01
    }
    pub fn begin(&mut self, x: f32, y: f32) -> bool {
        if !self.area.contains(x, y) || !self.can_pan() {
            return false;
        }
        self.grab = Some([x, y, self.left, self.top]);
        self.moved = false;
        true
    }
    pub fn dragging(&self) -> bool {
        self.grab.is_some()
    }
    pub fn clicked(&self) -> bool {
        self.grab.is_some() && !self.moved
    }
    pub fn cancel(&mut self) {
        self.grab = None;
    }
    pub fn drag(&mut self, x: f32, y: f32) {
        if let Some([x0, y0, ox, oy]) = self.grab {
            self.moved |= (x - x0).abs().max((y - y0).abs()) >= 3.;
            if !self.moved {
                return;
            }
            self.left = ox + x - x0;
            self.top = oy + y - y0;
            self.clamp();
        }
    }
    pub fn show(&mut self, ui: &mut Ui, pixels: &Pixels) -> bool {
        self.rotated(ui, pixels, 0)
    }
    pub fn rotated(&mut self, ui: &mut Ui, pixels: &Pixels, turns: u8) -> bool {
        self.render(ui, pixels, turns, 0.)
    }
    fn render(&mut self, ui: &mut Ui, pixels: &Pixels, turns: u8, radius: f32) -> bool {
        let w = self.width * self.scale;
        let h = self.height * self.scale;
        let (x, y) = self.area.mid();
        let (cx, cy) = (x + self.left, y + self.top);
        let (dw, dh) = if turns % 2 == 0 { (w, h) } else { (h, w) };
        let mut dest = r(cx - dw * 0.5, cy - dh * 0.5, dw, dh);
        let source = (pixels.0, pixels.1);
        let dpi = ui.c.target_scale().max(0.1);
        let previous = self
            .prepared
            .as_ref()
            .filter(|v| v.target == ui.c.target && v.source == source);
        let requested =
            preview_resolution(source, (dw * dpi, dh * dpi), previous.map(|v| v.requested));
        if !previous.is_some_and(|v| v.requested == requested) {
            self.prepared = None;
            let filtered = (requested != source)
                .then(|| ui.c.reduced_bitmap(source, &pixels.2, requested))
                .flatten();
            let reduced = filtered.is_some();
            self.prepared = filtered
                .or_else(|| ui.c.bitmap(source.0, source.1, &pixels.2))
                .map(|bitmap| PreparedView {
                    target: ui.c.target.clone(),
                    bitmap,
                    source,
                    requested,
                    filtered: reduced,
                });
        }
        let Some(prepared) = &self.prepared else {
            return false;
        };
        let image = &prepared.bitmap;
        if prepared.filtered
            && turns % 4 == 0
            && ((dw * dpi) - requested.0 as f32).abs() < 0.55
            && ((dh * dpi) - requested.1 as f32).abs() < 0.55
        {
            // The scaler has already resolved the exact texel coverage. Avoid
            // filtering it a second time across fractional screen pixels.
            dest = r(
                (dest.x * dpi).round() / dpi,
                (dest.y * dpi).round() / dpi,
                requested.0 as f32 / dpi,
                requested.1 as f32 / dpi,
            );
        }
        if radius > 0. && turns % 4 == 0 {
            let x = dest.x.max(self.area.x);
            let y = dest.y.max(self.area.y);
            let width = (dest.x + dest.w).min(self.area.x + self.area.w) - x;
            let height = (dest.y + dest.h).min(self.area.y + self.area.h) - y;
            ui.c.rounded_view(image, r(x, y, width, height), dest, radius, false);
            return true;
        }
        ui.c.clip(self.area);
        unsafe {
            use windows::Foundation::Numerics::Matrix3x2;
            let mut old = Matrix3x2::default();
            if turns % 4 != 0 {
                ui.c.target.GetTransform(&mut old);
                let (c, s) = match turns % 4 {
                    1 => (0., 1.),
                    2 => (-1., 0.),
                    _ => (0., -1.),
                };
                let around = Matrix3x2 {
                    M11: c,
                    M12: s,
                    M21: -s,
                    M22: c,
                    M31: cx - c * cx + s * cy,
                    M32: cy - s * cx - c * cy,
                };
                ui.c.target.SetTransform(&(around * old));
            }
            ui.c.target.DrawBitmap(
                image,
                Some(&dest.d2d()),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            if turns % 4 != 0 {
                ui.c.target.SetTransform(&old);
            }
        }
        ui.c.pop();
        true
    }
}
pub(in super::super) struct Viewer {
    pub id: String,
    pub photo: Option<Photo>,
    pub file: Option<super::super::planner::Attachment>,
    pub image: Option<Pixels>,
    pub view: Viewport,
    pub failed: bool,
    pub pending_copy: Option<clip::Write>,
    size: (u32, u32),
    fallback: Option<Arc<Pixels>>,
}
impl Viewer {
    pub fn history(id: String, width: u32, height: u32, thumb: Option<Arc<Pixels>>) -> Self {
        Self {
            id,
            photo: None,
            file: None,
            image: None,
            view: Default::default(),
            failed: false,
            pending_copy: None,
            size: (width, height),
            fallback: thumb,
        }
    }
    pub fn task(photo: Photo, file: super::super::planner::Attachment) -> Self {
        Self {
            id: photo.id.clone(),
            photo: Some(photo),
            file: Some(file),
            image: None,
            view: Default::default(),
            failed: false,
            pending_copy: None,
            size: (1, 1),
            fallback: None,
        }
    }
    pub fn fallback_image(&mut self, pixels: Arc<Pixels>) {
        self.size = (pixels.0, pixels.1);
        self.fallback = Some(pixels);
    }
    pub fn loaded(&mut self, bitmap: Result<Pixels, &'static str>) {
        self.failed = bitmap.is_err();
        self.image = bitmap.ok();
        if let Some(pic) = &self.image {
            if self.photo.is_some() {
                self.size = (pic.0, pic.1);
            }
            if self.photo.is_some() && self.fallback.is_none() {
                self.view = Viewport::default();
            } else {
                self.view.replace_pixels();
            }
            self.fallback = None;
        }
    }
    pub fn take_original(&mut self) -> Option<Pixels> {
        if self.photo.is_none() && self.image.as_ref().is_some_and(|p| self.size == (p.0, p.1)) {
            self.image.take()
        } else {
            None
        }
    }
    pub fn tall(&self) -> bool {
        self.size.1 as f32 > self.size.0 as f32 * 2.4
    }
    pub fn wheel(&mut self, x: f32, y: f32, steps: f32, ctrl: bool) {
        if !self.view.area.contains(x, y) {
            return;
        }
        if self.tall() && !ctrl {
            self.view.pan(0., 90. * steps);
        } else {
            self.view
                .zoom(x, y, steps, if self.photo.is_some() { 8. } else { 6. });
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, area: R) {
        let p = ui.p;
        let task = self.photo.is_some();
        let (iw, ih) = (self.size.0.max(1) as f32, self.size.1.max(1) as f32);
        let mut width = (area.w * 0.84).min(area.w - 32.).min(800.).max(128.);
        let mut height = (area.h * 0.84).min(area.h - 80.).min(520.).max(40.);
        let tall = self.tall();
        let fit = ((width - 24.) / iw).min(1.);
        let fit = if tall { fit } else { fit.min(height / ih) };
        width = width.min((iw * fit + 24.).max(248.));
        height = height.min((ih * fit).max(100.));
        let (cx, cy) = area.mid();
        let panel = if task {
            area
        } else {
            r(
                (cx - width / 2.).round(),
                (cy - height / 2. - 28.).round(),
                width,
                height + 56.,
            )
        };
        ui.inputs.areas.clear();
        ui.inputs.edit = None;
        ui.inputs.excerpt = None;
        ui.inputs.max_scroll = 0.;
        ui.inputs.areas.push((Action::ClosePhoto, area));
        if !task {
            ui.c.round_a(
                area,
                0.,
                if p.dark { 0 } else { p.ink },
                if p.dark { 0.46 } else { 0.23 },
            );
            ui.layer(4, panel, 16., p.ink);
        }
        ui.inputs.areas.push((Action::PanelBody, panel));
        let body = if task {
            super::super::attachments::reader_header(
                ui,
                self.file.as_ref().unwrap(),
                area,
                Action::ClosePhoto,
                "",
            )
        } else {
            r(panel.x + 12., panel.y + 44., panel.w - 24., panel.h - 56.)
        };
        let mut end = panel.x + panel.w - 10.;
        let y = panel.y + if task { 11. } else { 4. };
        let ink = if task { 0xffffff } else { p.muted };
        let button = |ui: &mut Ui, end: &mut f32, act: Action, icon: &str, on: bool| {
            *end -= 36.;
            let b = r(*end, y, 36., 36.);
            if on {
                ui.mark(b, act, icon, 17., ink);
            } else {
                let (x, y) = b.mid();
                ui.c.icon(icon, x, y, 17., Some(p.line));
            }
        };
        if !task {
            button(ui, &mut end, Action::ClosePhoto, "close", true);
        }
        if !task {
            button(
                ui,
                &mut end,
                Action::Shots(Gallery::CopyPreview),
                "copy",
                true,
            );
            button(
                ui,
                &mut end,
                Action::Shots(Gallery::ReadPreview),
                "material:document_scanner_outlined",
                self.image.is_some(),
            );
        }
        if !task && self.view.scale > 1.01 {
            if panel.w >= 350. {
                end -= 85.;
                let reset = r(end, y, 84., 36.);
                ui.hit(Action::Shots(Gallery::FitPreview), reset, 9.);
                ui.c.center(
                    reset,
                    "适应窗口",
                    13.,
                    500,
                    if task { ink } else { p.action },
                );
            } else {
                button(
                    ui,
                    &mut end,
                    Action::Shots(Gallery::FitPreview),
                    "material:fit_screen",
                    true,
                );
            }
        }
        if !task {
            ui.c.text(
                r(body.x, y, (end - body.x - 3.).max(1.), 36.),
                &format!("{} × {}", self.size.0, self.size.1),
                12.5,
                400,
                ink,
            );
        }
        if !task {
            ui.c.round(body, 8., p.canvas);
        }
        let ratio = if tall && task {
            body.w / iw
        } else if task {
            (body.w / iw).min(body.h / ih)
        } else {
            fit
        };
        self.view.layout(body, iw * ratio, ih * ratio, tall);
        if let Some(pic) = self.image.as_ref().or_else(|| self.fallback.as_deref()) {
            if !self.view.render(ui, pic, 0, if task { 0. } else { 8. }) {
                self.failed = true;
            }
            let range = self.view.range().1;
            if tall && range > 1. && body.h > 48. {
                let track = body.h - 16.;
                let length = (track * body.h / (body.h + 2. * range)).max(22.);
                let offset = (range - self.view.top) / (2. * range);
                let thumb = r(
                    body.x + body.w - 7.,
                    body.y + 8. + (track - length) * offset,
                    4.,
                    length,
                );
                ui.c.round_a(thumb.inset(-1.), 3., 0xffffff, 0.54);
                ui.c.round_a(thumb, 2., 0x182235, 0.54);
            }
        }
        if self.failed || self.image.is_none() {
            let line = r(body.x, body.y + body.h - 34., body.w, 34.);
            ui.c.round_a(line, 5., p.paper, 0.96);
            let label = if self.failed {
                "无法读取这张图片。"
            } else {
                "正在读取原图"
            };
            ui.c.text(
                r(line.x + 7., line.y, line.w - 65., line.h),
                label,
                12.5,
                400,
                p.muted,
            );
            if self.failed {
                let retry = r(line.x + line.w - 55., line.y, 54., line.h);
                ui.hit(Action::Shots(Gallery::RetryPreview), retry, 7.);
                ui.c.center(retry, "重试", 13., 500, p.action);
            }
        }
    }
}
#[test]
fn downscaled_preview_includes_thin_strokes_and_reuses_a_zoom_level() {
    use super::super::{link::gallery::Apartment, window::font_root};
    let _com = Apartment::new();
    let mut c = crate::graphics::Canvas::new(101, 81, 1., &font_root()).unwrap();
    let mut pixels = vec![255; 606 * 486 * 4];
    for y in 0..486 {
        for x in (0..606).step_by(6) {
            let i = (y * 606 + x) * 4;
            pixels[i..i + 3].fill(0);
        }
    }
    let target = preview_resolution((606, 486), (101., 81.), None);
    assert_eq!(target, (101, 81));
    assert_eq!(
        preview_resolution((606, 486), (106., 85.), Some(target)),
        target
    );
    assert_eq!(
        preview_resolution((606, 486), (600., 481.), Some(target)),
        (606, 486)
    );
    assert!(c.reduced_bitmap((606, 486), &pixels[4..], target).is_none());
    let scaled = c.reduced_bitmap((606, 486), &pixels, target).unwrap();
    c.start(0xffffff);
    c.fitted(&scaled, r(0., 0., 101., 81.));
    assert!(c.finish());
    let p = c.snapshot().unwrap();
    for x in 2..99 {
        let at = (40 * 101 + x) * 4;
        assert!(
            (202..=222).contains(&p[at]),
            "missed stroke at {x}: {}",
            p[at]
        );
        assert_eq!(p[at + 3], 255);
    }
}

#[test]
fn history_thumbnail_to_original_preserves_the_reading_point() {
    let mut p = Viewer::history("document".into(), 600, 2800, None);
    p.view
        .layout(r(40., 90., 360., 480.), 360., 1680., p.tall());
    p.wheel(140., 230., -4., false);
    p.wheel(140., 230., 2., true);
    let before = (p.view.left, p.view.top, p.view.scale);
    p.loaded(Ok(Pixels(60, 280, vec![0; 60 * 280 * 4])));
    assert!(p.take_original().is_none());
    assert_eq!(before, (p.view.left, p.view.top, p.view.scale));
    assert!(p.image.is_some());
}
#[test]
fn tall_preview_starts_at_the_top_and_keeps_the_zoom_anchor() {
    let mut v = Viewport::default();
    v.layout(r(0., 0., 480., 250.), 480., 1800., true);
    assert_eq!(v.top, 775.);
    v.pan(0., -600.);
    let point = 100.;
    let old = point - v.top - v.area.mid().1;
    v.zoom(240., point, 2., 8.);
    assert!(((point - v.top - v.area.mid().1) / v.scale - old).abs() < 0.001);
    v.zoom(240., point, 200., 8.);
    assert_eq!(v.scale, 8.);
    v.reset(true);
    assert_eq!((v.scale, v.top), (1., 775.));
}
