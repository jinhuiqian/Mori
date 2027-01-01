//! Retain geometry in physical desktop coordinates. The preview, clipboard,
//! PNG, OCR and pin actions all read the same composited crop.
use super::*;
mod filter_pixels;
mod text_box;
pub(super) mod rich;
use crate::capture::editor::{mori_capture_dashes_v1, mori_capture_mosaic_v1};
use crate::graphics::Buffer;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
pub const END_TEXT: u32 = WM_APP + 0x760;
pub const FIT_TEXT: u32 = WM_APP + 0x768;
pub const TEXT_WHEEL: u32 = WM_APP + 0x769;
const TEXT_LIMIT: usize = 8192;
const DEFAULT_SIZE: u8 = 29;
struct EditFont(HFONT);
impl Drop for EditFont {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}
mod toolbar;
pub(super) use toolbar::{width_limit, MAX_HEIGHT, SLIDER};
const COLORS: [u32; 6] = [0xef4444, 0xffcf47, 0x34d399, 0x60a5fa, 0xffffff, 0];
pub const NAMES: [&str; 19] = [
    "矩形",
    "圆形",
    "直线",
    "箭头",
    "虚线",
    "画笔",
    "荧光笔",
    "文字",
    "编号",
    "马赛克",
    "模糊",
    "撤销",
    "重做",
    "", // Slot 13 is retired. Saved action IDs keep their original numbering.
    "识别文字",
    "截图翻译",
    "贴图",
    "保存",
    "复制完成",
];
const QR: usize = 37;
#[derive(Default)]
pub struct Editor {
    pub view_offset: Point,
    pub still: bool,
    pub record_only: bool,
    pub motion: bool,
    pub moving_bar: bool,
    toolbar_motion: Vec<(ui::Transition, ui::Transition)>,
    pub countdown: bool,
    pub no_ripples: bool,
    pub available_width: f32,
    pub options_above: bool,
    pub toolbar_scale: f32,
    pub send: Option<String>,
    pub todo: bool,
    pub device: String,
    sizing: bool,
    sized: bool,
    tool: Option<usize>,
    ink: Option<u32>,
    pub(super) styles: settings::EditorStyles,
    weight: Option<u8>,
    font: Option<u8>,
    edit_font: Option<EditFont>,
    rich: Option<rich::Library>,
    wheel_delta: i32,
    handle: Option<i32>,
    edit_drag: Option<text_box::Drag>,
    text_floor: i32,
    placing: Option<(Point, Option<Rect>)>,
    done: Vec<Mark>,
    undo: Vec<Change>,
    undone: Vec<Change>,
    chosen: Option<usize>,
    moving: Option<(usize, Point, Mark)>,
    rewriting: Option<usize>,
    current: Option<Mark>,
    edit: HWND,
    layer: Option<Layer>,
    dirty: bool,
}
struct Layer {
    area: Rect,
    canvas: Canvas,
    background: ID2D1Bitmap,
}
enum Change {
    Remove(usize),
    Insert(usize, Mark),
    Replace(usize, Mark),
}
impl Change {
    fn apply(self, items: &mut Vec<Mark>) -> Change {
        match self {
            Self::Remove(i) => Self::Insert(i, items.remove(i)),
            Self::Insert(i, m) => {
                items.insert(i, m);
                Self::Remove(i)
            }
            Self::Replace(i, m) => Self::Replace(i, std::mem::replace(&mut items[i], m)),
        }
    }
}
#[derive(Clone)]
struct Mark {
    tool: usize,
    ink: u32,
    width: f32,
    dpi: f32,
    font: u8,
    extent: Size,
    auto_width: bool,
    points: Vec<Point>,
    text: String,
    runs: Vec<rich::Run>,
}
fn number_diameter(pen: f32, dpi: f32) -> f32 {
    (24. * dpi + 2. * pen).round().max(14.)
}
fn dot(c: &Canvas, x: f32, y: f32, d: f32, color: u32) {
    c.round(r(x - d / 2., y - d / 2., d, d), d / 2., color)
}
fn arrow(c: &Canvas, a: (f32, f32), b: (f32, f32), pen: f32, color: u32) {
    let t = (a.1 - b.1).atan2(a.0 - b.0);
    let len = (a.0 - b.0).hypot(a.1 - b.1).min(7. + pen * 2.);
    c.stroke(a, b, pen, color);
    for v in [t - 0.55, t + 0.55] {
        c.stroke(b, (b.0 + len * v.cos(), b.1 + len * v.sin()), pen, color)
    }
}
fn dashes(c: &Canvas, a: (f32, f32), b: (f32, f32), pen: f32, color: u32) {
    let mut buf = vec![0f32; ((a.0 - b.0).hypot(a.1 - b.1) / 4. + 2.).min(8192.) as usize * 4];
    let n = unsafe {
        mori_capture_dashes_v1(
            a.0 as f64,
            a.1 as f64,
            b.0 as f64,
            b.1 as f64,
            pen as f64,
            buf.as_mut_ptr(),
            buf.len(),
        )
    };
    for p in buf[..n.max(0) as usize].chunks_exact(4) {
        c.stroke((p[0], p[1]), (p[2], p[3]), pen, color)
    }
}
impl Editor {
    pub(super) fn restore_styles(&mut self, styles: settings::EditorStyles) {
        if !self.record_only {
            self.styles = styles;
            self.use_tool(styles.active);
        }
    }
    fn use_tool(&mut self, tool: Option<usize>) {
        self.tool = tool;
        self.chosen = None;
        self.wheel_delta = 0;
        if let Some(i) = tool {
            let style = self.styles.tools[i];
            self.ink = Some(style.ink);
            self.weight = Some(style.width);
            self.font = Some(style.font);
        }
    }
    fn select_tool(&mut self, tool: Option<usize>) {
        self.styles.select(tool);
        self.use_tool(tool);
    }
    fn color(&self) -> u32 {
        self.ink.unwrap_or(COLORS[0])
    }
    fn weight(&self) -> u8 {
        self.weight.unwrap_or(3)
    }
    fn font(&self) -> u8 {
        self.font.unwrap_or(DEFAULT_SIZE)
    }
    fn apply_style(&mut self, ink: bool) {
        let font = self.font();
        let weight = self.weight();
        let tool = self.tool;
        let color = self.color();
        if let Some(i) = tool {
            self.styles.select(tool);
            self.styles.tools[i] = settings::ToolStyle {
                ink: color,
                width: weight,
                font,
            };
        }
        let update = |mark: &mut Mark| {
            if Some(mark.tool) != tool {
                return false;
            }
            if mark.tool == 7 {
                return mark.restyle(ink.then_some(color), (!ink).then_some(font));
            }
            if ink {
                if mark.ink == color || matches!(mark.tool, 9 | 10) {
                    return false;
                }
                mark.ink = color;
            } else {
                let new = weight as f32 * mark.dpi;
                if mark.width == new {
                    return false;
                }
                mark.width = new;
            }
            true
        };
        if let Some(m) = &mut self.current {
            if m.tool == 7 && self.rich.is_some() && !self.edit.is_null() {
                let (rgb, px) = (ink.then_some(color), (!ink).then_some(font));
                m.restyle(rgb, px);
                unsafe {
                    rich::apply(self.edit, rgb, px);
                }
                self.dirty = true;
                return;
            }
            if update(m) {
                self.dirty = true;
                if !self.edit.is_null() {
                    unsafe {
                        if !ink {
                            self.set_edit_font();
                        }
                        InvalidateRect(self.edit, null(), 1);
                    }
                }
            }
        } else if let Some(i) = self.chosen {
            if let Some(m) = self.done.get_mut(i) {
                let old = m.clone();
                if update(m) {
                    if m.tool == 7 && !ink {
                        m.fit_export(self.layer.as_ref());
                    }
                    if self.sizing && self.sized {
                        self.dirty = true;
                    } else {
                        self.sized = self.sizing;
                        self.change(Change::Replace(i, old));
                    }
                }
            }
        }
    }
    fn adjust(&mut self, steps: i32) {
        if self.tool == Some(7) {
            let from = self.display_font().unwrap_or_else(|| self.font());
            self.font = Some((from as i32 + 2 * steps).clamp(12, 96) as u8)
        } else {
            self.weight = Some((self.weight() as i32 + steps).clamp(1, 10) as u8)
        }
        self.apply_style(false)
    }
    pub fn wheel(&mut self, delta: i16) -> bool {
        if self.record_only || self.tool.is_none() || self.drawing() {
            return false;
        }
        self.wheel_delta += delta as i32;
        let steps = self.wheel_delta / 120;
        self.wheel_delta %= 120;
        if steps != 0 {
            self.adjust(steps);
        }
        true
    }
    fn record_button(&self, i: usize) -> R {
        let width = self.bar_width();
        let (time, click) = if width >= 372. {
            (47., 58.)
        } else {
            (30.5, 30.5)
        };
        let start = 8. + time + 5. + click + 15.;
        let close = width - 44.;
        let option = (close - 4. - start - 6.) * 0.5;
        match i {
            32 => r(8., 7., time, 34.),
            33 => r(8. + time + 5., 7., click, 34.),
            34 => r(start, 6., option, 36.),
            35 => r(start + option + 6., 6., option, 36.),
            36 => r(close, 6., 36., 36.),
            _ => R::default(),
        }
    }
    pub fn selected(&self) -> bool {
        self.tool.is_some()
    }
    pub fn can_nudge(&self) -> bool {
        self.chosen.is_none()
            && self.moving.is_none()
            && self.current.is_none()
            && self.edit.is_null()
    }
    pub fn quick_tool(&mut self, key: u16) -> bool {
        if self.record_only || self.drawing() || !self.edit.is_null() {
            return false;
        }
        let tool = match key {
            VK_0 => None,
            VK_1 => Some(0),
            VK_2 => Some(3),
            VK_3 => Some(5),
            VK_4 => Some(7),
            VK_5 => Some(9),
            VK_6 => Some(8),
            _ => return false,
        };
        self.select_tool(tool);
        true
    }
    pub fn cancel_edit(&mut self) -> bool {
        if self.placing.take().is_some() || unsafe { self.end_resize(true) } {
            return true;
        }
        if !self.edit.is_null() {
            return false;
        }
        self.handle = None;
        if let Some((i, _, prior)) = self.moving.take() {
            if prior.tool == 7 {
                self.font = Some(prior.font);
            }
            self.done[i] = prior;
            self.dirty = true;
            return true;
        }
        if self.current.take().is_some() {
            self.dirty = true;
            return true;
        }
        self.chosen.take().is_some()
    }
    pub fn drawing(&self) -> bool {
        self.placing.is_some()
            || self.edit_drag.is_some()
            || self.moving.is_some()
            || self.current.is_some() && self.edit.is_null()
    }
    fn available(&self, i: usize) -> bool {
        match i {
            29..=31 => !self.still && !self.has_marks(),
            11 => !self.undo.is_empty(),
            12 => !self.undone.is_empty(),
            13 => false,
            19..=24 => !matches!(self.tool, Some(9 | 10)),
            38 => self.send.is_some(),
            39 => self.todo,
            _ => true,
        }
    }
    pub fn bar(&mut self, c: &mut Canvas, hot: Option<usize>) {
        use crate::graphics::blend;
        let font = if self.tool == Some(7) {
            self.display_font()
        } else {
            None
        };
        c.start_transparent();
        c.set_text_scale(if self.record_only {
            1.
        } else {
            self.toolbar_scale.max(1.)
        });
        self.moving_bar = false;
        let now = std::time::Instant::now();
        let mut frames = [(0., 0.); 47];
        if self.motion {
            self.toolbar_motion
                .resize_with(frames.len(), Default::default);
        }
        for (i, amounts) in frames.iter_mut().enumerate() {
            let hover = f32::from(u8::from(hot == Some(i)));
            let chosen = if self.record_only {
                (i == 32 && self.countdown) || (i == 33 && !self.no_ripples)
            } else if (19..=24).contains(&i) {
                COLORS[i - 19] == self.color()
            } else {
                (i <= 10 && self.tool == Some(i))
                    || ((40..=46).contains(&i) && self.tool == Some(i - 40))
            };
            let selected = f32::from(u8::from(chosen));
            if self.motion {
                let (hh, ss) = &mut self.toolbar_motion[i];
                let (h, h_active) = hh.frame(hover, now, true, 130.);
                let (s, s_active) = ss.frame(
                    selected,
                    now,
                    true,
                    if (19..=24).contains(&i) { 120. } else { 130. },
                );
                self.moving_bar |= h_active || s_active;
                *amounts = (h, s)
            } else {
                *amounts = (hover, selected);
            }
        }
        if self.record_only {
            let width = self.bar_width();
            let bg = r(0., 0., width, 48.);
            c.round(bg, 13., 0x14151b);
            c.rim(bg, 13., 0xffffff, 0.14);
            c.rect(r(self.record_button(34).x - 8., 14., 1., 20.), 0x303138);
            for i in 32..37 {
                let b = self.record_button(i);
                let (hover, selected) = frames[i];
                if i <= 33 {
                    c.round(b, 8., blend(0x222329, 0x223042, selected));
                    c.rim(b, 8., blend(0x383940, 0x4373ac, selected), 1.);
                    let label = if i == 32 { "3s" } else { "波纹" };
                    let tw = if width >= 372. {
                        c.measure(label, 11.5, 600)
                    } else {
                        0.
                    };
                    let x = b.mid().0 - if tw > 0. { tw * 0.5 + 2. } else { 0. };
                    c.material(
                        if i == 32 {
                            "timer_outlined"
                        } else {
                            "ads_click_rounded"
                        },
                        x,
                        24.,
                        14.5,
                        blend(0xa6a7aa, 0x93c5fd, selected),
                    );
                    if tw > 0. {
                        c.text(
                            r(x + 11.25, 7., tw + 1., 34.),
                            label,
                            11.5,
                            600,
                            blend(0xb9b9bd, 0xe0f2fe, selected),
                        );
                    }
                } else if i == 36 {
                    c.icon("close", b.mid().0, 24., 18., Some(0xcbd5e1));
                } else {
                    let gif = i == 35;
                    let ink = if gif { 0x7af0c3 } else { 0xffffff };
                    let label = match (gif, width < 270.) {
                        (true, true) => "GIF",
                        (true, false) => "录 GIF",
                        (false, true) => "MP4",
                        _ => "录 MP4",
                    };
                    let (x, y) = b.mid();
                    c.round(b, 9., if gif { 0x153c37 } else { 0xcd2f43 });
                    let text = c.measure(label, 13., 600);
                    let art = if width >= 298. { 23. } else { 0. };
                    let scale = ((b.w - 10.) / (text + art)).clamp(0.4, 1.);
                    let left = x - (text + art) * 0.5 * scale;
                    if art > 0. {
                        c.material(
                            if gif {
                                "gif_box_outlined"
                            } else {
                                "videocam_rounded"
                            },
                            left + 8.5 * scale,
                            y,
                            17. * scale,
                            ink,
                        );
                    }
                    c.text(
                        r(left + art * scale, b.y, text * scale + 0.75, b.h),
                        label,
                        13. * scale,
                        600,
                        ink,
                    );
                }
                if hover > 0. {
                    c.round_a(b, 8., 0xffffff, hover * 0.09);
                }
            }
        } else {
            self.toolbar().paint(self, c, &frames, font)
        }
    }
    pub fn press(&mut self, i: usize) -> Option<usize> {
        if self.record_only {
            match i {
                32 => self.countdown = !self.countdown,
                33 => self.no_ripples = !self.no_ripples,
                34 => return Some(31),
                35 => return Some(32),
                36 => return Some(10),
                _ => {}
            }
            return None;
        }
        match i {
            0..=10 => {
                self.select_tool((self.tool != Some(i)).then_some(i));
            }
            11 | 12 => {
                if self.current.is_none() && self.moving.is_none() {
                    let (from, to) = if i == 11 {
                        (&mut self.undo, &mut self.undone)
                    } else {
                        (&mut self.undone, &mut self.undo)
                    };
                    if let Some(cmd) = from.pop() {
                        to.push(cmd.apply(&mut self.done));
                        self.renumber();
                        self.chosen = None;
                        self.dirty = true;
                        if self.done.is_empty() {
                            self.layer = None
                        }
                    }
                }
            }
            QR => return Some(15),
            14..=18 => return Some([2, 11, 4, 3, 1][i - 14]),
            29..=31 if self.available(i) => return Some(i + 1),
            19..=24 => {
                self.ink = Some(COLORS[i - 19]);
                self.apply_style(true);
            }
            toolbar::RESET => self.reset_style(),
            38 | 39 if self.available(i) => return Some(i - 15),
            40..=46 => self.select_tool(Some(i - 40)),
            _ => {}
        }
        None
    }
    fn change(&mut self, action: Change) {
        self.undo.push(action);
        if self.undo.len() > 256 {
            self.undo.remove(0);
        }
        self.undone.clear();
        self.dirty = true;
    }
    // The cursor and the subsequent press must agree on text resize handles.
    pub(super) fn text_handle(&self, p: Point) -> Option<i32> {
        let m = if self.edit.is_null() {
            self.done.get(self.chosen?)?
        } else {
            self.current.as_ref()?
        };
        if m.tool != 7 {
            return None;
        }
        let b = m.bounds();
        let [edge, ..] = crate::capture::editor::calculate(
            0,
            &[
                b.left as f64,
                b.top as f64,
                b.right as f64,
                b.bottom as f64,
                p.x as f64,
                p.y as f64,
                6. * m.dpi as f64,
            ],
        )?;
        let edge = (0.0..8.).contains(&edge).then_some(edge as i32)?;
        // Leave vertical resizing on the two centre grips. The rest of the
        // top/bottom rail moves the live box without ending text selection.
        let handle = (8. * m.dpi).ceil() as i32;
        if !self.edit.is_null() && matches!(edge, 1 | 5)
            && (p.x - (b.left + b.right) / 2).abs() > handle
        {
            return Some(text_box::MOVE);
        }
        Some(edge)
    }
    pub(super) fn pointer(&self, p: Point, can_move: bool) -> *const u16 {
        if self.tool.is_none() {
            return if can_move { IDC_SIZEALL } else { IDC_ARROW };
        }
        // Avoid scanning freehand strokes on every mouse move. Text boxes
        // have constant-time bounds and can be dragged even in text mode.
        if self.tool == Some(7) {
            if self.done.iter().rev().any(|m| m.tool == 7 && m.hit(p)) {
                IDC_SIZEALL
            } else {
                IDC_IBEAM
            }
        } else {
            IDC_CROSS
        }
    }
    pub fn grab(&mut self, p: Point) -> bool {
        self.handle = None;
        if let (Some(i), Some(h)) = (self.chosen, self.text_handle(p)) {
            self.handle = Some(h);
            self.moving = Some((i, p, self.done[i].clone()));
            return true;
        }
        self.chosen = self
            .done
            .iter()
            .rposition(|m| self.tool.is_none_or(|tool| tool == m.tool) && m.hit(p));
        if let Some(i) = self.chosen {
            let m = &self.done[i];
            if m.tool == 7 {
                self.tool = Some(7);
                self.font = Some(m.font);
            }
            self.ink = Some(m.ink);
            self.weight = Some((m.width / m.dpi).round().clamp(1., 10.) as u8);
            self.moving = Some((i, p, m.clone()));
            true
        } else {
            false
        }
    }
    fn renumber(&mut self) {
        for (index, mark) in self.done.iter_mut().filter(|m| m.tool == 8).enumerate() {
            if mark.text.parse::<usize>().ok() != Some(index + 1) {
                mark.text = (index + 1).to_string();
            }
        }
    }
    pub fn delete_mark(&mut self) {
        if self.current.is_some() || self.moving.is_some() {
            return;
        }
        if let Some(i) = self.chosen.take() {
            self.handle = None;
            let m = self.done.remove(i);
            if m.tool == 8 {
                self.renumber();
            }
            self.change(Change::Insert(i, m))
        }
    }
    pub unsafe fn rewrite(&mut self, w: HWND, p: Point, b: Rect, dpi: f32) -> bool {
        let Some(i) = self.done.iter().rposition(|m| m.hit(p)) else {
            return false;
        };
        if self.done[i].tool != 7 {
            return true;
        }
        let old = self.done[i].clone();
        self.tool = Some(7);
        self.font = Some(old.font);
        self.ink = Some(old.ink);
        if self.open_text(w, b, old, dpi) {
            self.rewriting = Some(i);
            self.chosen = None;
            self.caret_at(p);
        }
        true
    }
    unsafe fn set_edit_font(&mut self) {
        let Some(mark) = self.current.as_ref() else {
            return;
        };
        let font = CreateFontW(
            -(mark.font as i32),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        if !font.is_null() {
            SendMessageW(self.edit, WM_SETFONT, font as usize, 1);
            self.edit_font = Some(EditFont(font));
        }
        PostMessageW(GetParent(self.edit), FIT_TEXT, self.edit as usize, 0);
    }
    unsafe fn open_text(&mut self, w: HWND, b: Rect, mut m: Mark, dpi: f32) -> bool {
        if !self.edit.is_null() || w.is_null() {
            return false;
        }
        let screen = self.view_offset;
        let mut client: RECT = zeroed();
        if GetClientRect(w, &mut client) == 0 {
            return false;
        }
        let edge = (
            b.right.min(screen.x + client.right),
            b.bottom.min(screen.y + client.bottom),
        );
        let left = b.left.max(screen.x);
        let top = b.top.max(screen.y);
        if edge.0 - left < 18 || edge.1 - top < 18 {
            return false;
        }
        let fresh = m.extent.w == 0;
        let p = m.points[0];
        // The click is the start of the first line, not the centre of a
        // fixed-width textbox. Only shift left to keep a useful writing area.
        let room = edge.0 - left;
        let width = if fresh {
            let preferred = (260. * dpi).round() as i32;
            let minimum = (m.font as i32 * 4).max(72).min(preferred);
            (edge.0 - p.x).clamp(minimum, preferred)
        } else {
            m.extent.w
        }
        .clamp(18, room);
        let height = m
            .extent
            .h
            .max((m.font as f32 * 1.45) as i32 + 8)
            .min(edge.1 - top);
        m.points[0] = Point {
            x: p.x.clamp(left, edge.0 - width),
            y: (p.y - if fresh { height / 2 } else { 0 }).clamp(top, edge.1 - height),
        };
        m.extent = Size {
            w: width,
            h: height,
        };
        m.dpi = dpi;
        self.rich = rich::Library::load();
        let (class, extra) = if self.rich.is_some() {
            (
                "RICHEDIT50W",
                windows::Win32::UI::Controls::RichEdit::ES_NOOLEDRAGDROP,
            )
        } else {
            ("EDIT", 0)
        };
        self.edit = CreateWindowExW(
            if self.rich.is_some() {
                WS_EX_TRANSPARENT
            } else {
                0
            },
            wide(class).as_ptr(),
            null(),
            WS_CHILD
                | extra
                | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32,
            m.points[0].x - screen.x,
            m.points[0].y - screen.y,
            width,
            height,
            w,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if self.edit.is_null() {
            return false;
        }
        self.text_floor = if fresh { 0 } else { height };
        self.wheel_delta = 0;
        self.current = Some(m);
        SetWindowSubclass(
            self.edit,
            Some(edit_proc),
            100,
            self.rich.is_some() as usize,
        );
        SendMessageW(self.edit, EM_LIMITTEXT, TEXT_LIMIT, 0);
        self.set_edit_font();
        let current = self.current.as_ref().unwrap();
        if self.rich.is_some() {
            rich::initialize(self.edit, current);
        } else {
            let text = current.text.replace('\n', "\r\n");
            SetWindowTextW(self.edit, wide(&text).as_ptr());
        }
        // Do not expose the default opaque control before font, spans
        // and selection have been restored.
        ShowWindow(self.edit, SW_SHOWNA);
        SetFocus(self.edit);
        self.dirty = true;
        true
    }
    pub unsafe fn fit_text(&mut self, area: Rect) {
        let Some(m) = self.current.as_mut().filter(|m| m.tool == 7) else {
            return;
        };
        if self.edit.is_null() {
            return;
        }
        let mut client: RECT = zeroed();
        if GetClientRect(GetParent(self.edit), &mut client) == 0 {
            return;
        }
        let top = area.top.max(self.view_offset.y);
        let bottom = area.bottom.min(self.view_offset.y + client.bottom);
        if bottom <= top {
            return;
        }
        let previous_width = m.extent.w;
        let room = area.right.min(self.view_offset.x + client.right) - m.points[0].x;
        let rows = text_box::wrap_lines(self.edit, m, room);
        let fitted = if self.rich.is_some() {
            rich::measured_height(self.edit)
        } else {
            None
        };
        let height = fitted
            .unwrap_or((m.font as f32 * 1.43).ceil() as i32 * rows + 10)
            .max(if self.text_floor == 0 { 40 } else { self.text_floor })
            .min(bottom - top);
        let y = m.points[0].y.clamp(top, bottom - height);
        if m.extent.h == height && m.points[0].y == y && previous_width == m.extent.w {
            return;
        }
        let old = m.points[0];
        let pad = (6. * m.dpi).ceil() as i32 + 2;
        let dirty = RECT {
            left: old.x - self.view_offset.x - pad,
            top: old.y.min(y) - self.view_offset.y - pad,
            right: old.x + m.extent.w - self.view_offset.x + pad,
            bottom: (old.y + m.extent.h).max(y + height) - self.view_offset.y + pad,
        };
        m.extent.h = height;
        m.points[0].y = y;
        SetWindowPos(
            self.edit,
            null_mut(),
            m.points[0].x - self.view_offset.x,
            m.points[0].y - self.view_offset.y,
            m.extent.w,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        InvalidateRect(GetParent(self.edit), &dirty, 0);
    }
    pub unsafe fn edit_color(&self, dc: HDC) -> isize {
        let color = self.current.as_ref().map_or(0xffffff, |m| m.ink);
        SetTextColor(dc, bgr(color));
        if self.rich.is_some() {
            SetBkMode(dc, TRANSPARENT as i32);
            return GetStockObject(NULL_BRUSH) as isize;
        }
        // Classic EDIT is only used if Msftedit.dll could not be loaded.
        let light = ((color >> 16) & 255) * 299 + ((color >> 8) & 255) * 587 + (color & 255) * 114;
        let bg = bgr(if light < 145000 { 0xf8fafc } else { 0x475569 });
        SetBkColor(dc, bg);
        SetDCBrushColor(dc, bg);
        GetStockObject(DC_BRUSH) as isize
    }
    pub unsafe fn guide(&self, dc: HDC) {
        // Guides are drawn on the interactive surface only, never exported.
        if let Some((_, Some(b))) = self.placing {
            let border = RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom };
            let prior = SetDCBrushColor(dc, bgr(0x5088df));
            FrameRect(dc, &border, GetStockObject(DC_BRUSH) as _);
            SetDCBrushColor(dc, prior);
            return;
        }
        let active = !self.edit.is_null();
        let Some(m) = (if active {
            self.current.as_ref()
        } else {
            self.chosen.and_then(|i| self.done.get(i))
        }) else {
            return;
        };
        let mut b = m.bounds();
        if m.tool == 7 {
            b.left -= 2;
            b.right += 2;
            b.top -= 2;
            b.bottom += 2;
            let frame = RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom };
            let prior = SetDCBrushColor(dc, bgr(0x5088df));
            FrameRect(dc, &frame, GetStockObject(DC_BRUSH) as _);
            SetDCBrushColor(dc, prior);
            let dx = ((b.right - b.left) / 2).max(1);
            let dy = ((b.bottom - b.top) / 2).max(1);
            let d = (3. * m.dpi).round() as i32;
            let brush = CreateSolidBrush(bgr(0x2866d6));
            for x in [b.left, b.left + dx, b.right] {
                for y in [b.top, b.top + dy, b.bottom] {
                    if x == b.left + dx && y == b.top + dy {
                        continue;
                    }
                    let r = RECT {
                        left: x - d,
                        top: y - d,
                        right: x + d + 1,
                        bottom: y + d + 1,
                    };
                    FillRect(dc, &r, GetStockObject(WHITE_BRUSH) as _);
                    FrameRect(dc, &r, brush);
                }
            }
            DeleteObject(brush);
            return;
        }
        DrawFocusRect(
            dc,
            &RECT {
                left: b.left - 4,
                top: b.top - 4,
                right: b.right + 5,
                bottom: b.bottom + 5,
            },
        );
    }
    pub unsafe fn begin(&mut self, w: HWND, p: Point, b: Rect, dpi: f32) -> bool {
        self.chosen = None;
        let Some(tool) = self.tool else { return false };
        let pen = self.weight() as f32 * dpi;
        let mut mark = Mark {
            tool,
            ink: self.color(),
            width: pen,
            dpi,
            font: self.font(),
            extent: Size::default(),
            auto_width: tool == 7,
            points: vec![p],
            text: String::new(),
            runs: Vec::new(),
        };
        if tool == 8 {
            mark.text = (self.done.iter().filter(|v| v.tool == 8).count() + 1).to_string();
            let half = (number_diameter(pen, dpi) / 2.).ceil() as i32;
            let fit = |v: i32, low: i32, high: i32| {
                if high - low >= 2 * half {
                    v.clamp(low + half, high - half)
                } else {
                    low + (high - low) / 2
                }
            };
            mark.points[0] = Point {
                x: fit(p.x, b.left, b.right),
                y: fit(p.y, b.top, b.bottom),
            };
        }
        if tool == 7 {
            if let Some((_, Some(bounds))) = self.placing.take() {
                mark.points[0] = Point { x: bounds.left, y: bounds.top };
                mark.extent = Size {
                    w: bounds.right - bounds.left,
                    h: bounds.bottom - bounds.top,
                };
                mark.auto_width = false;
            }
            return self.open_text(w, b, mark, dpi);
        }
        self.current = Some(mark);
        self.dirty = true;
        true
    }
    pub fn update(&mut self, p: Point, b: Rect) {
        if self.edit_drag.is_some() {
            unsafe { self.resize_input(p, b) };
            return;
        }
        if let Some((i, at, original)) = &self.moving {
            let bounds = original.bounds();
            if let Some(h) = self.handle {
                self.resize_mark(*i, h, *at, p, b);
                return;
            }
            let dx = (p.x - at.x).clamp(
                (b.left - bounds.left).min(0),
                (b.right - bounds.right).max(0),
            );
            let dy = (p.y - at.y).clamp(
                (b.top - bounds.top).min(0),
                (b.bottom - bounds.bottom).max(0),
            );
            for (v, from) in self.done[*i].points.iter_mut().zip(&original.points) {
                v.x = from.x + dx;
                v.y = from.y + dy
            }
            self.dirty = true;
            return;
        }
        let Some(m) = self.current.as_mut() else {
            return;
        };
        if m.tool == 7 || m.tool == 8 {
            return;
        }
        let p = Point {
            x: p.x.clamp(b.left, b.right),
            y: p.y.clamp(b.top, b.bottom),
        };
        if m.points.last() == Some(&p) {
            return;
        }
        if !matches!(m.tool, 5 | 6 | 9) {
            m.points.truncate(1)
        }
        if m.points.len() < 12000 {
            m.points.push(p);
            self.dirty = true
        }
    }
    pub fn finish(&mut self) {
        if unsafe { self.end_resize(false) } {
            return;
        }
        if let Some((i, _, old)) = self.moving.take() {
            self.handle = None;
            if self.done[i].points != old.points
                || self.done[i].extent != old.extent
                || self.done[i].font != old.font
            {
                self.change(Change::Replace(i, old))
            }
            return;
        }
        if let Some(m) = self.current.take() {
            if m.points.len() > 1 || matches!(m.tool, 5 | 6 | 8 | 9) || !m.text.is_empty() {
                self.change(Change::Remove(self.done.len()));
                self.done.push(m);
            }
            self.dirty = true;
        }
    }
    pub unsafe fn finish_text(&mut self, save: bool) {
        if self.edit.is_null() {
            return;
        }
        self.end_resize(!save);
        let edit = std::mem::replace(&mut self.edit, null_mut());
        if save && self.rich.is_some() {
            if let Some(m) = self.current.as_mut() {
                rich::commit(edit, m)
            }
        } else if save {
            let mut buf = vec![0u16; TEXT_LIMIT + 1];
            let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
            if let Some(m) = self.current.as_mut() {
                m.text = String::from_utf16_lossy(&buf[..n as usize])
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
            }
        }
        if save {
            if let Some(m) = self.current.as_mut() {
                m.fit_export(self.layer.as_ref());
            }
        }
        DestroyWindow(edit);
        self.edit_font = None;
        self.rich = None;
        let next = self
            .current
            .take()
            .filter(|m| save && !m.text.trim().is_empty());
        if let Some(i) = self.rewriting.take() {
            if let Some(m) = next {
                let old = &self.done[i];
                if old.points != m.points || old.extent != m.extent
                    || old.runs != m.runs
                    || (old.text.as_str(), old.font, old.ink) != (m.text.as_str(), m.font, m.ink)
                {
                    let old = std::mem::replace(&mut self.done[i], m);
                    self.change(Change::Replace(i, old));
                }
                self.chosen = Some(i);
            } else if save {
                // Confirming an emptied annotation removes it as one undoable
                // edit. Escape still restores the exact previous annotation.
                let old = self.done.remove(i);
                self.change(Change::Insert(i, old));
                self.chosen = None;
            }
        } else if let Some(m) = next {
            let i = self.done.len();
            self.done.push(m);
            self.change(Change::Remove(i));
            self.chosen = Some(i);
        }
        self.dirty = true;
    }
    pub fn editing(&self) -> HWND {
        self.edit
    }
    pub fn has_marks(&self) -> bool {
        !self.done.is_empty() || self.current.is_some()
    }
    pub fn render(&mut self, area: Rect, w: i32, source: &mut Buffer) -> Option<&mut Canvas> {
        if !self.has_marks() {
            self.layer = None;
            return None;
        }
        if self.layer.as_ref().is_none_or(|l| l.area != area) {
            self.layer = None;
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
                return None;
            }
            let canvas = Canvas::new(width, height, 1., &font_root()).ok()?;
            if area.left < 0 || area.top < 0 || area.right > w {
                return None;
            }
            let at = (area.top as usize)
                .checked_mul(w as usize)?
                .checked_add(area.left as usize)?
                .checked_mul(4)?;
            let background = canvas.bitmap_rows(
                width as u32,
                height as u32,
                w as u32,
                source.pixels().get(at..)?,
            )?;
            self.layer = Some(Layer {
                area,
                canvas,
                background,
            });
            self.dirty = true
        }
        let layer = self.layer.as_mut()?;
        if self.dirty {
            let c = &mut layer.canvas;
            let (cw, ch) = c.size();
            let bounds = r(0., 0., cw as f32, ch as f32);
            c.start(0);
            c.fitted(&layer.background, bounds);
            let mut drawing = true;
            for (i, mark) in self
                .done
                .iter()
                .enumerate()
                .filter(|(i, _)| self.rewriting != Some(*i))
                .chain(self.current.iter().map(|m| (usize::MAX, m)))
            {
                if i == usize::MAX && mark.tool == 7 {
                    continue;
                }
                if matches!(mark.tool, 9 | 10) {
                    // EndDraw completes the current composition. Several masks
                    // in sequence share this exact buffer, including prior ink.
                    if drawing && !c.finish() {
                        self.layer = None;
                        return None;
                    }
                    drawing = false;
                    mark.filter_pixels(area, c.snapshot()?)?;
                } else {
                    if !drawing {
                        let base = c.committed_bitmap()?;
                        c.start(0);
                        c.fitted(&base, bounds);
                        drawing = true;
                    }
                    mark.draw(c, area)?;
                }
            }
            if drawing && !c.finish() {
                self.layer = None;
                return None;
            }
            self.dirty = false
        }
        Some(&mut self.layer.as_mut()?.canvas)
    }
}
unsafe extern "system" fn edit_proc(
    w: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    rich: usize,
) -> isize {
    if msg == WM_MOUSEWHEEL {
        let mut rect: RECT = zeroed();
        let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
        if GetWindowRect(w, &mut rect) == 0
            || x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom
        {
            return DefSubclassProc(w, msg, wp, lp);
        }
        // Use the same per-selection font control as the size slider.
        // Keep native scrolling if content has overflowed the capture.
        let mut info: SCROLLINFO = zeroed();
        info.cbSize = size_of::<SCROLLINFO>() as u32;
        info.fMask = SIF_PAGE | SIF_RANGE;
        if GetScrollInfo(w, SB_VERT, &mut info) == 0 || info.nPage == 0
            || info.nMax - info.nMin + 1 <= info.nPage as i32
        {
            PostMessageW(GetParent(w), TEXT_WHEEL, w as usize, (wp >> 16) as i16 as isize);
            return 0;
        }
    }
    if msg == WM_NCHITTEST {
        // Give the parent a narrow inner rim as well as the visible outer
        // grips. The rest of the child remains available for caret selection.
        let mut b: RECT = zeroed();
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        if GetWindowRect(w, &mut b) != 0
            && (x < b.left + 2 || x >= b.right - 2 || y < b.top + 2 || y >= b.bottom - 2)
        {
            return HTTRANSPARENT as isize;
        }
    }
    if rich != 0 {
        if msg == WM_PASTE
            || msg == WM_KEYDOWN
                && ((wp as u16 == VK_V && GetKeyState(VK_CONTROL as i32) < 0)
                    || (wp as u16 == VK_INSERT && GetKeyState(VK_SHIFT as i32) < 0))
        {
            rich::paste(w);
            return 0;
        }
        if msg == WM_CHAR && wp == 22 {
            return 0;
        }
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(w, Some(edit_proc), id);
    }
    if msg == WM_CHAR && (wp == 27 || wp == 10 || wp == 13 && GetKeyState(VK_CONTROL as i32) < 0) {
        return 0;
    }
    if msg == WM_GETDLGCODE {
        return (DLGC_WANTALLKEYS | DLGC_WANTARROWS | DLGC_WANTCHARS) as isize;
    }
    if msg == WM_KEYDOWN
        && (wp as u16 == VK_ESCAPE || wp as u16 == VK_RETURN && GetKeyState(VK_CONTROL as i32) < 0)
    {
        if lp & (1 << 30) != 0 {
            return 0;
        }
        use windows_sys::Win32::UI::Input::Ime::*;
        let context = ImmGetContext(w);
        if !context.is_null() {
            let composing = ImmGetCompositionStringW(context, GCS_COMPSTR, null_mut(), 0) > 0;
            ImmReleaseContext(w, context);
            if composing {
                return DefSubclassProc(w, msg, wp, lp);
            }
        }
        PostMessageW(
            GetParent(w),
            END_TEXT,
            w as usize,
            (wp as u16 == VK_RETURN) as isize,
        );
        return 0;
    }
    let result = DefSubclassProc(w, msg, wp, lp);
    // Selection-only changes do not emit EN_CHANGE. Ask the picker to
    // invalidate the toolbar once, after RichEdit has adjusted its range.
    if rich != 0 && matches!(msg, WM_LBUTTONUP | WM_KEYUP) && IsWindow(w) != 0 {
        PostMessageW(GetParent(w), FIT_TEXT, w as usize, 1);
    }
    result
}

impl Mark {
    fn bounds(&self) -> Rect {
        let a = self.points[0];
        let mut b = Rect {
            left: a.x,
            top: a.y,
            right: a.x,
            bottom: a.y,
        };
        for p in &self.points {
            b.left = b.left.min(p.x);
            b.right = b.right.max(p.x);
            b.top = b.top.min(p.y);
            b.bottom = b.bottom.max(p.y)
        }
        match self.tool {
            7 => {
                b.right += self.extent.w;
                b.bottom += self.extent.h;
            }
            8 => {
                let d = (number_diameter(self.width, self.dpi) * 0.5).ceil() as i32;
                b.left -= d;
                b.top -= d;
                b.right += d;
                b.bottom += d
            }
            _ => {}
        }
        b
    }
    fn hit(&self, p: Point) -> bool {
        let b = self.bounds();
        let d = if matches!(self.tool, 9 | 6) {
            (self.width * 4.).max(10.) as i32
        } else {
            6 + self.width as i32 / 2
        };
        if p.x < b.left - d || p.y < b.top - d || p.x > b.right + d || p.y > b.bottom + d {
            return false;
        }
        match self.tool {
            0 => {
                (p.x - b.left)
                    .abs()
                    .min((p.x - b.right).abs())
                    .min((p.y - b.top).abs())
                    .min((p.y - b.bottom).abs())
                    <= d
            }
            1 => {
                let rx = ((b.right - b.left) as f32 / 2.).max(1.);
                let ry = ((b.bottom - b.top) as f32 / 2.).max(1.);
                (((p.x - b.left) as f32 / rx - 1.).hypot((p.y - b.top) as f32 / ry - 1.) - 1.).abs()
                    * rx.min(ry)
                    <= d as f32
            }
            8 => {
                let origin = self.points[0];
                ((p.x - origin.x) as f32).hypot((p.y - origin.y) as f32)
                    <= number_diameter(self.width, self.dpi) * 0.5 + 2. * self.dpi
            }
            7 | 10 => true,
            _ => {
                self.points.len() == 1
                    || self.points.windows(2).any(|seg| {
                        let (x, y) = ((seg[1].x - seg[0].x) as f32, (seg[1].y - seg[0].y) as f32);
                        let (u, v) = ((p.x - seg[0].x) as f32, (p.y - seg[0].y) as f32);
                        let t = ((x * u + y * v) / (x * x + y * y).max(1.)).clamp(0., 1.);
                        (u - t * x).hypot(v - t * y) <= d as f32
                    })
            }
        }
    }
    fn draw(&self, c: &mut Canvas, area: Rect) -> Option<()> {
        let local = |p: Point| ((p.x - area.left) as f32, (p.y - area.top) as f32);
        let a = local(*self.points.first()?);
        let b = local(*self.points.last()?);
        let rect = r(
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 - b.0).abs(),
            (a.1 - b.1).abs(),
        );
        let (ink, pen) = (self.ink, self.width);
        match self.tool {
            0 | 1 => c.outline(rect, self.tool == 1, pen, ink),
            2 => c.stroke(a, b, pen, ink),
            3 => arrow(c, a, b, pen, ink),
            4 => dashes(c, a, b, pen, ink),
            5 | 6 => {
                let width = if self.tool == 6 { pen * 5. } else { pen };
                let ink = if self.tool == 6 && ink == COLORS[0] {
                    0xffe127
                } else {
                    ink
                };
                for (i, &pt) in self.points.iter().enumerate() {
                    let (x, y) = local(pt);
                    if i > 0 {
                        c.stroke_alpha(
                            local(self.points[i - 1]),
                            (x, y),
                            width,
                            ink,
                            if self.tool == 6 { 0.42 } else { 1. },
                        )
                    }
                    if self.tool == 5 || self.points.len() == 1 {
                        c.round_a(
                            r(x - width / 2., y - width / 2., width, width),
                            width / 2.,
                            ink,
                            if self.tool == 6 { 0.42 } else { 1. },
                        )
                    }
                }
            }
            7 => {
                if !self.text.is_empty() {
                    let frame = r(a.0, a.1, self.extent.w as f32, self.extent.h as f32);
                    c.clip(frame);
                    if rich::draw(c, self, frame).is_none() {
                        c.label(frame, &self.text, self.font as f32, 400, ink, false, 255);
                    }
                    c.pop();
                }
            }
            8 => {
                let d = number_diameter(pen, self.dpi);
                dot(c, a.0, a.1, d, ink);
                c.center(
                    r(a.0 - d * 0.5, a.1 - d * 0.5, d, d),
                    &self.text,
                    d * match self.text.len() {
                        0..=2 => 0.56,
                        3 => 0.44,
                        _ => 0.32,
                    },
                    700,
                    if matches!(ink, 0xffffff | 0xffdc32) {
                        0x131824
                    } else {
                        0xffffff
                    },
                )
            }
            _ => {}
        }
        Some(())
    }
}
#[test]
fn recording_controls_use_desktop_defaults() {
    let mut e = Editor::default();
    assert!(!e.countdown && !e.no_ripples);
    assert_eq!(e.press(30), Some(31));
    e.record_only = true;
    for width in [247., 317., 385., 428., 750.] {
        e.available_width = width;
        let mut edge = 0.;
        for i in 32..37 {
            let b = e.record_button(i);
            assert!(b.w > 1. && b.x >= edge && b.x + b.w <= e.bar_width());
            edge = b.x + b.w;
            assert_eq!(e.hit(b.mid().0, b.mid().1), Some(i));
            assert!(e.tooltip(i).is_some());
            assert_eq!(e.element(i), Some(b));
        }
        let mut c = Canvas::new(e.bar_width() as i32, 48, 1., &font_root()).unwrap();
        e.bar(&mut c, None);
        assert!(c.finish());
        if width == 428. || width == 317. {
            if let Some(root) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
                let w = e.bar_width() as u32;
                let mut encoder = png::Encoder::new(
                    std::fs::File::create(
                        PathBuf::from(root).join(format!("record-bar-{width}.png")),
                    )
                    .unwrap(),
                    w,
                    48,
                );
                encoder.set_color(png::ColorType::Rgba);
                let buf = c.snapshot().unwrap();
                toolbar::rgba_fixture(buf);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(buf)
                    .unwrap();
            }
        }
    }
    e.press(32);
    e.press(33);
    assert!(e.countdown && e.no_ripples);
    assert_eq!(e.press(34), Some(31));
    assert_eq!(e.press(35), Some(32));
    assert_eq!(e.press(36), Some(10));
}
#[test]
fn toolbar_and_hotkeys_share_independent_tool_styles() {
    let mut e = Editor::default();
    let mut saved = settings::EditorStyles::default();
    saved.select(Some(7));
    saved.tools[7].ink = 0x142536;
    e.restore_styles(saved);
    assert_eq!(e.color(), 0x142536);
    e.adjust(2);
    e.press(5);
    e.press(19 + COLORS.iter().position(|v| *v == 0x60a5fa).unwrap());
    e.adjust(1);
    assert!(e.quick_tool(VK_4));
    assert_eq!((e.color(), e.font()), (0x142536, 33));
    assert!(e.quick_tool(VK_3));
    assert_eq!((e.color(), e.weight()), (0x60a5fa, 4));
    e.press(5);
    assert_eq!(e.styles.active, None);
    e.record_only = true;
    e.restore_styles(saved);
    assert!(!e.selected());
}
#[test]
fn text_annotation_wraps_resizes_and_preserves_undo() {
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            640,
            360,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!window.is_null());
        let area = Rect {
            left: 10,
            top: 10,
            right: 630,
            bottom: 350,
        };
        let mut e = Editor::default();
        e.press(7);
        assert!(e.begin(window, Point { x: 625, y: 345 }, area, 1.));
        assert_ne!(
            GetWindowLongW(e.edit, GWL_STYLE) as u32 & ES_MULTILINE as u32,
            0
        );
        SetWindowTextW(e.edit, wide("第一行\r\nSecond line").as_ptr());
        e.fit_text(area);
        e.adjust(1);
        e.press(19 + COLORS.iter().position(|v| *v == 0x60a5fa).unwrap());
        e.fit_text(area);
        e.finish_text(true);
        let initial = e.done[0].bounds();
        assert_eq!(e.done[0].text, "第一行\nSecond line");
        assert_eq!(e.done[0].font, 31);
        assert_eq!(e.done[0].ink, 0x60a5fa);
        assert!(initial.bottom <= area.bottom && initial.right <= area.right);
        assert!(initial.bottom - initial.top >= 65);
        let p = Point {
            x: initial.left,
            y: initial.top,
        };
        assert!(e.grab(p));
        e.update(
            Point {
                x: p.x - 40,
                y: p.y - 10,
            },
            area,
        );
        e.finish();
        let resized = e.done[0].bounds();
        assert_eq!((resized.right, resized.bottom), (initial.right, initial.bottom));
        let sx = (resized.right - resized.left) as f32 / (initial.right - initial.left) as f32;
        let sy = (resized.bottom - resized.top) as f32 / (initial.bottom - initial.top) as f32;
        assert!(sx > 1. && (sx - sy).abs() < 0.02);
        assert!(e.done[0].font > 31);
        e.press(11);
        assert_eq!(e.done[0].bounds(), initial);
        assert_eq!(e.done[0].font, 31);
        let position = Point {
            x: p.x + 20,
            y: p.y + 20,
        };
        assert!(e.rewrite(window, position, area, 1.));
        SetWindowTextW(e.edit, wide("放弃").as_ptr());
        e.finish_text(false);
        assert_eq!(e.done[0].text, "第一行\nSecond line");
        assert!(e.rewrite(window, position, area, 1.));
        SetWindowTextW(e.edit, wide("新的标题").as_ptr());
        e.finish_text(true);
        assert_eq!(e.done[0].text, "新的标题");
        e.press(11);
        assert_eq!(e.done[0].text, "第一行\nSecond line");
        assert!(e.rewrite(window, position, area, 1.));
        SetWindowTextW(e.edit, wide("").as_ptr());
        e.finish_text(true);
        assert!(e.done.is_empty());
        e.press(11);
        assert_eq!(e.done[0].text, "第一行\nSecond line");
        e.press(12);
        assert!(e.done.is_empty());
        e.press(11);
        let mut raw = Buffer::alloc(640, 360).unwrap();
        raw.pixels().fill(255);
        let canvas = e.render(area, 640, &mut raw).unwrap();
        let out = canvas.snapshot().unwrap();
        let stride = (area.right - area.left) as usize * 4;
        let split = (initial.top - area.top + 36) as usize * stride;
        assert!(out[..split].chunks_exact(4).any(|p| p[2] < 150));
        assert!(out[split..].chunks_exact(4).any(|p| p[2] < 150));
        DestroyWindow(window);
    }
}
#[cfg(test)]
#[test]
fn sequential_numbers_fit_the_crop_and_survive_edits() {
    let b = Rect {
        left: 25,
        top: 20,
        right: 400,
        bottom: 172,
    };
    let mut e = Editor::default();
    e.press(8);
    let add = |e: &mut Editor, x, y| unsafe {
        assert!(e.begin(null_mut(), Point { x, y }, b, 1.5));
        e.finish();
    };
    add(&mut e, b.left, b.top);
    add(&mut e, 174, 102);
    add(&mut e, b.right - 1, b.bottom - 1);
    for m in &e.done {
        let r = m.bounds();
        assert!(r.left >= b.left && r.top >= b.top && r.right <= b.right && r.bottom <= b.bottom);
        let expected = number_diameter(m.width, m.dpi);
        assert!(((r.right - r.left) as f32 - expected).abs() <= 1.);
        assert_eq!(
            e.caption(false, None, 1.5).unwrap(),
            format!("直径 · {expected:.0} px")
        );
    }
    let check = |e: &Editor, n| {
        assert_eq!(e.done.len(), n);
        for (j, m) in e.done.iter().enumerate() {
            assert_eq!(m.text, (j + 1).to_string());
        }
    };
    assert!(e.grab(Point { x: 174, y: 102 }));
    e.finish();
    e.delete_mark();
    check(&e, 2);
    e.press(11);
    check(&e, 3);
    e.press(12);
    check(&e, 2);
    add(&mut e, 180, 118);
    check(&e, 3);
}
#[cfg(test)]
#[test]
fn filters_compose_in_order_on_strided_crops_without_touching_raw_pixels() {
    unsafe {
        let mut source = Buffer::alloc(103, 69).unwrap();
        for (i, p) in source.pixels().chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(&[
                if i % 2 == 0 { 255 } else { 0 },
                (i % 103) as u8,
                (i / 103) as u8,
                255,
            ]);
        }
        let raw = source.pixels().to_vec();
        let area = Rect {
            left: 11,
            top: 5,
            right: 103,
            bottom: 69,
        };
        let mut e = Editor::default();
        let stroke = |e: &mut Editor, tool, x, y, xx, yy| {
            e.press(tool);
            assert!(e.begin(null_mut(), Point { x, y }, area, 1.));
            e.update(Point { x: xx, y: yy }, area);
            e.finish();
        };
        let mut output = |e: &mut Editor| {
            let c = e.render(area, 103, &mut source).unwrap();
            assert!(c.bitmap_rows(4, 2, 9, &[0; 51]).is_none());
            assert!(c.bitmap_rows(5, 1, 4, &[0; 20]).is_none());
            c.snapshot().unwrap().to_vec()
        };
        let rgb = |p: &[u8], x: usize, y: usize| {
            let i = (y * 92 + x) * 4;
            [p[i], p[i + 1], p[i + 2], p[i + 3]]
        };
        stroke(&mut e, 9, 25, 29, 39, 29);
        let mosaic = output(&mut e);
        assert_eq!(rgb(&mosaic, 16, 24), rgb(&mosaic, 23, 31));
        assert_eq!(rgb(&mosaic, 91, 63), [255, 102, 68, 255]);
        stroke(&mut e, 10, 49, 12, 77, 53);
        let both = output(&mut e);
        assert_eq!(rgb(&both, 16, 24), rgb(&mosaic, 16, 24));
        assert!((90..=160).contains(&rgb(&both, 48, 26)[0]));
        stroke(&mut e, 0, 81, 17, 98, 50);
        let ink = output(&mut e);
        assert!(ink != both);
        for y in 0..64 {
            assert!(ink[y * 368..y * 368 + 248] == both[y * 368..y * 368 + 248]);
        }
        e.press(11);
        assert!(output(&mut e) == both);
        e.press(12);
        assert!(output(&mut e) == ink);
        assert!(source.pixels() == raw);
    }
}
#[test]
fn wheel_style_changes_can_be_reverted() {
    let mut e = Editor::default();
    let area = Rect {
        left: 0,
        top: 0,
        right: 300,
        bottom: 180,
    };
    e.press(0);
    unsafe {
        assert!(e.begin(null_mut(), Point { x: 20, y: 20 }, area, 1.5));
    }
    e.update(Point { x: 80, y: 80 }, area);
    e.finish();
    assert!(e.grab(Point { x: 20, y: 30 }));
    e.finish();
    let old = e.done[0].width;
    e.wheel(60);
    assert_eq!(e.done[0].width, old);
    e.wheel(60);
    assert_eq!(e.done[0].width, old + 1.5);
    e.press(11);
    assert_eq!(e.done[0].width, old);
    e.press(12);
    assert_eq!(e.done[0].width, old + 1.5);
}
#[test]
fn reposition_and_remove_preserve_edit_order() {
    let mut e = Editor::default();
    let area = Rect {
        left: 10,
        top: 10,
        right: 300,
        bottom: 180,
    };
    e.press(0);
    unsafe { assert!(e.begin(null_mut(), Point { x: 50, y: 50 }, area, 1.)) }
    e.update(Point { x: 100, y: 100 }, area);
    e.finish();
    e.press(0);
    assert!(e.grab(Point { x: 50, y: 65 }));
    e.update(Point { x: 70, y: 60 }, area);
    e.finish();
    assert_eq!(e.done[0].points[0], Point { x: 70, y: 45 });
    e.delete_mark();
    assert!(e.done.is_empty());
    e.press(11);
    assert_eq!(e.done[0].points[0].x, 70);
    e.press(11);
    assert_eq!(e.done[0].points[0].x, 50);
    e.press(12);
    e.press(12);
    assert!(e.done.is_empty());
}
