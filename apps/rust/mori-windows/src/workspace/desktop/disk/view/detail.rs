use super::*;
impl Disk {
    pub(super) fn compact_detail(&self, ui: &mut Ui, tree: &Index, b: R) {
        let Some(i) = self.tiles.selected else {
            return;
        };
        let p = ui.p;
        let rev = self.tiles.revision;
        let name = tree.label(i);
        let amount = bytes(tree.nodes[i].used);
        ui.mark(
            r(b.x, b.y + 4., 32., 34.),
            Action::Disk(Button::BackToRank),
            "back",
            16.,
            p.muted,
        );
        let mut right = b.x + b.w;
        let mut buttons = vec![(Button::Node(rev, i, NodeOp::Reveal), "material:folder_open_rounded")];
        if self.removable(i) {
            buttons.push((Button::Node(rev, i, NodeOp::Recycle), "delete"));
        }
        for (cmd, key) in buttons {
            right -= 36.;
            ui.mark(
                r(right, b.y + 4., 34., 34.),
                Action::Disk(cmd),
                key,
                16.,
                if key == "delete" { p.danger } else { p.ink },
            );
        }
        let sw = ui.c.measure(&amount, 13., 600) + 3.;
        ui.c.file_name(
            r(b.x + 37., b.y, right - b.x - sw - 47., b.h),
            &name,
            13.,
            600,
            p.ink,
        );
        ui.c.text(r(right - sw - 4., b.y, sw, b.h), &amount, 13., 600, p.muted);
    }
    pub(super) fn selected_detail(&self, ui: &mut Ui, tree: &Index, side: R, id: usize) {
        let p = ui.p;
        let x = side.x + 7.;
        let width = side.w - 14.;
        let right = x + width;
        let bottom = side.y + side.h;
        let file = tree.file(id);
        let node = &tree.nodes[id];
        let g = self.tiles.revision;
        let can_delete = self.removable(id);
        let mut y = side.y + 5.;
        ui.separator(r(side.x, side.y, side.w, 1.));
        let scope = self.tiles.ranking_scope();
        let back_label = if scope != self.tiles.root && scope < tree.nodes.len() {
            tree.label(scope)
        } else {
            "占用排行".to_owned()
        };
        let back = r(x - 4., y, width.min(138.), 30.);
        ui.choice(
            back,
            Action::Disk(Button::BackToRank),
            &back_label,
            "material:arrow_back_rounded",
            false,
        );
        y += 37.;
        let key = if file.dir { "folder" } else { "file" };
        let name = file.label();
        if file.dir {
            ui.c.icon(key, x + 12., y + 13., 23., Some(0xdd9226));
        } else {
            ui.c.file_mark(&name, x + 12., y + 13., 24.);
        }
        ui.c.file_name(r(x + 31., y, width - 32., 26.), &name, 15., 600, p.ink);
        y += 31.;
        let amount = bytes(node.used);
        let sw = ui.c.measure(&amount, 18., 600) + 3.;
        ui.c.text(r(x, y, sw, 29.), &amount, 18., 600, p.ink);
        let total = tree.nodes[0].used.max(1);
        let percent = (node.used as f64 * 100. / total as f64).min(100.);
        let share_label = if percent > 0. && percent < 0.1 {
            "占已扫描 < 0.1%".to_owned()
        } else {
            format!("占已扫描 {percent:.1}%")
        };
        ui.c.text(
            r(x + sw + 6., y + 1., width - sw - 8., 28.),
            &share_label,
            12.5,
            500,
            p.muted,
        );
        y += 33.;
        let ratio = (percent / 100.) as f32;
        ui.c.round(r(x, y, width, 5.), 2.5, p.line);
        ui.c.round(r(x, y, (width * ratio).max(2.5), 5.), 2.5, p.accent);
        y += 14.;
        let slot = if bottom - y < 116. { 31. } else { 34. };
        if y + slot <= bottom {
            if can_delete {
                let gap = 6.;
                let half = (width - gap) * 0.5;
                let open = r(x, y, half, slot);
                ui.c.rim(open, 8., p.line, 0.8);
                ui.hit(Action::Disk(Button::Node(g, id, NodeOp::Reveal)), open, 8.);
                ui.c.center(open, "打开位置", 13., 500, p.ink);

                let del = r(x + half + gap, y, right - (x + half + gap), slot);
                ui.c.round_a(del, 8., p.danger, 0.12);
                ui.hit(Action::Disk(Button::Node(g, id, NodeOp::Recycle)), del, 8.);
                ui.c.center(del, "移入回收站", 13., 600, p.danger);
            } else {
                let open = r(x, y, width, slot);
                ui.c.rim(open, 8., p.line, 0.8);
                ui.hit(Action::Disk(Button::Node(g, id, NodeOp::Reveal)), open, 8.);
                ui.c.center(open, "打开位置", 13., 500, p.ink);
            }
            y += slot + 10.;
        }
        if y + 61. > bottom {
            return;
        }
        ui.separator(r(x, y, width, 1.));
        y += 8.;
        if file.dir {
            ui.c.text(r(x, y, width, 21.), "最大子项", 12.5, 600, p.muted);
            y += 24.;
            for &i in &self.tiles.top_children {
                if y + 30. > bottom {
                    break;
                }
                let value = bytes(tree.nodes[i].used);
                let sw = ui.c.measure(&value, 12., 500) + 2.;
                let rect = r(x, y, width, 30.);
                ui.hit(Action::Disk(Button::Rank(g, i)), rect, 6.);
                ui.c.file_name(
                    r(x + 2., y, width - sw - 10., 30.),
                    &tree.label(i),
                    12.5,
                    500,
                    p.ink,
                );
                ui.c.text(r(right - sw, y, sw, 30.), &value, 12., 500, p.muted);
                y += 31.;
            }
        } else {
            ui.c.label(
                r(x, y, width, bottom - y),
                &file.path.to_string_lossy(),
                12.,
                400,
                p.muted,
                false,
                ((bottom - y) / 15.).clamp(1., 6.) as u8,
            );
        }
    }
}
