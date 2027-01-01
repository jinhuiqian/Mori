mod picker;
use super::tools::SIZES;
use super::*;
use crate::graphics::{blend, r};
use unicode_segmentation::UnicodeSegmentation;
const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0xf0f2f8;
const SUB: u32 = 0xb2bacd;
const MUTE: u32 = 0x9da5b8;
const MINT: u32 = 0x3ee0a2;
const SKY: u32 = 0x60a5fa;
const RED: u32 = 0xff9698;

fn tool_size(bytes: i64) -> String {
    if bytes <= 0 {
        return String::new();
    }
    let n = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1048576 {
        format!("{} KB", (bytes + 1023) / 1024)
    } else if bytes < 1073741824 {
        format!("{:.1} MB", n / 1048576.)
    } else {
        format!("{:.2} GB", n / 1073741824.)
    }
}
fn shortened(c: &mut Canvas, name: &str, width: f32, fs: f32, lines: u8) -> String {
    c.fit_name(name, width, fs, 500, lines).into_owned()
}
// Prefer an existing separator to breaking the version or extension in two.
// Measure only a few candidate runs, and borrow both lines from the real name.
fn file_lines<'a>(
    c: &mut Canvas,
    name: &'a str,
    width: f32,
    fs: f32,
) -> Option<(&'a str, &'a str)> {
    let mut best = None;
    let mut balance = f32::MAX;
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    for (i, sep) in stem
        .grapheme_indices(true)
        .filter(|(_, g)| matches!(*g, "_" | "-" | " " | "·" | "—"))
        .take(6)
    {
        let split = i + sep.len();
        if i == 0 || split == stem.len() {
            continue;
        }
        let (a, b) = name.split_at(split);
        let x = c.measure(a, fs, 500);
        if x > width {
            break;
        }
        let y = c.measure(b, fs, 500);
        if y > width || x.min(y) < fs * 2. {
            continue;
        }
        if (x - y).abs() < balance {
            best = Some((a, b));
            balance = (x - y).abs();
        }
    }
    best
}

fn clipped(b: R, mask: R) -> R {
    let (x, y) = (b.x.max(mask.x), b.y.max(mask.y));
    r(
        x,
        y,
        (b.x + b.w).min(mask.x + mask.w) - x,
        (b.y + b.h).min(mask.y + mask.h) - y,
    )
}

impl Shelf {
    fn zone(&mut self, b: R, a: Action, label: impl Into<String>) {
        self.add_zone(b, a, label, false);
    }
    fn add_zone(&mut self, b: R, a: Action, label: impl Into<String>, file_tip: bool) {
        let mut rect = clipped(b, r(0., 0., self.width, self.height));
        if let Some(limit) = self.clip {
            rect = clipped(rect, limit);
        }
        if rect.w > 0. && rect.h > 0. {
            self.hits.push(Hit {
                rect,
                action: a,
                label: label.into(),
                file_tip,
            });
        }
    }
    pub(super) fn hit(&self, x: f32, y: f32) -> Action {
        let Some(hit) = self.hits.iter().rev().find(|h| h.rect.contains(x, y)) else {
            return Action::None;
        };
        if hit.action == Action::Dismiss {
            if let Some(menu) = self.menu.as_ref().filter(|m| !m.confirm) {
                if let Some(zone) = menu.behind.iter().rev().find(|h| h.rect.contains(x, y)) {
                    if matches!(zone.action, Action::ColMenu(_) | Action::ItemMenu(..)) {
                        return zone.action.clone();
                    }
                }
            }
        }
        hit.action.clone()
    }
    pub(super) fn column_at(&self, x: f32, y: f32) -> Option<String> {
        self.scroll
            .limits
            .iter()
            .find(|(id, b, _)| !id.starts_with('$') && b.contains(x, y))
            .map(|(id, _, _)| id.clone())
    }
    fn button(&mut self, c: &mut Canvas, b: R, a: Action, icon: &str, size: f32, title: &str) {
        let hot = a == self.hover;
        let heat = self.heat(|item| item == &a);
        let (x, y) = b.mid();
        let pin = a == Action::Pin && self.state.pinned;
        self.zone(b, a, title);
        if pin || heat > 0. {
            c.round_a(
                b.inset(1.),
                7.,
                if pin { MINT } else { WHITE },
                if pin { 0.18 } else { 0.10 * heat },
            );
        }
        c.material(
            icon,
            x,
            y,
            size,
            if pin {
                MINT
            } else if hot {
                WHITE
            } else {
                0xb9bbc3
            },
        );
    }
    fn pill(&mut self, c: &mut Canvas, b: R, a: Action, icon: &str, caption: &str, title: &str) {
        let heat = self.heat(|v| v == &a);
        self.zone(b, a, title);
        if heat > 0. {
            c.round_a(b, 7., WHITE, 0.11 * heat);
            c.rim(b, 7., WHITE, 0.15 * heat);
        }
        c.material(
            icon,
            b.x + 15.75,
            b.mid().1,
            15.5,
            crate::graphics::blend(0xadafb6, WHITE, heat),
        );
        c.text(
            r(b.x + 26.5, b.y, b.w - 27., b.h),
            caption,
            11.5 * self.text_scale,
            600,
            crate::graphics::blend(0xc6c7cb, WHITE, heat),
        );
    }
    fn action(&mut self, c: &mut Canvas, b: R, a: Action, label: &str, accent: Option<u32>) {
        let hot = self.hover == a;
        self.zone(b, a, "");
        if let Some(bg) = accent {
            c.round(b, 8., if hot { blend(bg, WHITE, 0.13) } else { bg });
        } else {
            c.round_a(b, 8., WHITE, if hot { 0.14 } else { 0.075 });
        }
        c.center(
            b,
            label,
            12.5,
            500,
            if accent.is_some() { 0x0e202c } else { TEXT },
        );
    }
    fn scroll_area(&mut self, key: &str, b: R, content: f32) -> f32 {
        let limit = (content - b.h).max(0.);
        self.scroll.limits.push((key.into(), b, limit));
        let val = self.scroll.y.entry(key.into()).or_default();
        *val = val.clamp(0., limit);
        *val
    }
    fn header(&mut self, c: &mut Canvas, compact: bool) -> (f32, Option<R>) {
        let w = self.width;
        let s = self.text_scale;
        let tight = w / s < 410.;
        let h = ShelfLayout::new(s).header;
        let mid = h / 2. + 1.;
        let mut x = if compact { 11. } else { 16. };
        let drag = self.drop.active;
        let phone = drag
            && self.recipient.ready()
            && matches!(self.drop.kind.as_str(), "screenshot" | "files");
        let mut right = w - if compact { 6. } else { 10. };
        let mut area = None;
        if phone {
            let width = (w - 72. - 44. * s).clamp(0., 268.);
            right -= width;
            let b = r(right, mid - 17., width, 34.);
            area = Some(b);
            let active = self.drop.over_phone;
            let col = if active { 0x061b36 } else { 0xb9daff };
            let peer = self
                .recipient
                .name
                .chars()
                .map(|ch| {
                    if ch.is_control()
                        || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    {
                        ' '
                    } else {
                        ch
                    }
                })
                .collect::<String>();
            c.round(b, 9., if active { 0x94c8ff } else { 0x1c304b });
            c.rim(b, 9., if active { 0xc4e3ff } else { 0x486c93 }, 1.);
            let max = width
                - if width < 185. * s { 16. } else { 28. }
                - if width >= 80. { 22. } else { 0. };
            let mut label = peer.trim().to_owned();
            for prefix in [
                if active {
                    "松手发送到 "
                } else {
                    "发送到 "
                },
                "发送到 ",
                "发到 ",
                "",
            ] {
                let t = format!("{}{}", prefix, peer.trim());
                if c.measure(&t, 12.5 * s, 600) <= max {
                    label = t;
                    break;
                }
            }
            if c.measure(&label, 12.5 * s, 600) > max {
                let letters: Vec<_> = label.graphemes(true).take(64).collect();
                for n in (2..letters.len()).rev() {
                    let t = format!(
                        "{}…{}",
                        letters[..(n + 1) / 2].concat(),
                        letters[letters.len() - n / 2..].concat()
                    );
                    if c.measure(&t, 12.5 * s, 600) <= max {
                        label = t;
                        break;
                    }
                }
            }
            let width = c.measure(&label, 12.5 * s, 600).min(max.max(1.));
            let left = b.mid().0 - (width + if b.w >= 80. { 22. } else { 0. }) / 2.;
            if b.w >= 80. {
                c.material("send_to_mobile_rounded", left + 8., mid, 16., col);
            }
            c.text(
                r(
                    left + if b.w >= 80. { 22. } else { 0. },
                    b.y,
                    width + 1.,
                    34.,
                ),
                &label,
                12.5 * s,
                600,
                col,
            );
        } else {
            right -= 27.5;
            self.button(
                c,
                r(right, mid - 14., 27.5, 28.),
                Action::Close,
                "close_rounded",
                15.5,
                "关闭收纳盒",
            );
            right -= 4.;
            if self.recipient.ready() && !drag && w >= 290. {
                right -= 6.;
                let width = if tight {
                    30.
                } else {
                    c.measure(&self.recipient.name, 12.5 * s, 500).min(w * 0.19) + 43.
                };
                right -= width;
                let label_h = (12.5 * 1.3 * s).round();
                let height = if tight { 27. } else { 27f32.max(label_h) };
                let b = r(right, mid - height * 0.5, width, height);
                self.zone(
                    b,
                    Action::Phone,
                    format!("选文件发送到{}", self.recipient.name),
                );
                c.round(
                    b,
                    9.,
                    if self.hover == Action::Phone {
                        0x34455e
                    } else {
                        0x273141
                    },
                );
                c.material(
                    "send_outlined",
                    right + if tight { 15. } else { 18.5 },
                    mid,
                    15.,
                    0xa7d4ff,
                );
                if !tight {
                    c.text(
                        r(
                            right + 32.,
                            b.y + ((height - label_h) * 0.5).floor(),
                            b.w - 41.,
                            label_h,
                        ),
                        &self.recipient.name,
                        12.5 * s,
                        500,
                        0xa7d4ff,
                    );
                }
            }
            right -= 27.5;
            self.button(
                c,
                r(right, mid - 14., 27.5, 28.),
                Action::Pin,
                if self.state.pinned {
                    "push_pin_rounded"
                } else {
                    "push_pin_outlined"
                },
                15.5,
                if self.state.pinned {
                    "取消固定"
                } else {
                    "固定窗口"
                },
            );
            right -= 4.;
            if self.editor.is_none() && self.state.columns.len() < 16 {
                let width = if compact { 27.5 } else { 34.5 + 23. * s };
                right -= width;
                if compact {
                    self.button(
                        c,
                        r(right, mid - 14., width, 28.),
                        Action::New,
                        "add_rounded",
                        15.5,
                        "新建分栏",
                    );
                } else {
                    self.pill(
                        c,
                        r(right, mid - 14., width, 28.),
                        Action::New,
                        "add_rounded",
                        "分栏",
                        "新建分栏",
                    );
                }
                right -= 4.;
            }
            right -= 27.5;
            self.button(
                c,
                r(right, mid - 14., 27.5, 28.),
                Action::OpenRoot,
                "folder_open_rounded",
                15.5,
                "打开本地收纳文件夹",
            );
        }
        if drag {
            c.material(
                "move_to_inbox_rounded",
                x + 10.,
                mid,
                19.,
                if self.drop.over_header { SKY } else { MINT },
            );
        } else {
            c.icon("feature:folder", x + 10., mid, 20., None);
        }
        x += 27.;
        if !tight || self.feedback.is_none() || drag {
            let size = (if compact { 14. } else { 15. }) * s;
            c.text(
                r(x, 0., (right - x - 3.).max(2.), h + 2.),
                "收纳盒",
                size,
                600,
                0xeff0f2,
            );
            x += size * 3. + 7.;
        }
        let free = (right - x - 5.).max(0.);
        if free > 10. {
            let b = r(x, mid - 14., free, 28.);
            if let Some((done, total)) = self.loading {
                c.text(b, &format!("正在收纳 {done} / {total}"), 12. * s, 500, MINT);
                c.round_a(r(x, mid + 11., free.min(125.), 2.), 1., WHITE, 0.12);
                c.round(
                    r(
                        x,
                        mid + 11.,
                        free.min(125.) * done as f32 / total as f32,
                        2.,
                    ),
                    1.,
                    MINT,
                );
            } else if let Some(f) = &self.feedback {
                if let Some(key) = &f.moved {
                    let full = format!("{}  ·  撤销移入", f.text);
                    let mut caption = full.clone();
                    let fs = (12. * s).min(18.);
                    if c.measure(&caption, fs, 500) + 18. > free {
                        caption = "撤销移入".into();
                    }
                    if c.measure(&caption, fs, 500) + 18. > free {
                        caption = "撤销".into();
                    }
                    let chip = r(x, b.y, free.min(c.measure(&caption, fs, 500) + 18.), 28.);
                    let action = Action::Undo(key.clone());
                    c.round_a(
                        chip,
                        8.,
                        MINT,
                        if self.hover == action { 0.19 } else { 0.11 },
                    );
                    c.center(chip, &caption, fs, 500, MINT);
                    self.zone(chip, action, full);
                } else {
                    let color = if f.error { RED } else { MINT };
                    let t = f.text.clone();
                    let chip = r(x, b.y + 2., free.min(c.measure(&t, 12., 500) + 16.), 24.);
                    c.round_a(chip, 8., color, 0.14);
                    c.rim(chip, 8., color, 0.32);
                    c.center(chip.inset(3.), &t, 12., 500, color);
                    self.zone(chip, Action::Block, t);
                }
            } else if drag
                && self.drop.kind == "files"
                && !self.drop.over_header
                && !self.drop.copy
                && !compact
            {
                c.text(b, "Ctrl 复制", 11.5 * s, 500, MINT);
            } else if self.state.count() > 0 && !(compact && phone) {
                c.text(
                    b,
                    &format!("{} 项", self.state.count()),
                    12. * s,
                    500,
                    0xb5b7bd,
                );
            }
        }
        (h, area)
    }
}

impl Shelf {
    fn editor(&mut self, c: &mut Canvas, y: f32, compact: bool) {
        let Some(edit) = self.editor.as_ref() else {
            return;
        };
        let create = edit.original.is_none();
        let icon = edit.icon.clone();
        let current = edit.name.clone();
        let w = self.width;
        let b = r(9., y, w - 18., 80.);
        c.round(b, 11., 0x1b1e29);
        c.rim(b, 11., SKY, 0.38);
        let text = r(19., y + 8., w - 139., 32.);
        c.round(text, 7., 0x101219);
        c.rim(text, 7., SKY, 0.87);
        self.inputs.push((
            Field {
                key: 0,
                digits: false,
            },
            r(text.x + 9., text.y + 4., text.w - 18., 24.),
        ));
        self.zone(text, Action::Field(0), "分栏名称");
        if current.is_empty() {
            c.text(
                r(text.x + 9., text.y, text.w - 14., 32.),
                "分栏名称",
                12.5,
                400,
                MUTE,
            );
        } else {
            c.text(
                r(text.x + 9., text.y, text.w - 14., 32.),
                &current,
                12.5,
                400,
                TEXT,
            );
        }
        self.action(
            c,
            r(w - 114., y + 8., 46., 32.),
            Action::Submit,
            if create { "创建" } else { "保存" },
            Some(SKY),
        );
        self.action(
            c,
            r(w - 64., y + 8., 46., 32.),
            Action::CancelEdit,
            "取消",
            None,
        );
        let step = ((w - 38.) / 8.).clamp(16., 30.);
        for (i, &(id, title, symbol)) in PRESETS.iter().enumerate() {
            let b = r(19. + i as f32 * step, y + 46., step - 2., 26.);
            let chosen = id == icon;
            let act = Action::SetIcon(i);
            if chosen || self.hover == act {
                c.round_a(b, 6., SKY, 0.22);
                c.rim(b, 6., SKY, 0.6);
            }
            c.material(
                symbol,
                b.mid().0,
                b.mid().1,
                15.,
                if chosen { SKY } else { MUTE },
            );
            self.zone(b, act, title);
        }
        if create && !compact && w >= 510. {
            let mut x = 268.;
            for (i, (name, _)) in QUICK.iter().enumerate() {
                if self.state.columns.iter().any(|item| item.name == *name) {
                    continue;
                }
                let b = r(x, y + 46., 61., 26.);
                if x + b.w > w - 16. {
                    break;
                }
                let act = Action::Preset(i);
                c.round_a(b, 6., WHITE, if act == self.hover { 0.16 } else { 0.065 });
                c.center(b, name, 11., 500, 0xc1c8d7);
                self.zone(b, act, "");
                x += 65.;
            }
        }
    }
    fn body(&mut self, c: &mut Canvas) {
        let w = self.width;
        let s = self.text_scale;
        let compact = w < 390. || s > 1.25;
        let (top, area) = self.header(c, compact);
        let y = if self.editor.is_some() {
            self.editor(c, top, compact);
            top + 86.
        } else {
            top
        };
        let pad = if compact { 5. } else { 8. };
        let gap = 8.;
        let band = r(pad, y + 1., w - pad * 2., self.height - y - 8.);
        if self.editor.is_none() {
            c.round_a(
                r(pad + 7., top - 1., w - 2. * (pad + 7.), 1.),
                0.5,
                WHITE,
                0.075,
            );
        }
        let cols = std::mem::take(&mut self.state.columns);
        let count = cols.len().max(1);
        let horizontal = count > 4 || w < (205 * count) as f32;
        let width = if horizontal {
            (w - 38.).clamp(194., 270.)
        } else {
            (band.w + gap) / count as f32 - gap
        };
        self.scroll.step = width + gap;
        self.scroll.max_x = (self.scroll.step * count as f32 - gap - band.w).max(0.);
        self.scroll.x = self.scroll.x.clamp(0., self.scroll.max_x);
        // Imports, cross-column drops and processed outputs are prepended.
        // Reveal once, in the matching destination only. Never move a row
        // under a press or fight a newer scroll/drag gesture.
        if let (Some(target), Some((id, _))) = (&self.reveal_arrival, &self.highlight) {
            if self.press.is_some()
                || self.scroll.grab.is_some()
                || self.menu.is_some()
                || self.editor.is_some()
            {
                self.reveal_arrival = None;
            } else if let Some(ix) = cols.iter().position(|col| {
                (target.is_empty() || col.id == *target)
                    && col.items.first().is_some_and(|item| item.id == *id)
            }) {
                self.reveal_arrival = None;
                self.scroll.y.remove(&cols[ix].id);
                let left = self.scroll.step * ix as f32;
                self.scroll.x = self
                    .scroll
                    .x
                    .min(left)
                    .max(left + width - band.w)
                    .clamp(0., self.scroll.max_x);
                self.scroll.glide = None;
                self.scroll.repoint = true;
            }
        }
        let mut centers = json!({});
        if band.h > 0. {
            c.clip(band);
            for (ix, col) in cols.iter().enumerate() {
                let x = pad + self.scroll.step * ix as f32 - self.scroll.x;
                let b = r(x, band.y, width, band.h);
                centers[&col.id] = json!(b.mid().0);
                if x + width < pad || x > w - pad {
                    continue;
                }
                if ix > 0 && band.h > 14. {
                    let divider = ((x - gap * 0.5) * self.scale).round() / self.scale;
                    c.round_a(r(divider, band.y + 6., 1., band.h - 10.), 0.5, WHITE, 0.09);
                }
                let mask = clipped(b, band);
                self.clip = Some(mask);
                self.well(c, col, b, mask, count == 1);
            }
            c.pop();
            self.clip = None;
            if self.scroll.max_x > 0. {
                self.rail(
                    c,
                    scroll::COLUMNS,
                    r(pad, self.height, band.w, 0.),
                    band.w + self.scroll.max_x,
                    self.scroll.x,
                );
            }
        }
        self.state.columns = cols;
        self.centers(top, centers, area);
    }
    fn well(&mut self, c: &mut Canvas, col: &Column, b: R, mask: R, single: bool) {
        let active = self.over.as_ref() == Some(&col.id);
        let drop = self.drop.active
            && !self.drop.over_header
            && (self.drop.col == col.id
                || self.drop.col.is_empty() && col.id == self.state.active_column_id);
        let layout = ShelfLayout::new(self.text_scale);
        if drop {
            c.round_a(b, 10., MINT, 0.09);
            c.rim(b, 10., MINT, 0.65);
        } else if active {
            c.round_a(b, 10., WHITE, 0.026);
        }
        self.zone(b, Action::Block, "");
        let mid = b.y + layout.heading * 0.5;
        let mut right = b.x + b.w - 7.;
        if !col.items.is_empty() && self.loading.is_none() {
            right -= 26.;
            self.button(
                c,
                r(right, mid - 13., 26., 26.),
                Action::Add(col.id.clone()),
                "add_rounded",
                16.,
                "复制文件到此栏",
            );
        }
        let only_paste = single
            && !col.can_drag_all()
            && col.items.iter().filter(|i| i.regular()).take(2).count() < 2;
        if !only_paste || self.loading.is_none() {
            right -= 26.;
            let b = r(right, mid - 13., 26., 26.);
            if only_paste {
                self.button(
                    c,
                    b,
                    Action::Paste(col.id.clone()),
                    "content_paste_rounded",
                    16.,
                    "粘贴到此栏",
                );
            } else {
                self.button(
                    c,
                    b,
                    Action::ColMenu(col.id.clone()),
                    "more_horiz_rounded",
                    16.,
                    &format!("管理「{}」", col.name),
                );
            }
        }
        if col.can_drag_all() {
            right -= 26.;
            if active {
                self.button(
                    c,
                    r(right, mid - 13., 26., 26.),
                    Action::DragAll(col.id.clone()),
                    "drag_indicator_rounded",
                    16.,
                    "拖出此栏全部文件",
                );
            }
        }
        let symbol = match col.icon.as_str() {
            "tray" => "inbox",
            "image" => "library",
            "apps" => "apps",
            "code" => "clipboardCode",
            "folder" => "folder",
            _ => "",
        };
        if drop || symbol.is_empty() {
            let icon = PRESETS
                .iter()
                .find(|v| v.0 == col.icon)
                .map_or("folder_rounded", |v| v.2);
            c.material(icon, b.x + 18., mid, 16., if drop { MINT } else { SKY });
        } else {
            c.icon(&format!("feature:{symbol}"), b.x + 18., mid, 18., None);
        }
        let label = r(b.x + 33., b.y, right - b.x - 35., layout.heading);
        c.text(
            label,
            &col.name,
            13. * self.text_scale,
            600,
            if drop { MINT } else { 0xe5e5e7 },
        );
        self.zone(
            r(b.x + 3., b.y + 2., right - b.x - 5., layout.heading - 4.),
            Action::Name(col.id.clone()),
            format!("编辑「{}」", col.name),
        );
        if drop && matches!(self.press.as_ref().map(|p| &p.act), Some(Action::Name(_))) {
            let from = self.press.as_ref().map_or(b.x, |p| p.x);
            let x = if from < b.x { b.x + b.w - 3. } else { b.x + 1. };
            c.round(r(x, b.y + 8., 2., b.h - 16.), 1., MINT);
        }
        let inner = r(
            b.x + 1.,
            b.y + layout.heading,
            b.w - 2.,
            (b.h - layout.heading).max(0.),
        );
        if inner.h <= 0. {
            return;
        }
        let visible = clipped(inner, mask);
        self.clip = Some(visible);
        c.clip(visible);
        if col.items.is_empty() {
            self.scroll.limits.push((col.id.clone(), mask, 0.));
            let well = inner.inset(2.);
            let add = self.loading.is_none();
            let hot = self.hover == Action::Add(col.id.clone())
                || self
                    .focus
                    .as_ref()
                    .is_some_and(|a| matches!(a,Action::Add(id) if id==&col.id));
            if !drop && hot && add {
                c.round_a(well, 9., WHITE, 0.043);
            }
            let (x, y) = well.mid();
            let fg = if drop {
                MINT
            } else if hot {
                SUB
            } else {
                0x92949e
            };
            c.material(
                if drop {
                    "move_to_inbox_rounded"
                } else {
                    "add_rounded"
                },
                x,
                y - 10.,
                18.,
                fg,
            );
            let text = if drop {
                match self.drop.kind.as_str() {
                    "text" => "保存文字到此栏",
                    "image" | "screenshot" => "保存图片到此栏",
                    _ if self.drop.copy => "松手复制到此栏",
                    _ => "松手移入此栏",
                }
            } else if add {
                "添加文件"
            } else {
                "正在收纳…"
            };
            c.center(
                r(well.x, y + 2., well.w, 20.),
                text,
                11.5 * self.text_scale,
                500,
                fg,
            );
            if add {
                self.zone(well, Action::Add(col.id.clone()), "复制文件到此栏");
            }
        } else {
            let media = col.items.iter().any(Item::media);
            let h = layout.row;
            let height = col.items.len() as f32 * h + 4.;
            let scroll = self.scroll_area(&col.id, mask, height + (mask.h - inner.h));
            for (n, item) in col.items.iter().enumerate().skip((scroll / h) as usize) {
                let y = inner.y + 2. + n as f32 * h - scroll;
                if y >= inner.y + inner.h {
                    break;
                }
                let y = self
                    .placements
                    .y((&col.id, &item.id), col.items.len(), scroll, y);
                if y < inner.y + inner.h {
                    self.item(c, col, item, r(b.x + 4., y + 1., b.w - 8., h - 2.), media);
                }
            }
            self.rail(c, &col.id, inner, height, scroll);
            if drop {
                c.round_a(inner, 10., 0x09130f, 0.74);
                let verb = match self.drop.kind.as_str() {
                    "text" => "保存文字到",
                    "image" | "screenshot" => "保存图片到",
                    _ if self.drop.copy => "复制到",
                    _ => "移入",
                };
                let label = format!("{verb}「{}」", col.name);
                let bw = (c.measure(&label, 12., 600) + 46.).min(inner.w - 12.);
                let (x, y) = inner.mid();
                let pill = r(x - bw / 2., y - 16., bw, 32.);
                c.round_a(pill, 16., MINT, 0.16);
                c.rim(pill, 16., MINT, 0.65);
                c.material("move_to_inbox_rounded", pill.x + 18., y, 16., MINT);
                c.text(
                    r(pill.x + 32., pill.y, bw - 37., 32.),
                    &label,
                    12.,
                    600,
                    MINT,
                );
            }
        }
        c.pop();
        self.clip = None;
    }
    fn item(&mut self, c: &mut Canvas, col: &Column, item: &Item, b: R, media: bool) {
        let cid = col.id.clone();
        let id = item.id.clone();
        let action = Action::Open(cid.clone(), id.clone());
        let row_hot = |act: &Action| matches!(act,Action::Open(c,k)|Action::Copy(c,k)|Action::Forget(c,k)|Action::ItemMenu(c,k) if c==&cid && k==&id);
        let heat = self.heat(row_hot);
        let down = self
            .press
            .as_ref()
            .is_some_and(|p| row_hot(&p.act) && !p.dragged);
        // Keep the entire row stable across the inert gaps between actions.
        // Keep both hit targets available to pointer and keyboard navigation.
        let tools = !self.drop.active
            && (down
                || row_hot(&self.hover)
                || self.focus.as_ref().is_some_and(row_hot)
                || self.menu.as_ref().is_some_and(|menu| {
                    menu.col.id == cid && menu.item.as_ref().is_some_and(|f| f.id == id)
                })
                || (self.menu.is_none()
                    && self.xy.is_some_and(|(x, y)| {
                        b.contains(x, y) && self.clip.is_none_or(|clip| clip.contains(x, y))
                    })));
        let highlighted = self.highlight.as_ref().is_some_and(|(k, _)| k == &id);
        if highlighted || heat > 0. || down {
            c.round_a(
                b,
                8.,
                if highlighted { MINT } else { WHITE },
                if down {
                    0.15
                } else if highlighted {
                    0.14
                } else {
                    0.09 * heat
                },
            );
        }
        let tight = b.w / self.text_scale < 220.;
        let dx = if tight { 4. } else { 6. };
        let art_width = if media {
            if tight {
                36.
            } else {
                42.
            }
        } else {
            26.
        };
        let (x, y) = (b.x + dx + art_width / 2., b.mid().1);
        let mut rendered = false;
        if !item.icon_key.is_empty() && item.exists {
            self.request_texture(&item.icon_key);
            if let Some(Some(image)) = self.textures.get(&item.icon_key) {
                let height = if item.media() { art_width } else { 26. };
                let box_ = r(x - art_width / 2., y - height / 2., art_width, height);
                if item.media() {
                    c.rounded_image(image, box_, 7., true);
                } else {
                    c.fitted(image, box_);
                }
                rendered = true;
            }
        }
        if !rendered {
            match item.kind.as_str() {
                _ if item.content_type == "text" => {
                    c.icon("feature:clipboardText", x, y, 24., None)
                }
                "folder" => c.icon("feature:folder", x, y, 25., None),
                "image" => c.material("image_rounded", x, y, 23., MINT),
                "video" => c.material("movie_rounded", x, y, 23., 0xa78bfa),
                "audio" => c.material("music_note_rounded", x, y, 23., 0xf472b6),
                "app" => c.material("rocket_launch_rounded", x, y, 23., SKY),
                "doc" | "archive" | "code" => c.file_mark(&item.name, x, y, 25.),
                _ if matches!(
                    item.ext.trim_start_matches('.'),
                    "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "pdf"
                ) =>
                {
                    c.file_mark(&item.name, x, y, 25.)
                }
                _ => c.material("insert_drive_file_rounded", x, y, 23., 0xa1a8b8),
            }
        }
        let start = b.x + dx + art_width + if tight { 6. } else { 9. };
        let actions = if item.exists { 62. } else { 32. };
        let width = (b.x + b.w - start - actions - 3.).max(6.);
        let stamp = if item.exists && !item.managed && item.kind == "image" {
            camera(&item.name)
        } else {
            None
        };
        let fs = 13. * self.text_scale;
        let mut full_name = false;
        if !item.clip_when.is_empty() && item.content().is_some() {
            let line = (18. * self.text_scale).min(b.h * 0.5);
            let label = if item.content_type == "text" {
                if item.characters > 0 {
                    format!("文字 · {} 字", item.characters)
                } else {
                    "文字片段".to_owned()
                }
            } else {
                "剪贴图片".to_owned()
            };
            c.text(r(start, y - line, width, line), &label, fs, 500, TEXT);
            let small = 11.5 * self.text_scale;
            let stamp = if c.measure(&item.clip_when, small, 400) > width {
                item.clip_when
                    .rsplit_once(' ')
                    .map_or(item.clip_when.as_str(), |v| v.1)
            } else {
                &item.clip_when
            };
            c.text(r(start, y, width, line), stamp, small, 400, SUB);
        } else if let Some((time, day)) = stamp {
            let date = if tight { &day[5..] } else { &day };
            let line = (19. * self.text_scale).min(b.h * 0.5);
            let (clock, fraction) = time.split_at(8);
            let clock_width = c.measure(clock, fs, 500);
            c.text(r(start, y - line, width, line), clock, fs, 500, TEXT);
            if width > clock_width + 25. * self.text_scale {
                c.text(
                    r(
                        start + clock_width,
                        y - line + 1.,
                        width - clock_width,
                        line,
                    ),
                    fraction,
                    11. * self.text_scale,
                    400,
                    SUB,
                );
            }
            c.text(
                r(start, y, width, line),
                &format!("{date} · JPG"),
                11. * self.text_scale,
                400,
                SUB,
            );
        } else if !item.exists {
            c.file_name(
                r(start, b.y, width, b.h * 0.5),
                &item.name,
                fs,
                500,
                0xffaca5,
            );
            c.text(
                r(start, y, width, b.h * 0.5),
                "文件暂不可用",
                10.5 * self.text_scale,
                400,
                MUTE,
            );
        } else {
            let natural = c.measure(&item.name, fs, 500);
            if natural <= width {
                full_name = true;
                c.text(r(start, b.y, width, b.h), &item.name, fs, 500, TEXT);
            } else if let Some((first, last)) = (natural <= 2. * width)
                .then(|| file_lines(c, &item.name, width, fs))
                .flatten()
            {
                let line = (fs * 1.27).min(b.h * 0.5);
                full_name = true;
                c.text(r(start, y - line, width, line), first, fs, 500, TEXT);
                c.text(r(start, y, width, line), last, fs, 500, TEXT);
            } else {
                let label = c.fit_name(&item.name, width, fs, 500, 2);
                c.label(
                    r(start, y - 1.16 * fs, width, fs * 2.32),
                    &label,
                    fs,
                    500,
                    TEXT,
                    false,
                    2,
                );
            }
        }
        // Match the row's independent open, copy and menu regions. The
        // two-DIP gutters around Copy never fall through to Open.
        let right = b.x + b.w;
        if item.exists {
            // Resolve the size and source once on dwell, not for each visible
            // item in every frame of a hover or drag transition.
            self.add_zone(
                r(b.x, b.y, b.w - actions, b.h),
                action,
                "",
                item.needs_tip(full_name),
            );
        }
        let (copy, caption, icon) = if item.exists {
            let label = match item.content() {
                Some("文字") => "复制文字",
                Some("图片") => "复制图片",
                _ => "复制文件",
            };
            (Action::Copy(cid.clone(), id.clone()), label, "copy_rounded")
        } else {
            (
                Action::Forget(cid.clone(), id.clone()),
                "移出列表",
                "close_rounded",
            )
        };
        let copy_box = r(right - actions + 2., y - 14., 28., 28.);
        self.zone(copy_box, copy.clone(), caption);
        if (tools && self.menu.is_none()) || !item.exists {
            if self.hover == copy {
                c.round_a(copy_box, 14., WHITE, 0.10);
            }
            c.material(icon, copy_box.mid().0, y, 15., 0xc3d4e9);
        }
        if item.exists {
            let menu = Action::ItemMenu(cid, id);
            let cell = r(right - 30., b.y, 30., b.h);
            if self.hover == menu {
                c.round_a(cell.inset(1.), 9., WHITE, 0.10);
            }
            self.zone(cell, menu, "更多操作");
            if tools {
                c.material("more_horiz_rounded", cell.mid().0, y, 16., 0xc3d4e9);
            }
        }
    }
}
impl Shelf {
    fn menu(&mut self, c: &mut Canvas, now: Instant) {
        let Some(mut menu) = self.menu.take() else {
            return;
        };
        // Keep only visible geometry from this paint, so an arriving item
        // cannot redirect an old click. An ordinary row click only dismisses.
        std::mem::swap(&mut self.hits, &mut menu.behind);
        self.hits.clear();
        let w = self.width;
        let h = self.height;
        self.zone(r(0., 0., w, h), Action::Dismiss, "");
        let elapsed = now.saturating_duration_since(menu.opened).as_secs_f32() / 0.13;
        let t = if self.reduce {
            1.
        } else {
            crate::ui::bezier(elapsed, false)
        };
        if menu.confirm {
            let width = 342f32.min(w - 24.);
            let height = 158f32.min(h - 20.);
            let b = r((w - width) / 2., (h - height) / 2., width, height);
            c.round_a(r(0., 0., w, h), 0., 0, 0.46 * t);
            let layer = c.begin_popup(b, 0.74 + 0.26 * t, b.mid());
            self.zone(b, Action::Block, "");
            c.shadow(b, 13., 0, 0.44, 18, 5.);
            c.round(b, 13., 0x1a1c25);
            c.rim(b, 13., WHITE, 0.10);
            c.text(
                r(b.x + 18., b.y + 11., width - 36., 27.),
                &format!("清空「{}」？", menu.col.name),
                15.,
                600,
                TEXT,
            );
            c.label(
                r(b.x + 18., b.y + 46., width - 36., height - 90.),
                &format!("从列表移除 {} 项，原文件保留。", menu.col.items.len()),
                13.,
                400,
                SUB,
                false,
                3,
            );
            let x = b.x + width - 112.;
            let y = b.y + height - 46.;
            self.action(c, r(x - 69., y, 61., 34.), Action::Dismiss, "取消", None);
            self.action(
                c,
                r(x, y, 98., 34.),
                Action::ConfirmClear,
                "移出列表",
                Some(RED),
            );
            if layer {
                c.end_popup();
            }
        } else {
            let width = menu
                .choices
                .iter()
                .map(|o| c.measure(&o.caption, 12., 500) + 55.)
                .fold(168f32, f32::max)
                .min(300.)
                .min(w - 16.);
            // Keep a small column's complete menu in view. Reserve enough
            // height for larger system text before allowing the menu to scroll.
            let count = menu.choices.len().max(1) as f32;
            let dividers = menu.choices.iter().filter(|row| row.divider).count() as f32;
            let room = h - 16.;
            let (pad, gap) = if 16. + 34. * count + 6. * dividers <= room {
                (8., 6.)
            } else {
                (5., 4.)
            };
            let line = ((room - pad * 2. - dividers * gap) / count)
                .floor()
                .min(34.)
                .max((16. * self.text_scale).ceil() + 8.)
                .max(28.);
            let actual = pad * 2. + line * count + dividers * gap;
            let height = actual.min(h - 16.);
            let x = if menu.origin.0 > w / 2. {
                menu.origin.0 - width
            } else {
                menu.origin.0
            }
            .clamp(8., (w - width - 8.).max(8.));
            let down = menu.origin.1 + 4.;
            let up = menu.origin.1 - height - 4.;
            let y = (if down + height > h - 8. && up >= 8. {
                up
            } else {
                down
            })
            .clamp(8., (h - height - 8.).max(8.));
            let b = r(x, y, width, height);
            let pivot = (
                menu.origin.0.clamp(x, x + width),
                menu.origin.1.clamp(y, y + height),
            );
            let layer = c.begin_popup(b, 0.68 + 0.32 * t, pivot);
            c.shadow(b, 11., 0, 0.55, 17, 6.);
            c.round(b, 11., 0x1a1c25);
            c.rim(b, 11., WHITE, 0.13);
            self.zone(b, Action::Block, "");
            let inner = b.inset(5.);
            self.clip = Some(inner);
            c.clip(inner);
            menu.max_scroll = (actual - height).max(0.);
            menu.scroll = menu.scroll.min(menu.max_scroll);
            let mut top = y + pad - menu.scroll;
            for (ix, row) in menu.choices.iter().enumerate() {
                if row.divider {
                    c.round_a(r(x, top + (gap - 1.) * 0.5, width, 1.), 0., WHITE, 0.09);
                    top += gap;
                }
                let rect = r(x + 4., top, width - 8., line);
                let action = Action::Menu(ix);
                let offline = row.command == Cmd::Send && self.recipient != menu.receiver;
                let heat = if offline {
                    0.
                } else {
                    self.heat(|v| v == &action)
                };
                self.zone(rect, if offline { Action::Block } else { action }, "");
                let color = if offline {
                    MUTE
                } else if row.danger {
                    0xff6d76
                } else {
                    0xe2e5ef
                };
                if heat > 0. {
                    c.round_a(rect, 7., color, 0.09 * heat);
                }
                c.material(row.icon, x + 20., rect.mid().1, 15., color);
                c.text(
                    r(x + 36., top, width - 45., line),
                    if offline {
                        if self.recipient.ready() {
                            "接收设备已变化"
                        } else {
                            "手机已离线"
                        }
                    } else {
                        &row.caption
                    },
                    12.,
                    500,
                    color,
                );
                top += line;
            }
            c.pop();
            self.clip = None;
            self.rail(c, scroll::MENU, b.inset(3.), actual - 6., menu.scroll);
            if layer {
                c.end_popup()
            }
        }
        self.menu = Some(menu);
    }
}

impl Shelf {
    fn tool_field(
        &mut self,
        c: &mut Canvas,
        t: &Tools,
        b: R,
        key: usize,
        title: &str,
        hint: &str,
        digits: bool,
    ) {
        let active = self.active_edit == Some(key);
        let value = &t.fields[key];
        let invalid = t.invalid_field().is_some_and(|(field, _)| field == key) && !t.incomplete();
        let col = if invalid {
            RED
        } else if active {
            MINT
        } else {
            SUB
        };
        c.round(b, 9., 0x101219);
        c.rim(
            b,
            9.,
            if invalid {
                RED
            } else if active {
                MINT
            } else {
                WHITE
            },
            if active || invalid { 0.9 } else { 0.13 },
        );
        let caption = r(b.x + 8., b.y - 8., c.measure(title, 11.5, 400) + 8., 16.);
        c.round(caption, 4., 0x1a1d23);
        c.center(caption, title, 11.5, 400, col);
        let mut end = b.x + b.w - 11.;
        if key == 0 {
            let chosen = t.included();
            let extension = t.extension(&chosen);
            if !extension.is_empty()
                && !value
                    .trim_end()
                    .rsplit_once('.')
                    .is_some_and(|(_, e)| e.eq_ignore_ascii_case(extension))
            {
                let suffix = format!(".{extension}");
                let span = c.measure(&suffix, 13., 500).ceil() + 2.;
                if span < b.w * 0.4 {
                    c.text(r(end - span, b.y, span, b.h), &suffix, 13., 500, SUB);
                    end -= span + 7.;
                }
            }
        }
        let input = r(b.x + 11., b.y + 8., (end - b.x - 11.).max(4.), b.h - 13.);
        c.text(
            input,
            if value.is_empty() { hint } else { value },
            13.,
            400,
            if value.is_empty() { MUTE } else { TEXT },
        );
        if !t.busy() {
            self.inputs.push((Field { key, digits }, input));
            self.zone(b, Action::Field(key), title);
        }
    }
    fn page_sequence(&self, c: &mut Canvas, t: &Tools, b: R) {
        if b.h < 20. {
            return;
        }
        let Ok(page) = &t.pages else {
            let problem = t.invalid_field().map_or("", |v| v.1);
            if !t.fields[3].is_empty() {
                c.text(
                    r(b.x, b.y, b.w, 25.),
                    problem,
                    12.5,
                    400,
                    if t.incomplete() { MUTE } else { RED },
                );
            }
            return;
        };
        if page.is_empty() {
            return;
        }
        if b.h < 57. || b.w < 156. {
            c.text(r(b.x, b.y, b.w, 22.), &t.description(), 12., 400, SUB);
            return;
        }
        let capacity = ((b.w / 48.).floor() as usize).clamp(3, 8);
        let shown = page.len().min(capacity);
        let omitted = page.len() > shown;
        for i in 0..shown {
            let cx = b.x + 20. + i as f32 * 48.;
            if omitted && i + 2 == shown {
                c.material("more_horiz_rounded", cx, b.y + 27., 19., MUTE);
                continue;
            }
            let n = if omitted && i + 1 == shown {
                page.len() - 1
            } else {
                i
            };
            let label = (page[n] + 1).to_string();
            let width = c.measure(&label, 13., 600);
            if width > 41. {
                // A syntactically valid large page number is checked against
                // the source on export. Do not truncate it into another number.
                c.text(
                    r(cx - 19., b.y + 15., b.x + b.w - cx + 19., 24.),
                    "…",
                    14.,
                    500,
                    SUB,
                );
                break;
            }
            c.material("insert_drive_file_rounded", cx, b.y + 27., 52., 0x37414a);
            c.center(
                r(cx - 14., b.y + 18., 28., 23.),
                &label,
                13. * (26. / width.max(1.)).min(1.),
                600,
                0xbdf4e3,
            );
        }
    }
    fn tool_page(&mut self, c: &mut Canvas, t: &Tools) {
        let w = self.width;
        let h = self.height;
        let batch = t.batch();
        let first = &t.files[0];
        let title = if batch { &t.col_name } else { &first.name };
        let chosen = t.included();
        let count = chosen.len();
        let work = chosen.iter().filter(|f| !t.meets_limit(f)).count();
        let busy = t.busy();
        let eligible = t.order().count();
        let size = if batch {
            let noun = if eligible == t.files.len() {
                "项"
            } else if matches!(t.tool, Tool::Merge) {
                "份 PDF"
            } else {
                "张图片"
            };
            format!("已选 {count} / {eligible} {noun}")
        } else {
            tool_size(first.size)
        };
        let start = if busy {
            19.
        } else {
            self.button(
                c,
                r(10., 6., 34., 34.),
                Action::Back,
                "arrow_back_rounded",
                18.,
                "返回收纳盒",
            );
            52.
        };
        if batch {
            c.icon("feature:folder", start + 10.5, 23., 21., None);
        } else {
            c.file_mark(title, start + 11., 23., 22.);
        }
        let mut edge = w - 16.;
        if !busy && batch && eligible > 1 {
            let more = count < eligible.min(50);
            let caption = if !more {
                "清空选择"
            } else if eligible > 50 {
                "选满 50 项"
            } else {
                "全选"
            };
            let span = c.measure(caption, 12.5, 500).ceil() + 20.;
            let target = r(edge - span, 7., span, 32.);
            let action = Action::SetAll(t.tool, more);
            if self.hover == action {
                c.round_a(target, 8., MINT, 0.10);
            }
            c.center(target, caption, 12.5, 500, MINT);
            self.zone(target, action, "");
            edge -= span + 6.;
        }
        let span = (c.measure(&size, 12., 400).ceil() + 3.).min((edge - start - 57.).max(0.));
        let available = (edge - span - start - 43.).max(1.);
        let name = shortened(c, title, available, 14., 1);
        c.text(r(start + 31., 0., available, 47.), &name, 14., 600, TEXT);
        c.text(r(edge - span, 0., span, 47.), &size, 12., 400, SUB);
        c.round_a(r(16., 46., w - 32., 1.), 0., WHITE, 0.08);
        let left = if w < 400. { 113. } else { 141. };
        let side = r(0., 48., left, (h - 106.).max(1.));
        let choices = t.choices(self.recipient == t.recipient);
        let extent = choices.len() as f32 * 38. + 5.;
        let offset = self.scroll_area("$tools", side, extent);
        self.clip = Some(side);
        c.clip(side);
        for (i, tool) in choices.iter().enumerate() {
            let box_ = r(10., 49. + i as f32 * 38. - offset, left - 20., 36.);
            let act = Action::Select(*tool);
            let selected = *tool == t.tool;
            let (_, label, icon) = tool.info();
            let color = if selected { 0x60e0b4 } else { SUB };
            if selected || self.hover == act {
                c.round_a(
                    box_,
                    8.,
                    if selected { MINT } else { WHITE },
                    if selected { 0.12 } else { 0.075 },
                );
            }
            if selected {
                c.rim(box_, 8., MINT, 0.26);
            }
            c.material(icon, box_.x + 17., box_.mid().1, 16., color);
            c.text(
                r(box_.x + 32., box_.y, box_.w - 36., 36.),
                label,
                12.,
                500,
                color,
            );
            if !busy {
                let tooltip = if c.measure(label, 12., 500) > box_.w - 36. {
                    label
                } else {
                    ""
                };
                self.zone(box_, act, tooltip);
            }
        }
        c.pop();
        self.clip = None;
        self.rail(c, "$tools", side, extent, offset);
        c.round_a(r(left, side.y, 1., side.h), 0., WHITE, 0.1);
        let x = left + 17.;
        let width = w - x - 16.;
        let mut y = side.y + 8.;
        let (_, label, glyph) = t.tool.info();
        if t.tool == Tool::Extract {
            y += ((side.h - 135.) * 0.37).clamp(0., 40.);
        } else if !batch {
            if first.media() {
                self.request_texture(&first.icon_key);
            }
            let thumb = self
                .textures
                .get(&first.icon_key)
                .and_then(|v| v.as_ref())
                .filter(|_| first.media());
            let large = h >= 307. && width >= 260.;
            let edge = if large { 62. } else { 36. };
            let art = r(x, y + 3., edge, edge);
            if let Some(img) = thumb {
                c.rounded_image(img, art, 9., true);
                c.rim(art, 9., WHITE, 0.12);
            } else {
                c.round_a(art, 10., MINT, 0.085);
                c.material(
                    glyph,
                    art.mid().0,
                    art.mid().1,
                    if large { 28. } else { 21. },
                    MINT,
                );
            }
            let tag = match t.tool {
                Tool::Compress | Tool::Jpg => "JPG",
                Tool::Resize
                    if matches!(first.ext.to_ascii_lowercase().as_str(), ".jpg" | ".jpeg") =>
                {
                    "JPG"
                }
                Tool::Resize | Tool::Png | Tool::Qr => "PNG",
                Tool::ImagePdf | Tool::Extract | Tool::Split => "PDF",
                Tool::Zip => "ZIP",
                Tool::Gif => "GIF",
                Tool::Audio => "WAV",
                Tool::Text => "TXT",
                _ => "",
            };
            let left = art.x + edge + 12.;
            let room = (x + width - left).max(1.);
            let origin = first.ext.trim_start_matches('.').to_ascii_uppercase();
            let formats = large && !tag.is_empty() && !origin.is_empty() && tag != origin;
            let center = art.mid().1;
            c.text(
                r(left, center - if formats { 23. } else { 12. }, room, 25.),
                label,
                if large { 16. } else { 14. },
                600,
                TEXT,
            );
            if formats {
                c.text(
                    r(left, center + 3., room, 20.),
                    &format!("{origin}  →  {tag}"),
                    12.,
                    500,
                    SUB,
                );
            }
            y += edge + 17.;
        }
        let desc = if t.tool == Tool::Extract {
            String::new()
        } else {
            t.description()
        };
        if t.tool == Tool::Compress {
            let mut xx = x;
            for (kb, option) in SIZES {
                let bwidth = c.measure(option, 12., 500) + 20.;
                if xx + bwidth > x + width {
                    xx = x;
                    y += 36.;
                }
                let b = r(xx, y, bwidth, 31.);
                let action = Action::Size(kb);
                let chosen = t.kb == kb;
                c.round_a(
                    b,
                    8.,
                    if chosen { MINT } else { WHITE },
                    if chosen {
                        0.13
                    } else if self.hover == action {
                        0.11
                    } else {
                        0.055
                    },
                );
                c.rim(
                    b,
                    8.,
                    if chosen { MINT } else { WHITE },
                    if chosen { 0.45 } else { 0.08 },
                );
                c.center(b, option, 12., 500, if chosen { MINT } else { TEXT });
                if !busy {
                    self.zone(b, action, "");
                }
                xx += bwidth + 5.;
            }
            y += 34.;
        } else if t.tool.named() {
            self.tool_field(
                c,
                t,
                r(x, y + 5., width, 43.),
                0,
                if t.tool == Tool::Rename && count > 1 {
                    "文件名前缀"
                } else {
                    "文件名"
                },
                "",
                false,
            );
            y += 50.;
        } else if t.tool == Tool::Extract {
            self.tool_field(
                c,
                t,
                r(x, y + 5., width, 43.),
                3,
                "页码",
                "例如 1,3-5",
                false,
            );
            y += 60.;
            self.page_sequence(c, t, r(x, y, width, side.y + side.h - y));
        } else if matches!(t.tool, Tool::Resize | Tool::Gif) {
            let width = (width - 9.) * 0.5;
            let gif = t.tool == Tool::Gif;
            for k in 0..2 {
                let title = if gif {
                    ["起点 · 秒", "时长 · 秒"][k]
                } else {
                    ["宽度 · px", "高度 · px"][k]
                };
                self.tool_field(
                    c,
                    t,
                    r(x + k as f32 * (width + 9.), y + 5., width, 43.),
                    if gif { k + 4 } else { k + 1 },
                    title,
                    if gif { "" } else { "自动" },
                    true,
                );
            }
            y += 50.;
        }
        if !desc.is_empty() {
            c.text(r(x, y + 6., width, 20.), &desc, 12., 400, MUTE);
            y += 28.;
        }
        if batch {
            y += 12.;
            c.round_a(r(x, y, width, 1.), 0., WHITE, 0.1);
            y += 5.;
            let area = r(x, y, width, (side.y + side.h - y).max(1.));
            let content = eligible as f32 * tools::FILE_LINE + 6.;
            let offset = self.scroll_area("$files", area, content);
            self.clip = Some(area);
            c.clip(area);
            let numbered = matches!(
                t.tool,
                Tool::Stitch | Tool::ImagePdf | Tool::Merge | Tool::Rename
            ) && eligible > 1;
            let mut ordinal = 0;
            for (i, item) in t.order().enumerate() {
                let checked = t.checked(i, item);
                if checked {
                    ordinal += 1;
                }
                let b = r(
                    x,
                    y + i as f32 * tools::FILE_LINE - offset,
                    width,
                    tools::FILE_LINE - 1.,
                );
                if b.y > area.y + area.h {
                    break;
                }
                if b.y + b.h < area.y {
                    continue;
                }
                let act = Action::Toggle(item.id.clone());
                let drag = t.order_drag.as_ref() == Some(&item.id);
                if self.hover == act || drag {
                    c.round_a(b, 8., if drag { MINT } else { WHITE }, 0.09);
                }
                let dot = r(x + 6., b.y + 8., 20., 20.);
                if checked {
                    c.round(dot, if numbered { 10. } else { 6. }, MINT);
                    if numbered {
                        c.center(dot, &ordinal.to_string(), 11.5, 600, 0x092d25);
                    } else {
                        c.material("check_rounded", dot.mid().0, dot.mid().1, 14., 0x092d25);
                    }
                } else {
                    c.rim(dot.inset(0.8), if numbered { 10. } else { 5. }, MUTE, 0.80);
                }
                if item.media() {
                    self.request_texture(&item.icon_key);
                }
                if let Some(Some(image)) =
                    self.textures.get(&item.icon_key).filter(|_| item.media())
                {
                    c.rounded_image(image, r(x + 33., b.y + 6., 24., 24.), 5., true);
                } else {
                    c.file_mark(&item.name, x + 45., b.y + 18., 20.);
                }
                let sort = t.tool.sortable() && eligible > 1;
                let mut available = width - if sort { 101. } else { 69. };
                if !sort && item.size > 0 && available > 140. {
                    let ready = t.meets_limit(item);
                    let size = tool_size(item.size);
                    let status = if ready && available > 213. {
                        format!("{size} · 已达标")
                    } else {
                        size
                    };
                    let sw = c.measure(&status, 11.5, 500).ceil() + 1.;
                    c.text(
                        r(x + width - sw - 10., b.y, sw, 36.),
                        &status,
                        11.5,
                        500,
                        if !checked {
                            MUTE
                        } else if ready {
                            MINT
                        } else {
                            SUB
                        },
                    );
                    available -= sw + 16.;
                }
                let available = available.max(1.);
                let label = shortened(c, &item.name, available, 12.5, 1);
                c.text(
                    r(x + 64., b.y, available, 36.),
                    &label,
                    12.5,
                    500,
                    if checked { TEXT } else { MUTE },
                );
                if !busy {
                    self.zone(b, act, if label != item.name { &item.name } else { "" });
                    if sort {
                        c.material(
                            "drag_indicator_rounded",
                            x + width - 17.,
                            b.y + 18.,
                            17.,
                            MUTE,
                        );
                        self.zone(
                            r(x + width - 36., b.y, 36., 36.),
                            Action::Order(item.id.clone()),
                            "拖动排序",
                        );
                    }
                }
            }
            c.pop();
            self.clip = None;
            self.rail(c, "$files", area, content, offset);
        }
        c.round_a(r(0., h - 55., w, 1.), 0., WHITE, 0.10);
        let action = if busy {
            "取消".into()
        } else {
            match t.tool {
                Tool::Phone => "发送链接".into(),
                Tool::Extract if t.pages.is_ok() => {
                    format!("提取 {} 页", t.pages.as_ref().map_or(0, Vec::len))
                }
                Tool::Rename => "生成副本".into(),
                Tool::Compress => format!(
                    "压缩至 {}",
                    SIZES.iter().find(|p| p.0 == t.kb).map_or("", |p| p.1)
                ),
                _ => label.into(),
            }
        };
        let width = c.measure(&action, 13., 500) + 34.;
        let field_error = t.invalid_field();
        let problem = t
            .output_name(&chosen)
            .err()
            .or_else(|| field_error.map(|(_, message)| message))
            .or_else(|| {
                (t.tool == Tool::Phone
                    && (t.recipient != self.recipient || !self.recipient.ready() || !t.can_open))
                    .then_some("手机已切换或离线。")
            });
        let waiting = field_error.is_some() && t.incomplete();
        let hint = if busy {
            if t.cancelling {
                "正在取消".into()
            } else {
                format!("{label}…")
            }
        } else if !t.error.is_empty() {
            t.error.clone()
        } else if count == 0 {
            "请选择文件".into()
        } else if count == 1 && matches!(t.tool, Tool::Merge | Tool::Stitch) {
            "至少选择两个文件".into()
        } else if work == 0 {
            String::new()
        } else if work < count {
            format!("生成 {work} 份副本")
        } else if let Some(error) = problem.filter(|_| t.tool != Tool::Extract || side.h < 92.) {
            error.into()
        } else if t.tool != Tool::Phone {
            format!("副本保留在「{}」", t.col_name)
        } else {
            String::new()
        };
        c.text(
            r(17., h - 51., w - width - 52., 44.),
            &hint,
            12.,
            400,
            if t.error.is_empty()
                && (busy
                    || problem.is_none()
                    || waiting
                    || t.tool == Tool::Extract && side.h >= 92.)
            {
                SUB
            } else {
                RED
            },
        );
        let button = r(w - width - 16., h - 47., width, 36.);
        if t.cancelling
            || !busy
                && (problem.is_some()
                    || work == 0
                    || count < 2 && matches!(t.tool, Tool::Merge | Tool::Stitch))
        {
            c.round_a(button, 8., WHITE, 0.055);
            c.center(button, &action, 12.5, 500, MUTE);
        } else {
            self.action(
                c,
                button,
                t.job.clone().map_or(Action::Process, Action::CancelJob),
                &action,
                if busy { None } else { Some(0x60e0b4) },
            );
        }
        self.centers(47., json!({}), None);
    }
    pub(super) fn draw(&mut self, c: &mut Canvas) {
        let now = Instant::now();
        self.placements.begin(
            now,
            !self.reduce && !self.drop.active && self.press.is_none() && self.editor.is_none(),
        );
        self.hits.clear();
        self.inputs.clear();
        // A long scroll should not leave hundreds of decoded images in a
        // pinned shelf. Track visible keys only when the small cache fills.
        self.texture_keep = (self.textures.len() > 96).then(std::collections::HashSet::new);
        self.scroll.limits.clear();
        self.scroll.rails.clear();
        self.clip = None;
        c.start(0x0c0e13);
        let full = r(0., 0., self.width, self.height);
        let tint = if self.drop.active {
            if self.drop.over_header {
                SKY
            } else {
                MINT
            }
        } else {
            0x7699bf
        };
        if !self.has_background || !c.paint_background(full, 1.) {
            c.gradient(full, blend(0x222329, tint, 0.05), 0x191b21, 0x0c0e13, 0.4);
        }
        if self.state.visible {
            if self.state.dialog() {
                self.recent_page(c);
            } else if let Some(tool) = self.tools.take() {
                self.tool_page(c, &tool);
                self.tools = Some(tool)
            } else {
                for i in 0..48 {
                    let x = (self.width - 40.) / 48.;
                    let a = 1. - ((i as f32 + 0.5) / 24. - 1.).abs();
                    c.round_a(
                        r(20. + x * i as f32, 0., x, 1.),
                        0.,
                        if self.drop.active { tint } else { WHITE },
                        a * if self.drop.active { 0.55 } else { 0.16 },
                    );
                }
                self.body(c)
            }
            if self.menu.is_some() {
                self.scroll.rails.clear();
                self.menu(c, now);
            }
            if let Some(focused) = self.focus.as_ref() {
                if let Some(hit) = self.hits.iter().find(|h| h.action == *focused) {
                    c.rim(hit.rect.inset(1.), 7., SKY, 0.85);
                } else {
                    self.focus = None;
                }
            }
            if let (Some(t), Some((x, y))) = (&self.tip, self.xy) {
                let font = 12. * self.text_scale.clamp(1., 1.5);
                let natural = c.measure(t, font, 500);
                let width = (natural + 20.).min(self.width - 12.).max(18.);
                let lines = (natural / (width - 16.)).ceil().clamp(1., 3.) as u8;
                let height = (font * 1.52 * lines as f32 + 11.).ceil();
                let y = if y + height + 18. > self.height {
                    y - height - 9.
                } else {
                    y + 14.
                };
                let box_ = r(
                    (x - width / 2.).clamp(6., (self.width - width - 6.).max(6.)),
                    y.clamp(4., (self.height - height - 4.).max(4.)),
                    width,
                    height,
                );
                c.shadow(box_, 8., 0, 0.35, 12, 5.);
                c.round(box_, 8., 0x1e212b);
                c.rim(box_, 8., WHITE, 0.14);
                c.label(box_.inset(5.), t, font, 500, 0xf1f3f9, true, lines);
            }
        }
        if let Some(mut keep) = self.texture_keep.take() {
            for reply in self.pending.values() {
                if let Reply::Icon(key) = reply {
                    keep.insert(key.clone());
                }
            }
            self.textures.retain(|key, _| keep.contains(key));
        }
        self.placements.end();
        let _ = c.finish();
    }
}

#[test]
fn shelf_processing_uses_only_compatible_rows_and_keeps_new_output_visible() {
    fn frame(s: &mut Shelf, c: &mut Canvas, name: &str) {
        s.draw(c);
        let mut image =
            unsafe { crate::graphics::Buffer::alloc(s.width as i32, s.height as i32).unwrap() };
        c.blit(image.dc);
        image.fixture_frame(name);
    }
    let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
    s.width = 562.;
    s.height = 424.;
    s.text_scale = 1.;
    s.reduce = true;
    let mut items = (1..=9)
        .map(|n| {
            json!({"id":n.to_string(),"name":format!("验收清单 {n:02}.png"),
        "ext":".png","size":292004,"kind":"image","iconKey":format!("image:{n}")})
        })
        .collect::<Vec<_>>();
    items.push(json!({"id":"doc","name":"签收说明.docx","ext":".docx","kind":"doc"}));
    s.state = serde_json::from_value(
        json!({"visible":true,"columns":[{"id":"one","name":"交付资料","items":items}]}),
    )
    .unwrap();
    let col = s.state.columns[0].clone();
    s.tools = Tools::new(&col, col.items.clone(), s.recipient.clone());
    let mut c = Canvas::panel(562, 424, 1., &crate::data::fonts()).unwrap();
    let thumb = |c: &mut Canvas| {
        let mut px = vec![255; 48 * 60 * 4];
        for y in 10..49 {
            for x in 6..42 {
                if y % 8 < 3 && x < 43 - y % 11 {
                    let i = (y * 48 + x) * 4;
                    px[i..i + 3].copy_from_slice(&[190, 112, 40]);
                }
            }
        }
        c.bitmap(48, 60, &px)
    };
    s.textures.insert("image:1".into(), thumb(&mut c));
    for i in 0..100 {
        s.textures.insert(format!("discard:{i}"), None);
    }
    s.draw(&mut c);
    let requested = s
        .pending
        .iter()
        .filter_map(|(&id, v)| match v {
            Reply::Icon(key) => Some((id, key.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(requested.iter().any(|(_, k)| k == "image:2"));
    assert!(!requested.iter().any(|(_, k)| k == "image:9"));
    assert!(!s.textures.keys().any(|k| k.starts_with("discard:")));
    s.draw(&mut c);
    assert_eq!(requested.len(), s.pending.len());
    for (id, k) in requested {
        s.pending.remove(&id);
        s.textures.insert(k, thumb(&mut c));
    }
    assert!(s
        .hits
        .iter()
        .any(|b| b.action == Action::SetAll(Tool::ImagePdf, false)));
    s.act(Action::SetAll(Tool::ImagePdf, false));
    s.draw(&mut c);
    assert!(!s.hits.iter().any(|b| b.action == Action::Process));
    for id in ["1", "3", "5"] {
        s.act(Action::Toggle(id.into()));
    }
    s.tools.as_mut().unwrap().reorder("5", "3");
    frame(&mut s, &mut c, "shelf-pdf-order.png");
    let t = s.tools.as_ref().unwrap();
    assert_eq!(
        t.payload(&s.recipient, "job").unwrap()["itemIds"],
        json!(["1", "5", "3"])
    );
    s.scroll.y.insert("$files".into(), 40.);
    s.act(Action::Select(Tool::Compress));
    assert_eq!(s.scroll.y["$files"], 40.);
    s.tools
        .as_mut()
        .unwrap()
        .files
        .iter_mut()
        .find(|f| f.id == "3")
        .unwrap()
        .size = 100 * 1024;
    s.scroll.y.insert("$files".into(), 0.);
    frame(&mut s, &mut c, "shelf-compress-multiple.png");
    assert!(!s.hits.iter().any(|h| matches!(h.action, Action::Order(_))));
    assert_eq!(
        s.tools
            .as_ref()
            .unwrap()
            .payload(&s.recipient, "job")
            .unwrap()["itemIds"],
        json!(["1", "5"])
    );
    s.act(Action::Size(500));
    s.draw(&mut c);
    assert!(!s.hits.iter().any(|b| b.action == Action::Process));
    s.act(Action::Size(200));
    s.tools
        .as_mut()
        .unwrap()
        .files
        .iter_mut()
        .find(|f| f.id == "3")
        .unwrap()
        .size = 292004;
    s.scroll.y.insert("$files".into(), 40.);
    s.act(Action::Select(Tool::Zip));
    assert_eq!(s.scroll.y["$files"], 0.);
    s.act(Action::Select(Tool::ImagePdf));
    assert_eq!(s.scroll.y["$files"], 40.);
    s.set_field(0, "CON.pdf".into());
    s.draw(&mut c);
    assert!(!s.hits.iter().any(|b| b.action == Action::Process));
    s.set_field(0, "交付清单.pdf".into());
    s.scroll.y.insert("one".into(), 78.);
    s.act(Action::Process);
    let seq = s.serial;
    s.act(Action::Process);
    s.act(Action::CancelJob("previous".into()));
    assert!(!s.tools.as_ref().unwrap().cancelling);
    s.reply(
        &mut c,
        seq,
        true,
        json!({"names":["交付清单.pdf"],"highlightItemId":"output-1"}),
    );
    assert!(s.tools.is_none() && !s.scroll.y.contains_key("one"));
    assert_eq!(s.highlight.as_ref().unwrap().0, "output-1");
    s.height = 340.;
    let mut c = Canvas::panel(562, 340, 1., &crate::data::fonts()).unwrap();
    s.textures.clear();
    s.textures.insert("image:1".into(), thumb(&mut c));
    s.tools = Tools::new(&col, vec![col.items[0].clone()], s.recipient.clone());
    frame(&mut s, &mut c, "shelf-compress.png");
    assert!(s.hits.iter().any(|v| v.action == Action::Size(2048)));
    s.act(Action::Select(Tool::Resize));
    s.set_field(2, "32000".into());
    s.draw(&mut c);
    assert!(!s.hits.iter().any(|b| b.action == Action::Process));
    s.set_field(2, "１０００".into());
    s.draw(&mut c);
    assert!(s.hits.iter().any(|b| b.action == Action::Process));
    let doc = Item {
        id: "doc".into(),
        ext: ".pdf".into(),
        name: "合同.pdf".into(),
        size: 823045,
        exists: true,
        ..Default::default()
    };
    s.act(Action::Back);
    s.state.columns[0].items = vec![doc];
    s.show_menu("one", Some("doc"), (128., 64.));
    let at = s
        .menu
        .as_ref()
        .unwrap()
        .choices
        .iter()
        .position(|v| v.command == Cmd::Process)
        .unwrap();
    s.act(Action::Menu(at));
    assert_eq!(s.want_focus.take(), Some(3));
    let focus = s
        .pending
        .iter()
        .find_map(|(&id, m)| matches!(m, Reply::Focus(..)).then_some(id))
        .unwrap();
    s.reply(&mut c, focus, true, json!(true));
    assert_eq!(s.want_focus.take(), Some(3));
    s.set_field(3, "2-5,4".into());
    frame(&mut s, &mut c, "shelf-pages-duplicate.png");
    assert!(!s.hits.iter().any(|b| b.action == Action::Process));
    s.set_field(3, "2-5,7".into());
    frame(&mut s, &mut c, "shelf-pages.png");
    assert!(s.hits.iter().any(|b| b.action == Action::Process));
    s.set_field(3, "9,1-7,12-21".into());
    frame(&mut s, &mut c, "shelf-pages-sequence.png");
}

#[test]
fn compact_column_menu_keeps_every_action_in_reach() {
    let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
    s.width = 574.;
    s.height = 202.;
    s.text_scale = 1.;
    s.reduce = true;
    s.state=serde_json::from_value(json!({"visible":true,"phoneName":"工作手机","phoneId":"test","columns":[
        {"id":"a","name":"资料","items":[{"id":"a1","kind":"doc","exists":true},{"id":"a2","kind":"doc","exists":true}]},
        {"id":"b","name":"临时","items":[]}
    ]})).unwrap();
    s.recipient = s.state.recipient();
    s.show_menu("a", None, (172., 78.));
    let mut c = Canvas::panel(574, 202, 1., &crate::data::fonts()).unwrap();
    s.draw(&mut c);
    let menu = s.menu.as_ref().unwrap();
    assert_eq!(menu.max_scroll, 0.);
    assert!(menu.choices.len() >= 5);
    assert!(menu.choices.iter().any(|c| c.command == Cmd::Clear));
    for i in 0..menu.choices.len() {
        let hit = s.hits.iter().find(|v| v.action == Action::Menu(i)).unwrap();
        assert!(hit.rect.h >= 28.);
        let (x, y) = hit.rect.mid();
        assert_eq!(s.hit(x, y), Action::Menu(i));
    }
    s.menu = None;
    s.state.columns[0].items[0].managed = true;
    s.show_menu("a", None, (172., 78.));
    assert!(!s
        .menu
        .as_ref()
        .unwrap()
        .choices
        .iter()
        .any(|c| c.command == Cmd::Clear));
    s.pending.insert(99, Reply::Clear("资料".into(), 2));
    s.reply(&mut c, 99, true, json!(2));
    assert!(!s.feedback.as_ref().unwrap().error);
}
#[test]
fn new_item_is_visible_once_in_the_correct_scrolled_column() {
    let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
    s.width = 574.;
    s.height = 202.;
    s.text_scale = 1.;
    let column = |id: &str, first: &str| {
        let mut items = vec![json!({"id":first,"name":"表格.xlsx","exists":true})];
        items.extend(
            (1..12).map(|n| json!({"id":format!("{id}-{n}"),"name":"工作记录.txt","exists":true})),
        );
        json!({"id":id,"name":"资料","items":items})
    };
    let mut c = Canvas::panel(574, 202, 1., &crate::data::fonts()).unwrap();
    s.notify(
        "state",
        json!({"visible":true,"revision":1,"columns":[column("a","invoice"),column("b","other")]}),
    );
    s.scroll.y.insert("a".into(), 112.);
    s.scroll.y.insert("b".into(), 128.);
    s.drag_out(Action::Open("a".into(), "invoice".into()), Some("b".into()));
    let serial = s.out.back().unwrap().serial;
    s.reply(&mut c, serial, true, json!(true));
    s.draw(&mut c);
    assert_eq!(s.scroll.y["a"], 112.);
    assert_eq!(s.scroll.y["b"], 128.);
    s.notify(
        "state",
        json!({"visible":true,"revision":2,"columns":[column("a","next"),column("b","invoice")]}),
    );
    s.draw(&mut c);
    assert_eq!(s.scroll.y["a"], 112.);
    assert_eq!(s.scroll.y["b"], 0.);
    assert!(s
        .hits
        .iter()
        .any(|h| h.action == Action::Open("b".into(), "invoice".into())));
    s.scroll.y.insert("b".into(), 80.);
    s.draw(&mut c);
    assert_eq!(s.scroll.y["b"], 80.);
}
#[test]
fn shelf_undo_control_never_retargets_the_next_drop() {
    let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
    s.text_scale = 1.;
    s.width = 780.;
    s.height = 242.;
    s.notify(
        "state",
        json!({"revision":1,"visible":true,"columns":[{"id":"a","name":"工作资料"}]}),
    );
    let mut c = Canvas::panel(780, 242, 1., &crate::data::fonts()).unwrap();
    let receipt = |key| json!({"message":"移入 2 项，复制 1 项","moved":true,"highlightItemId":key,"remaining":5000});
    s.notify("feedback", receipt("one"));
    s.draw(&mut c);
    let original = Action::Undo("one".into());
    let at = s
        .hits
        .iter()
        .find(|h| h.action == original)
        .unwrap()
        .rect
        .mid();
    s.notify("feedback", receipt("two"));
    s.draw(&mut c);
    let action = s.hit(at.0, at.1);
    assert_eq!(action, Action::Undo("two".into()));
    let before = s.out.len();
    s.act(original);
    assert_eq!(s.out.len(), before);
    s.act(action.clone());
    s.act(action);
    assert_eq!(s.out.len(), before + 1);
    let sent = codec::decode(&s.out.back().unwrap().bytes).unwrap();
    assert_eq!(sent["method"], "restoreItem");
    assert_eq!(sent["arguments"], json!({"itemId":"two"}));
}
#[test]
fn pasted_text_is_identifiable_without_opening_the_clipboard_or_an_extra_menu() {
    let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
    s.width = 364.;
    s.height = 210.;
    s.text_scale = 1.;
    s.reduce = true;
    s.state=serde_json::from_value(json!({"visible":true,"columns":[{"id":"a","name":"临时文件","items":[
        {"id":"text","contentType":"text","clipWhen":"12/28 09:23:18","characters":74,"ext":".txt","managed":true,"name":"文字片段-20261228-092318.txt","kind":"doc"}
    ]}]})).unwrap();
    let mut c = Canvas::panel(364, 210, 1., &crate::data::fonts()).unwrap();
    s.draw(&mut c);
    assert!(s.hits.iter().any(|v| v.action == Action::Paste("a".into())));
    assert!(!s
        .hits
        .iter()
        .any(|v| matches!(v.action, Action::ColMenu(_))));
    assert!(s.hits.iter().any(|v| v.label == "复制文字"));
    let mut image = unsafe { crate::graphics::Buffer::alloc(364, 210).unwrap() };
    c.blit(image.dc);
    image.fixture_frame("shelf-text.png");
    s.state.columns[0].items.push(Item {
        id: "shortcut".into(),
        kind: "app".into(),
        ext: ".lnk".into(),
        name: "工具".into(),
        exists: true,
        ..Default::default()
    });
    s.show_menu("a", Some("shortcut"), (90., 80.));
    let choices = &s.menu.as_ref().unwrap().choices;
    assert!(choices
        .iter()
        .all(|v| !matches!(v.command, Cmd::Send | Cmd::Process)));
}
#[test]
fn shelf_name_keeps_the_version_with_the_extension_without_changing_the_path() {
    let mut c = Canvas::panel(574, 202, 1., &crate::data::fonts()).unwrap();
    let name = "第四季度销售报表_复核版_03.xlsx";
    let (a, b) = file_lines(&mut c, name, 150., 13.).unwrap();
    assert_eq!(a, "第四季度销售报表_");
    assert_eq!(b, "复核版_03.xlsx");
    assert_eq!(format!("{a}{b}"), name);
    assert!(file_lines(&mut c, name, 45., 13.).is_none());
}
#[test]
fn shelf_refresh_never_reinterprets_copy_as_remove() {
    let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
    s.text_scale = 1.;
    s.state = serde_json::from_value(
        json!({"visible":true,"revision":2,"activeColumnId":"a","columns":[
            {"id":"a","name":"工作资料","icon":"folder","items":[
              {"id":"doc","name":"会议纪要.docx","kind":"doc","exists":true,"managed":true}]},
            {"id":"b","name":"临时中转","icon":"folder","items":[]}
        ]}),
    )
    .unwrap();
    s.height = 202.;
    let mut c = Canvas::panel(574, 202, 1., &crate::data::fonts()).unwrap();
    s.draw(&mut c);
    let copy = Action::Copy("a".into(), "doc".into());
    let dismiss = Action::Forget("a".into(), "doc".into());
    let menu = Action::ItemMenu("a".into(), "doc".into());
    assert_eq!(s.hit(35., 77.), Action::Name("a".into()));
    assert_eq!(s.hit(230., 117.), copy);
    assert_eq!(s.hit(261., 117.), menu);
    // Keeping hover affordances off the idle row must not move the
    // primary target when focus shifts between the icon and the menu.
    let hit = s.hit(104., 117.);
    s.hover = hit.clone();
    assert_eq!(s.dwell_tip(104., 117.), None);
    s.state.columns[0].items[0].size = 2048;
    s.draw(&mut c);
    assert!(s.dwell_tip(104., 117.).is_some_and(|t| t.contains("2 KB")));
    assert_eq!(s.dwell_tip(230., 117.), None);
    s.hover = Action::None;
    s.focus = Some(menu.clone());
    s.draw(&mut c);
    assert_eq!(s.hit(104., 117.), hit);
    assert_eq!(s.hit(261., 117.), menu);
    assert_eq!(s.focus.as_ref(), Some(&menu));
    assert_ne!(s.hit(245., 117.), Action::Open("a".into(), "doc".into()));
    s.focus = Some(copy.clone());
    s.state.columns[0].items[0].exists = false;
    s.draw(&mut c);
    assert!(s.focus.is_none());
    assert_ne!(s.hit(230., 117.), copy);
    assert_eq!(s.hit(260., 117.), dismiss);
    assert!(!s.hits.iter().any(|v| v.action == menu));
    let count = s.out.len();
    s.act(copy);
    assert_eq!(s.out.len(), count);
    s.act(dismiss);
    let last = codec::decode(&s.out.back().unwrap().bytes).unwrap();
    assert_eq!(last["method"], "forgetMissing");
}
