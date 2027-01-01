//! Existing entries keep their stored colour, including legacy swatches
//! outside the palette. Changing the name alone never resets the colour.
use super::*;
use library::{Category, Manage, Op};
const COLORS: [(u32, &str); 7] = [
    (0x10b981, "绿色"),
    (0x3b82f6, "蓝色"),
    (0x8b5cf6, "紫色"),
    (0x0ea5e9, "天蓝色"),
    (0xec4899, "粉色"),
    (0x14b8a6, "青色"),
    (0x64748b, "灰色"),
];

pub(super) struct CategoryEdit {
    original: Option<Category>,
    color: u32,
}
impl App {
    pub(in super::super) fn category_editor(&mut self, original: Option<Category>) {
        let mut panel = Panel::new(if original.is_some() {
            "重命名分类"
        } else {
            "新建分类"
        });
        let color = original.as_ref().map_or(COLORS[0].0, |row| row.color);
        panel.text = Some(
            original
                .as_ref()
                .map_or_else(String::new, |row| row.name.clone()),
        );
        panel.category = Some(CategoryEdit { original, color });
        panel.add("保存", |_, _| {});
        for (_, name) in COLORS {
            panel.add(name, |_, _| {})
        }
        self.panel = Some(panel)
    }
    pub(in super::super) fn remove_category(&mut self, cat: Category) {
        let mut p = Panel::confirm("删除分类", "删除", {
            let key = cat.id.clone();
            move |app| app.request_library(Op::Manage(Manage::RemoveCategory(key)))
        });
        p.description = Some(format!(
            "删除「{}」后，其中的收藏会保留在「未分类」。",
            cat.name
        ));
        self.panel = Some(p)
    }
    pub(super) fn category_choice(&mut self, i: usize) {
        if self.records.saving {
            return;
        }
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let Some(editor) = panel.category.as_mut() else {
            return;
        };
        if i != 0 {
            if let Some((color, _)) = COLORS.get(i - 1) {
                editor.color = *color
            }
            return;
        }
        let name = panel.text.as_deref().unwrap_or_default().trim();
        if name.is_empty() || name.encode_utf16().count() > 40 || name.chars().any(char::is_control)
        {
            self.error = Some("分类名称需为 1 至 40 个字符。");
            return;
        }
        if editor
            .original
            .as_ref()
            .is_some_and(|row| row.name == name && row.color == editor.color)
        {
            self.panel = None;
            return;
        }
        let save = Manage::Category(editor.original.clone(), name.into(), editor.color);
        self.request_library(Op::Manage(save));
        if let Some(p) = self.panel.as_mut() {
            p.saving_details = self.records.saving
        }
    }
}
impl Panel {
    pub fn saving_category(&self) -> bool {
        self.category.is_some() && self.saving_details
    }
    pub fn is_category(&self) -> bool {
        self.category.is_some()
    }
}
impl CategoryEdit {
    pub(super) fn draw(&self, ui: &mut Ui, area: R, text: &str, saving: bool) {
        let p = ui.p;
        let w = (area.w - 40.).min(382.);
        let h = (area.h - 16.).min(274.);
        let box_ = r(
            area.mid().0 - 0.5 * w,
            (area.mid().1 - 0.5 * h - 16.).max(area.y + 6.),
            w,
            h,
        );
        ui.c.shadow(box_, 16., 0, 0.18, 15, 6.);
        ui.c.round(box_, 16., p.paper);
        ui.c.rim(box_, 16., p.line, 0.82);
        ui.inputs.areas.push((Action::PanelBody, box_));
        let x = box_.x + 24.;
        let width = w - 48.;
        let title = if self.original.is_some() {
            "重命名分类"
        } else {
            "新建分类"
        };
        ui.c.text(r(x, box_.y + 17., width, 32.), title, 20., 600, p.ink);
        let top = box_.y + 58.;
        ui.c.text(r(x, top, width, 19.), "分类名称", 12.5, 600, p.muted);
        let field = r(x, top + 23., width, 48.);
        ui.c.stroke_round(field, 11., p.accent, 1.4);
        ui.inputs.edit = Some(r(x + 14., field.mid().1 - 12., width - 28., 24.));
        ui.inputs.edit_tint = Some(p.paper);
        ui.inputs.edit_hint = Some("分类名称");
        if !saving {
            ui.inputs.areas.push((Action::Edit, field));
        }
        let y = top + 84.;
        ui.c.text(r(x, y, width, 20.), "标记色", 12.5, 600, p.muted);
        let step = (width / 7.).min(36.);
        for (i, (color, _)) in COLORS.iter().enumerate() {
            let slot = r(x - 3. + step * i as f32, y + 20., step, 32.);
            let (cx, cy) = slot.mid();
            ui.c.round(r(cx - 13., cy - 13., 26., 26.), 13., *color);
            if *color == self.color {
                ui.c.icon("check", cx, cy, 16., Some(0xffffff))
            }
            if !saving {
                ui.hit(Action::Choice(i + 1), slot, 14.);
            }
        }
        let save = r(box_.x + w - 78., box_.y + h - 55., 60., 36.);
        ui.hit(Action::ClosePanel, save.offset(-70., 0.), 8.);
        ui.c.center(save.offset(-70., 0.), "取消", 14., 500, p.action);
        ui.primary(
            save,
            Action::Choice(0),
            "保存",
            "",
            !saving && !text.trim().is_empty(),
        );
    }
}
