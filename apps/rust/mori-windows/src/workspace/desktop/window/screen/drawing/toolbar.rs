//! One toolbar geometry for picking and painting. Group representatives
//! follow the saved tool, with a separate row for its variants and style.
use super::*;
pub(crate) fn width_limit(text: f32) -> f32 {
    729. + finish_width(text)
}
fn finish_width(scale: f32) -> f32 {
    (16. + 56. * scale).clamp(76., 124.)
}
pub(crate) const MAX_HEIGHT: f32 = 182.;
pub(crate) const SLIDER: usize = 26;
pub(super) const RESET: usize = 27;
const SEP: usize = 47;
const LEGEND: usize = 53;
const ICONS: [&str; 18] = [
    "crop_square",
    "circle_outlined",
    "horizontal_rule",
    "north_east",
    "more_horiz",
    "edit_outlined",
    "brush_outlined",
    "text_fields",
    "format_list_numbered",
    "grid_on",
    "blur_on",
    "undo",
    "redo",
    "",
    "document_scanner_outlined",
    "translate_rounded",
    "push_pin_outlined",
    "save_alt",
];
fn glyph(i: usize) -> &'static str {
    match i {
        29 => "swap_vert",
        30 => "videocam_outlined",
        31 => "gif_box_outlined",
        37 => "qr_code_scanner",
        38 => "send_to_mobile",
        39 => "playlist_add",
        RESET => "restart_alt_rounded",
        40..=46 => ICONS[i - 40],
        _ => ICONS.get(i).copied().unwrap_or("open_with"),
    }
}
pub(super) struct Toolbar {
    width: f32,
    pub main: f32,
    pub options: f32,
    styles: R,
    areas: [R; 54],
}
impl Editor {
    // Keep the action strip anchored when a tool adds its style controls.
    // The third coordinate is the main strip height, excluding the style row.
    pub fn bar_size(&self) -> (f32, f32, f32) {
        if self.record_only {
            let w = if self.available_width > 0. {
                self.available_width.clamp(200., 428.)
            } else {
                428.
            };
            return (w, 48., 48.);
        }
        let t = self.toolbar();
        (
            t.width,
            t.main + if t.options > 0. { 6. + t.options } else { 0. },
            t.main,
        )
    }
    pub fn bar_width(&self) -> f32 {
        self.bar_size().0
    }
    pub fn height(&self) -> f32 {
        self.bar_size().1
    }

    pub(super) fn display_font(&self) -> Option<u8> {
        if !self.edit.is_null() && self.rich.is_some() {
            if let Some(px) = unsafe { rich::display_font(self.edit) } {
                return (px > 0).then_some(px);
            }
        }
        if self
            .chosen
            .and_then(|i| self.done.get(i))
            .is_some_and(|m| m.tool == 7 && m.mixed_font())
        {
            return None;
        }
        Some(self.font())
    }
    #[cfg(test)]
    pub(super) fn legend(&self, short: bool) -> Option<String> {
        self.caption(short, self.display_font(), 1.)
    }
    pub(super) fn caption(&self, short: bool, font: Option<u8>, dpi: f32) -> Option<String> {
        let tool = self.tool?;
        let (caption, value) = match tool {
            7 => (
                "字号",
                font.map_or_else(|| "混合".into(), |px| format!("{px} px")),
            ),
            8 => {
                let size = self
                    .chosen
                    .and_then(|i| self.done.get(i))
                    .filter(|m| m.tool == 8)
                    .map_or_else(
                        || number_diameter(self.weight() as f32 * dpi, dpi),
                        |m| number_diameter(m.width, m.dpi),
                    );
                ("直径", format!("{size:.0} px"))
            }
            9 => ("大小", self.weight().to_string()),
            10 => ("强度", self.weight().to_string()),
            _ => ("粗细", self.weight().to_string()),
        };
        Some(if short {
            value.split(' ').next().unwrap_or("").into()
        } else {
            format!("{caption} · {value}")
        })
    }
    #[cfg(test)]
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.hover(x, y).filter(|&i| i != usize::MAX)
    }
    pub fn hover(&self, x: f32, y: f32) -> Option<usize> {
        if self.record_only {
            return Some(
                (32..37)
                    .find(|i| self.record_button(*i).contains(x, y))
                    .unwrap_or(usize::MAX),
            );
        }
        let t = self.toolbar();
        // Keep the narrow bridge between rows, but let the user draw right
        // through the transparent shoulders of the short style popover.
        if !t.primary(self.options_above).contains(x, y)
            && (t.options == 0. || x < t.styles.x || x >= t.styles.x + t.styles.w)
        {
            return None;
        }
        Some(
            (0..SEP)
                .find(|i| t.areas[*i].w > 0. && self.available(*i) && t.areas[*i].contains(x, y))
                .unwrap_or(usize::MAX),
        )
    }
    pub fn tooltip(&self, i: usize) -> Option<String> {
        if self.record_only {
            return Some(
                match i {
                    32 => "3 秒倒计时",
                    33 => "显示点击波纹",
                    34 => "录制 MP4，最长 5 分钟",
                    35 => "录制 GIF，最长 1 分钟",
                    36 => "取消录屏",
                    _ => return None,
                }
                .into(),
            );
        }
        let label = match i {
            0..=1 => "形状",
            2..=4 => "线条",
            5 | 6 => "画笔",
            7..=10 => NAMES[i],
            11 => "撤销 Ctrl+Z",
            12 => "重做 Ctrl+Y",
            14 | 15 => NAMES[i],
            16 => "贴图 Ctrl+T",
            17 => "保存 Ctrl+S",
            18 => "复制完成 Enter",
            19..=24 => ["红色", "黄色", "绿色", "蓝色", "白色", "黑色"][i - 19],
            RESET => "恢复默认样式",
            29 => "滚动长截图",
            30 => "录制 MP4，最长 5 分钟",
            31 => "录制 GIF，最长 1 分钟",
            QR => "识别二维码",
            38 => return self.send.as_ref().map(|name| format!("发送到{name}")),
            39 => "转为待办",
            40..=46 => NAMES[i - 40],
            _ => return None,
        };
        Some(label.into())
    }
    pub fn element(&self, i: usize) -> Option<R> {
        if self.record_only {
            return (32..37).contains(&i).then(|| self.record_button(i));
        }
        self.toolbar().areas.get(i).copied().filter(|v| v.w > 0.)
    }
    pub(super) fn toolbar(&self) -> Toolbar {
        let max = width_limit(self.toolbar_scale);
        let width = if self.available_width > 0. {
            self.available_width.clamp(280., max)
        } else {
            max
        };
        let edit_count = if self.still { 9. } else { 12. };
        let ops = 5. + self.send.is_some() as u8 as f32 + self.todo as u8 as f32;
        let gap = if self.still { 0. } else { 9. };
        let finish = finish_width(self.toolbar_scale);
        let extra = 12. + 18. + gap + 6. + finish;
        let two = width < extra + (edit_count + ops) * 29.;
        let w = if two {
            width.min(496.)
        } else {
            width.min(extra + (edit_count + ops) * 36.)
        };
        let slot = if two {
            ((w - 12. - gap) / edit_count).min(44.)
        } else {
            (w - extra) / (edit_count + ops)
        };
        let finish = finish.min(w * 0.31);
        let next = if two {
            ((w - 27. - finish) / ops).min(46.)
        } else {
            slot
        };
        let mut bar = Toolbar {
            width: w,
            main: if two { 88. } else { 48. },
            options: 0.,
            styles: R::default(),
            areas: [R::default(); 54],
        };
        let mut x = if two {
            (w - edit_count * slot - gap) / 2.
        } else {
            6.
        };
        let a = &mut bar.areas;
        let [shape, line, brush] = self.styles.groups();
        for i in [shape, line, brush, 7, 8, 9, 10, 11, 12] {
            a[i] = r(x, 6., slot, 36.);
            x += slot;
        }
        if !self.still {
            a[SEP] = r(x + 4., 14., 1., 20.);
            x += 9.;
            for i in 29..=31 {
                a[i] = r(x, 6., slot, 36.);
                x += slot;
            }
        }
        let y = if two {
            x = 6.;
            46.
        } else {
            a[SEP + 1] = r(x + 4., 14., 1., 20.);
            x += 9.;
            6.
        };
        for i in [14, 15, QR, 16, 17, 38, 39] {
            if (i == 38 && self.send.is_none()) || (i == 39 && !self.todo) {
                continue;
            }
            if i == 16 {
                a[SEP + 2] = r(x + 4., y + 8., 1., 20.);
                x += 9.;
            }
            a[i] = r(x, y, next, 36.);
            x += next;
        }
        a[18] = r(w - 6. - finish, y, finish, 36.);
        let Some(tool) = self.tool else { return bar };
        let variants: &[usize] = match tool {
            0 | 1 => &[0, 1],
            2..=4 => &[2, 3, 4],
            5 | 6 => &[5, 6],
            _ => &[],
        };
        let palette = !matches!(tool, 9 | 10);
        let compact = w < 598. || self.toolbar_scale > 1.15;
        let stack = w < 480. && palette;
        bar.options = if stack { 88. } else { 48. };
        // Windows compact VisualDensity acts on the TextButtons, not
        // the fixed 36 DIP tool strip above. Include the 2 DIP separator.
        let item = if compact { 28. } else { 46. };
        let var = if variants.is_empty() {
            0.
        } else {
            item * variants.len() as f32 + 9.
        };
        let slider = if compact {
            if w < 520. {
                92.
            } else {
                104.
            }
        } else {
            128.
        };
        let tail = if palette { 168. + 45. } else { 45. };
        let sep = if !stack && palette { 9. } else { 0. };
        let rest = if stack { 0. } else { tail + sep };
        // The track stays fixed as the value changes from 9 to 10 or the
        // selection changes from uniform to mixed formatting.
        let label = if tool == 7 || tool == 8 { 88. } else { 58. };
        let legend = (w - 16. - var - slider - rest)
            .max(12.)
            .min(if compact && !stack {
                34.
            } else {
                label * self.toolbar_scale.clamp(1., 1.4)
            });
        let row = var + legend + slider + rest;
        let inner = if stack { row.max(tail) } else { row };
        let span = (inner + 24.).min(w);
        let anchor = a[tool].mid().0;
        let lead = if var > 0. {
            var * 0.5
        } else {
            legend + slider * 0.5
        };
        let start = (anchor - lead - (span - row) * 0.5)
            .round()
            .clamp(0., w - span);
        bar.styles = r(
            start,
            if self.options_above {
                0.
            } else {
                bar.main + 6.
            },
            span,
            bar.options,
        );
        let center = start + span * 0.5;
        let mut x = center - row * 0.5;
        let mut y = bar.main + 12.;
        for &i in variants {
            a[40 + i] = r(x, y + 4., item - 2., 28.);
            x += item;
        }
        if !variants.is_empty() {
            a[SEP + 3] = r(x + 4., y + 8., 1., 20.);
            x += 9.;
        }
        a[LEGEND] = r(x, y, legend, 36.);
        x += legend;
        a[SLIDER] = r(x, y, slider, 36.);
        x += slider;
        if stack {
            x = center - tail / 2.;
            y += 40.;
        } else if palette {
            a[SEP + 4] = r(x + 4., y + 8., 1., 20.);
            x += 9.;
        }
        if palette {
            for i in 19..=24 {
                a[i] = r(x, y, 28., 36.);
                x += 28.;
            }
        }
        a[SEP + 5] = r(x + 4., y + 8., 1., 20.);
        a[RESET] = r(x + 9., y, 36., 36.);
        if self.options_above {
            for b in a.iter_mut().filter(|b| b.w > 0.) {
                b.y += if b.y >= bar.main {
                    -(bar.main + 6.)
                } else {
                    bar.options + 6.
                };
            }
        }
        bar
    }
    pub fn start_slider(&mut self, x: f32) {
        self.sizing = true;
        self.sized = false;
        self.slide(x)
    }
    pub fn slide(&mut self, x: f32) {
        if !self.sizing {
            return;
        }
        let b = self.toolbar().areas[SLIDER];
        let ratio = ((x - b.x - 12.) / (b.w - 24.).max(1.)).clamp(0., 1.);
        if self.tool == Some(7) {
            let px = 12 + (ratio * 84.).round() as u8;
            if self.display_font() == Some(px) {
                return;
            }
            self.font = Some(px);
        } else {
            let width = 1 + (ratio * 9.).round() as u8;
            if width == self.weight() {
                return;
            }
            self.weight = Some(width);
        }
        self.apply_style(false);
    }
    pub fn end_slider(&mut self) {
        self.sizing = false;
        self.sized = false;
    }
    pub(super) fn reset_style(&mut self) {
        let base = settings::ToolStyle::default();
        self.ink = Some(base.ink);
        self.font = Some(base.font);
        self.weight = Some(base.width);
        self.sizing = true;
        self.sized = false;
        self.apply_style(true);
        self.apply_style(false);
        self.end_slider();
    }
}

impl Toolbar {
    fn primary(&self, above: bool) -> R {
        r(
            0.,
            if above && self.options > 0. {
                self.options + 6.
            } else {
                0.
            },
            self.width,
            self.main,
        )
    }
    pub(super) fn paint(
        &self,
        e: &Editor,
        c: &mut Canvas,
        frames: &[(f32, f32); 47],
        font: Option<u8>,
    ) {
        use crate::graphics::blend;
        let ink = 0xe6e7ee;
        for b in [self.primary(e.options_above), self.styles] {
            if b.h > 0. {
                c.round_a(b, 12., 0x14151b, 240. / 255.);
                c.rim(b, 12., 0xffffff, 0.13);
            }
        }
        for (i, b) in self.areas.iter().copied().enumerate() {
            if b.w <= 0. {
                continue;
            }
            let (x, y) = b.mid();
            if i == LEGEND {
                let full = if e.tool.is_some_and(|i| matches!(i, 7 | 8)) {
                    78.
                } else {
                    48.
                };
                let short = b.w < full * e.toolbar_scale.max(1.);
                if let Some(label) = e.caption(short, font, c.target_scale()) {
                    c.center(b, &label, 12.5, if short { 400 } else { 500 }, 0xd0d3de)
                }
                continue;
            }
            if i >= SEP {
                c.rect(b, 0x313238);
                continue;
            }
            let (hover, activation) = frames[i];
            if i == SLIDER {
                let (pos, n) = if e.tool == Some(7) {
                    (
                        (font.unwrap_or_else(|| e.font()).saturating_sub(12)) as f32 / 84.,
                        84,
                    )
                } else {
                    ((e.weight() - 1) as f32 / 9., 9)
                };
                let (start, w) = (b.x + 12., b.w - 24.);
                let sx = start + w * pos;
                c.round(r(start, y - 1.5, w, 3.), 1.5, 0x3a3b40);
                if sx > start {
                    c.round(r(start, y - 1.5, sx - start, 3.), 1.5, 0x4b8bff);
                }
                if n < 20 {
                    for tick in 0..=n {
                        dot(c, start + w * tick as f32 / n as f32, y, 1.5, 0x777882);
                    }
                }
                if e.sizing || hover > 0. {
                    c.round_a(
                        r(sx - 12., y - 12., 24., 24.),
                        12.,
                        0x4b8bff,
                        if e.sizing { 0.20 } else { 0.20 * hover },
                    );
                }
                c.shadow(r(sx - 6., y - 6., 12., 12.), 6., 0, 0.55, 3, 1.);
                dot(c, sx, y, 12., 0xffffff);
                continue;
            }
            if (19..=24).contains(&i) {
                let color = COLORS[i - 19];
                if activation > 0. {
                    c.shadow(
                        r(x - 10., y - 10., 20., 20.),
                        10.,
                        color,
                        0.45 * activation,
                        6,
                        0.,
                    );
                }
                if hover > 0. {
                    c.round_a(b, 8., 0xffffff, 0.09 * hover);
                }
                let diameter = 17. + 3. * activation;
                dot(
                    c,
                    x,
                    y,
                    diameter,
                    blend(color, 0xffffff, 0.35 + 0.65 * activation),
                );
                dot(c, x, y, 15., color);
                continue;
            }
            let selected = (i <= 10 && e.tool == Some(i))
                || ((40..=46).contains(&i) && e.tool == Some(i - 40));
            let on = e.available(i);
            if i == 18 {
                c.round(b, 8., blend(0x2c65df, 0x3875f0, hover));
                c.center(
                    b,
                    if b.w < finish_width(e.toolbar_scale) {
                        "复制"
                    } else {
                        "复制完成"
                    },
                    13.,
                    600,
                    0xffffff,
                );
                continue;
            }
            if on && (activation > 0. || hover > 0.) {
                c.round(
                    b,
                    8.,
                    blend(blend(0x14151b, 0x292a30, hover), 0x213152, activation),
                );
                if activation > 0. {
                    c.rim(b, 8., 0x6aa0ff, 0.52 * activation);
                }
            }
            let tint = if !on {
                0x3f4045
            } else {
                blend(ink, 0x89b4ff, activation)
            };
            if (40..=46).contains(&i) && self.width >= 598. && e.toolbar_scale <= 1.15 {
                c.center(
                    b,
                    NAMES[i - 40],
                    13.,
                    if selected { 600 } else { 500 },
                    if selected { 0x9cc0ff } else { 0xd0d3de },
                );
            } else {
                c.toolbar_mark(glyph(i), x, y, if i >= 40 { 17. } else { 18. }, tint)
            }
        }
    }
}

#[cfg(test)]
pub(super) fn rgba_fixture(buf: &mut [u8]) {
    // The toolbar and buttons are now true premultiplied surfaces.
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for v in &mut p[..3] {
                *v = ((*v as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
        p.swap(0, 2)
    }
}
#[test]
fn grouped_capture_tools_reflow_and_share_hit_geometry() {
    let mut editor = Editor::default();
    editor.send = Some("工作手机".into());
    editor.todo = true;
    editor.press(3);
    for (available, width, height) in [(1200., 805., 102.), (495., 495., 142.), (385., 385., 182.)]
    {
        editor.available_width = available;
        assert_eq!((editor.bar_width(), editor.height()), (width, height));
        let t = editor.toolbar();
        assert!(editor.element(13).is_none() && editor.tooltip(13).is_none());
        for (i, a) in t
            .areas
            .iter()
            .enumerate()
            .filter(|(i, a)| *i < SEP && a.w > 0.)
        {
            assert!(a.x >= 0. && a.y >= 0. && a.x + a.w <= width + 0.1 && a.y + a.h <= height);
            if editor.available(i) {
                assert_eq!(editor.hit(a.mid().0, a.mid().1), Some(i));
            }
        }
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            let mut c = Canvas::new(width as i32, height as i32, 1., &font_root()).unwrap();
            editor.bar(&mut c, None);
            assert!(c.finish());
            let painted = editor.element(43).unwrap();
            assert_eq!(painted.h, 28.);
            let menu = editor.toolbar().styles;
            assert!(menu.contains(painted.mid().0, painted.mid().1));
            assert!(menu.contains(editor.element(3).unwrap().mid().0, menu.mid().1));
            assert!(menu.x >= 0. && menu.x + menu.w <= width + 0.1);
            if width > 600. {
                assert!(menu.w < width - 100.);
                assert_eq!(editor.hover(width - 10., menu.mid().1), None);
                assert_eq!(editor.hover(painted.mid().0, painted.mid().1), Some(43));
            }
            let buf = c.snapshot().unwrap();
            assert_eq!(buf[3], 0);
            assert!(buf
                .chunks_exact(4)
                .take(width as usize)
                .any(|p| p[3] > 0 && p[3] < 200));
            rgba_fixture(buf);
            let file = std::fs::File::create(
                PathBuf::from(dir).join(format!("capture-bar-{available}.png")),
            )
            .unwrap();
            let mut png = png::Encoder::new(file, width as u32, height as u32);
            png.set_color(png::ColorType::Rgba);
            png.write_header().unwrap().write_image_data(buf).unwrap();
        }
    }
    // DPI and font scale are independent. Zoom changes the caption
    // width and label variants, never the mark's physical stroke width.
    editor.toolbar_scale = 1.5;
    editor.available_width = 1280.;
    assert_eq!(editor.bar_width(), 829.);
    assert_eq!(editor.element(18).unwrap().w, 100.);
    assert_eq!(editor.element(43).unwrap().w, 26.);
    editor.available_width = 385.;
    editor.toolbar_scale = 2.25;
    assert!((editor.element(18).unwrap().w - 385. * 0.31).abs() < 0.01);
    editor.toolbar_scale = 1.;
    let bar = editor.toolbar();
    editor.start_slider(bar.areas[SLIDER].x + 12.);
    editor.slide(bar.areas[SLIDER].x + bar.areas[SLIDER].w);
    editor.end_slider();
    assert_eq!(editor.weight(), 10);
    editor.press(RESET);
    assert_eq!(editor.weight(), 3);
    editor.press(44);
    assert_eq!(editor.tool, Some(4));
    editor.press(4);
    assert!(editor.tool.is_none() && editor.element(4).is_some());
    assert_eq!(editor.press(38), Some(23));
    assert_eq!(editor.press(39), Some(24));
    editor.still = true;
    editor.send = None;
    assert!(editor.element(29).is_none() && editor.element(38).is_none());
}
