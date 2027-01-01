//! Thumbnail bitmaps are local to the render target. Inactive drafts retain
//! their immutable attachments, never a live render target or worker.
use super::*;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};

#[derive(Default)]
pub(in super::super) struct DraftFiles {
    pub version: u64,
    target: Option<ID2D1RenderTarget>,
    prepared: Vec<(usize, ID2D1Bitmap)>,
}
impl DraftFiles {
    pub fn reset(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.clear_bitmaps();
    }
    pub(in super::super) fn clear_bitmaps(&mut self) {
        self.target = None;
        self.prepared.clear();
    }
}
#[derive(Default)]
pub(super) struct Strip {
    cells: Vec<(usize, R)>,
    loading: Option<R>,
    more: Option<(usize, R)>,
    pub height: f32,
}
impl Strip {
    pub fn layout(c: &mut Canvas, area: R, parts: &[photos::Staged], loading: bool) -> Self {
        if parts.is_empty() && !loading {
            return Self::default();
        }
        let mut strip = Self::default();
        let right = area.x + area.w;
        let end = area.y + area.h;
        let mut x = area.x;
        let mut y = area.y;
        let has_images = parts.iter().any(|p| p.thumb.is_some());
        let full = has_images
            && area.h
                >= if loading || parts.iter().any(|p| p.thumb.is_none()) {
                    130.
                } else {
                    96.
                };
        let thumb = if full { 96. } else { 28. };
        let last_line = end - if full { 102. } else { 0. };
        if loading {
            strip.loading = Some(r(x, y, 54., 28.));
            x += 60.;
        }
        for (i, part) in parts
            .iter()
            .enumerate()
            .filter(|(_, v)| !full || v.thumb.is_none())
        {
            let w = (c.measure(&part.name, 13., 400).ceil() + 66.)
                .min(240.)
                .min(area.w);
            if x > area.x && x + w > right {
                x = area.x;
                y += 34.;
            }
            if y + 28. > last_line {
                break;
            }
            let chip = r(x, y, w, 28.);
            strip.cells.push((i, chip));
            x += w + 6.;
        }
        if full {
            x = area.x;
            y = strip
                .cells
                .last()
                .map_or(area.y + if loading { 34. } else { 0. }, |(_, b)| b.y + 34.);
            let width = 112.;
            for (i, _) in parts.iter().enumerate().filter(|(_, v)| v.thumb.is_some()) {
                if x + width > right {
                    break;
                }
                strip.cells.push((i, r(x, y, width, thumb)));
                x += width + 8.;
            }
        }
        if strip.cells.len() < parts.len() {
            // Reserve the trailing slot before assigning its hit rectangle.
            let w = 54.;
            let mut line = strip.loading.map_or(area.y, |p| p.y);
            if let Some((_, b)) = strip.cells.last() {
                line = line.max(b.y);
            }
            let edge = right - w;
            strip
                .cells
                .retain(|(_, b)| b.y != line || b.x + b.w + 6. <= edge);
            strip.more = Some((parts.len() - strip.cells.len(), r(edge, line, w, 28.)));
        }
        let bottom = strip
            .cells
            .iter()
            .map(|(_, b)| *b)
            .chain(strip.loading)
            .chain(strip.more.map(|v| v.1))
            .fold(area.y, |edge, b| edge.max(b.y + b.h));
        strip.height = bottom - area.y + 6.;
        strip
    }
    pub fn paint(
        &self,
        ui: &mut Ui,
        cache: &mut DraftFiles,
        parts: &[photos::Staged],
        enabled: bool,
    ) {
        let p = ui.p;
        if let Some(b) = self.loading {
            ui.c.center(b, "读取中", 12., 500, p.muted);
        }
        if cache.target.as_ref() != Some(&ui.c.target) {
            cache.clear_bitmaps();
        }
        cache
            .prepared
            .retain(|(i, _)| self.cells.iter().any(|(j, b)| j == i && b.h >= 60.));
        for &(index, b) in &self.cells {
            let part = &parts[index];
            let action = Action::RemoveStaged(cache.version, index);
            let close = if b.h >= 60. {
                ui.c.round(b, 10., p.soft);
                if !cache.prepared.iter().any(|(i, _)| *i == index) {
                    if let Some(img) = part
                        .thumb
                        .as_deref()
                        .and_then(|v| ui.c.bitmap(v.0, v.1, &v.2))
                    {
                        cache.target = Some(ui.c.target.clone());
                        cache.prepared.push((index, img));
                    }
                }
                if let Some((_, bitmap)) = cache.prepared.iter().find(|(i, _)| *i == index) {
                    ui.c.rounded_image(bitmap, b.inset(1.), 9., true);
                } else {
                    ui.c.file_mark(&part.name, b.mid().0, b.mid().1, 30.);
                }
                ui.c.rim(b, 10., p.line, 0.9);
                let close = r(b.x + b.w - 26., b.y + 4., 22., 22.);
                ui.c.round_a(close, 11., 0, 0.64);
                ui.c.icon("close", close.mid().0, close.mid().1, 15., Some(0xffffff));
                close
            } else {
                let name = &part.name;
                ui.c.round(b, 8., p.soft);
                ui.c.rim(b, 8., p.line, 0.7);
                ui.c.material(
                    "insert_drive_file_outlined",
                    b.x + 15.,
                    b.mid().1,
                    16.,
                    p.supporting(),
                );
                ui.c.file_name(
                    r(b.x + 28., b.y, (b.w - 56.).max(1.), b.h),
                    name,
                    13.,
                    400,
                    p.ink,
                );
                let close = r(b.x + b.w - 26., b.y + 2., 24., 24.);
                ui.c.icon(
                    "close",
                    close.mid().0,
                    close.mid().1,
                    15.,
                    Some(p.supporting()),
                );
                close
            };
            if enabled {
                ui.hit(action, close, 9.);
            }
        }
        if let Some((n, b)) = self.more {
            ui.c.round(b, 8., p.soft);
            ui.c.center(b, &format!("+{n}"), 13., 500, p.action);
            if enabled {
                ui.hit(Action::StagedFiles, b, 8.);
            }
        }
        if cache.prepared.is_empty() {
            cache.target = None;
        }
    }
}
