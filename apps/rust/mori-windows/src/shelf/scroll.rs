//! Every visible scroll thumb uses the same range for painting and input.
//! The ID survives layout changes. A stale drag can never activate a row.
use super::*;
use crate::graphics::r;

pub(super) const COLUMNS: &str = "$columns";
pub(super) const MENU: &str = "$menu";
pub(super) struct Rail {
    key: String,
    area: R,
    thumb: R,
    max: f32,
}
impl Rail {
    fn coordinate(&self, x: f32, y: f32) -> (f32, f32, f32, f32) {
        if self.key == COLUMNS {
            (x, self.area.x, self.area.w, self.thumb.w)
        } else {
            (y, self.area.y, self.area.h, self.thumb.h)
        }
    }
    fn origin(&self) -> f32 {
        if self.key == COLUMNS {
            self.thumb.x
        } else {
            self.thumb.y
        }
    }
}

impl Shelf {
    pub(super) fn rail(&mut self, c: &Canvas, key: &str, b: R, content: f32, pos: f32) {
        let across = key == COLUMNS;
        let len = if across { b.w } else { b.h };
        if content <= len || len < 30. {
            return;
        }
        let max = content - len;
        let size = (len * len / content).max(18.);
        let offset = (len - size) * (pos / max).clamp(0., 1.);
        let area = if across {
            r(b.x, b.y - 7., b.w, 7.)
        } else {
            r(b.x + b.w - 7., b.y, 7., b.h)
        };
        if let Some(mask) = self.clip {
            let mid = area.mid();
            if !mask.contains(mid.0, mid.1) {
                return;
            }
        }
        let held = self.scroll.grab.as_ref().is_some_and(|g| g.0 == key);
        let hot = held
            || self.xy.is_some_and(|(x, y)| area.contains(x, y))
                && (key == MENU || self.menu.is_none());
        let thickness = if hot {
            4.
        } else if across {
            2.
        } else {
            3.
        };
        let thumb = if across {
            r(b.x + offset, b.y - 1. - thickness, size, thickness)
        } else {
            r(b.x + b.w - 1. - thickness, b.y + offset, thickness, size)
        };
        c.round_a(
            thumb,
            thickness / 2.,
            0xffffff,
            if held {
                0.68
            } else if hot {
                0.46
            } else if across {
                0.23
            } else {
                0.20
            },
        );
        self.scroll.rails.push(Rail {
            key: key.into(),
            area,
            thumb,
            max,
        });
    }
    pub(super) fn over_rail(&self, x: f32, y: f32) -> bool {
        self.scroll.rails.iter().any(|r| r.area.contains(x, y))
    }
    pub(super) fn grab_rail(&mut self, x: f32, y: f32) -> bool {
        let Some(rail) = self
            .scroll
            .rails
            .iter()
            .rev()
            .find(|r| r.area.contains(x, y))
        else {
            return false;
        };
        let (pos, _, _, thumb) = rail.coordinate(x, y);
        let delta = pos - rail.origin();
        self.scroll.grab = Some((
            rail.key.clone(),
            if (0.0..thumb).contains(&delta) {
                delta / thumb
            } else {
                0.5
            },
        ));
        self.scroll.glide = None;
        self.press = None;
        self.tip = None;
        self.tip_due = None;
        self.focus = None;
        self.hover_to(Action::None);
        self.pull_rail(x, y);
        true
    }
    pub(super) fn pull_rail(&mut self, x: f32, y: f32) -> bool {
        let Some((key, fraction)) = &self.scroll.grab else {
            return false;
        };
        let Some(rail) = self.scroll.rails.iter().find(|v| &v.key == key) else {
            return true;
        };
        let (p, start, len, size) = rail.coordinate(x, y);
        let pos = ((p - start - size * fraction) / (len - size).max(1.)).clamp(0., 1.) * rail.max;
        match key.as_str() {
            COLUMNS => self.scroll.x = pos,
            MENU => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.scroll = pos;
                }
            }
            _ => {
                if let Some(y) = self.scroll.y.get_mut(key) {
                    *y = pos;
                }
            }
        }
        true
    }
    pub(super) fn move_order(&mut self, now: Instant) -> bool {
        use super::tools::FILE_LINE;
        let due = self.scroll.order_due.take();
        let Some((x, y)) = self.xy else { return false };
        let folders = self.state.dialog()
            && self.places.depth == 0
            && self
                .press
                .as_ref()
                .is_some_and(|p| p.dragged && matches!(p.act, Action::Place("visit", _)));
        let key = if folders { "$places:0" } else { "$files" };
        if !folders && self.tools.as_ref().is_none_or(|t| t.order_drag.is_none()) {
            return false;
        }
        let Some((_, area, limit)) = self.scroll.limits.iter().find(|v| v.0 == key) else {
            return false;
        };
        let line = if folders {
            self.scroll.picker_lines[0].max(1.)
        } else {
            FILE_LINE
        };
        if x < area.x - 8.
            || x > area.x + area.w + 8.
            || y < area.y - 24.
            || y > area.y + area.h + 24.
            || area.h < 28.
        {
            return false;
        }
        let pos = self.scroll.y.entry(key.into()).or_default();
        self.scroll.order_start.get_or_insert((key, *pos));
        let edge = (area.h * 0.2).min(23.);
        let dir = if y < area.y + edge && *pos > 0. {
            -1
        } else if y >= area.y + area.h - edge && *pos < *limit {
            1
        } else {
            0
        };
        let mut moved = false;
        if dir != 0 {
            let at = due
                .filter(|v| v.0 == dir)
                .map_or(now + Duration::from_millis(260), |v| v.1);
            if now >= at {
                moved = slide(pos, line * dir as f32, *limit);
                if (dir < 0 && *pos > 0.) || (dir > 0 && *pos < *limit) {
                    self.scroll.order_due = Some((dir, now + Duration::from_millis(108)));
                }
            } else {
                self.scroll.order_due = Some((dir, at));
            }
        }
        let offset =
            ((y - area.y).clamp(0., area.h - 1.) + *pos).min((area.h + *limit - 7.).max(0.));
        if folders {
            let clamped = (offset / line) as usize;
            if let Some(item) = self.places.rows.get(clamped) {
                let next = Action::Place("visit", item.id.clone());
                moved |= self.hover != next;
                self.hover = next;
            }
            return moved;
        }
        let Some(tool) = self.tools.as_mut() else {
            return false;
        };
        let Some(id) = tool.order_drag.as_ref() else {
            return false;
        };
        let target = tool
            .order()
            .nth((offset / FILE_LINE) as usize)
            .filter(|f| f.id != *id)
            .map(|f| f.id.clone());
        if let Some(to) = target {
            let from = id.clone();
            tool.reorder(&from, &to);
            moved = true;
        }
        moved
    }
    pub(super) fn finish_order(&mut self, cancel: bool) {
        self.scroll.order_due = None;
        if let Some((key, start)) = self.scroll.order_start.take().filter(|_| cancel) {
            self.scroll.y.insert(key.into(), start);
            self.scroll.repoint = true;
        }
        if let Some(start) = self.scroll.column_start.take().filter(|_| cancel) {
            self.scroll.x = start.clamp(0., self.scroll.max_x);
            self.scroll.repoint = true;
        }
        if let Some(t) = self.tools.as_mut() {
            t.finish_order(cancel);
        }
    }
    pub(super) fn cancel_pointer(&mut self) -> bool {
        let active = self.press.is_some()
            || self.scroll.grab.is_some()
            || self.scroll.order_start.is_some()
            || self.scroll.column_start.is_some();
        self.press = None;
        self.scroll.grab = None;
        if self.drop.kind == "column" {
            self.drag_state(&Value::Null);
        }
        self.finish_order(true);
        if active {
            self.tip = None;
            self.tip_due = None;
            self.scroll.repoint = true;
        }
        active
    }
    pub(super) fn roll(&mut self, x: f32, y: f32, amount: f32, horizontal: bool) -> bool {
        if self.scroll.grab.is_some() || self.press.is_some() || amount == 0. {
            return false;
        }
        let moved = if let Some(menu) = &mut self.menu {
            slide(
                &mut menu.scroll,
                crate::window::list_wheel(amount, 52., self.height - 16.),
                menu.max_scroll,
            )
        } else {
            let across = self.scroll.max_x > 0. && !self.state.dialog() && self.tools.is_none();
            let target = self.scroll.limits.iter().rev().find(|(id, b, max)| {
                *max > 0.
                    && b.contains(x, y)
                    && (!across
                        || id.starts_with('$')
                        || (y >= b.y + ShelfLayout::new(self.text_scale).heading
                            && y < self.height - 7.))
            });
            if let Some((key, area, limit)) = target.filter(|_| !horizontal) {
                let step = if self.state.dialog() {
                    let recent = matches!(key.as_str(), "$recent" | "$stored");
                    let line = self.scroll.picker_lines[usize::from(recent)].max(1.);
                    // Leave a row of overlap on small lists. Fractional
                    // trackpad deltas still travel a fractional distance.
                    line * ((area.h / line).round() - 1.).clamp(1., 2.)
                } else {
                    74.
                };
                slide(
                    self.scroll.y.entry(key.clone()).or_default(),
                    crate::window::list_wheel(amount, step, area.h),
                    *limit,
                )
            } else if across {
                self.scroll.glide = None;
                slide(&mut self.scroll.x, amount * 94., self.scroll.max_x)
            } else {
                false
            }
        };
        if moved {
            self.tip = None;
            self.tip_due = None;
            self.scroll.repoint = true;
        }
        moved
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({"visible":true,"phoneName":"工作手机","phoneId":"32","phoneGeneration":34,
            "standalone":true,"activeColumnId":"a","columns":(["a","b","c","d","e"]).into_iter().map(|col|{
                json!({"id":col,"name":col,"items":(0..12).map(|i|json!({"id":format!("{col}{i}"),"kind":"doc","name":format!("项目记录{i}.docx"),"exists":true,"managed":true})).collect::<Vec<_>>()})
            }).collect::<Vec<_>>()})
    }
    #[test]
    fn cancelling_autoscroll_restores_only_the_dragged_viewport() {
        let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        s.scroll.y.insert("$files".into(), 96.);
        s.scroll.y.insert("$places:0".into(), 80.);
        s.scroll.order_start = Some(("$places:0", 24.));
        assert!(s.cancel_pointer());
        assert_eq!(s.scroll.y["$places:0"], 24.);
        assert_eq!(s.scroll.y["$files"], 96.);
        s.scroll.max_x = 420.;
        s.scroll.x = 375.;
        s.scroll.column_start = Some(90.);
        s.drop.active = true;
        s.drop.kind = "column".into();
        assert!(s.cancel_pointer());
        assert_eq!(s.scroll.x, 90.);
        assert!(!s.drop.active);
        assert!(!s.cancel_pointer());
    }
    #[test]
    fn batch_order_reaches_offscreen_files_and_escape_restores_the_initial_order() {
        let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        s.width = 562.;
        s.height = 424.;
        s.text_scale = 1.;
        s.reduce = true;
        s.notify("state", sample());
        let col = &s.state.columns[0];
        s.tools = Tools::new(col, col.items.clone(), s.recipient.clone());
        let mut canvas = Canvas::panel(562, 424, 1., &crate::data::fonts()).unwrap();
        s.draw(&mut canvas);
        let list = s.scroll.limits.iter().find(|v| v.0 == "$files").unwrap().1;
        s.tools.as_mut().unwrap().begin_order("a0");
        s.xy = Some((list.x + list.w - 14., list.y + list.h - 6.));
        let start = Instant::now();
        assert!(s.move_order(start));
        assert_eq!(s.scroll.y["$files"], 0.);
        for i in 1..=9 {
            s.move_order(start + Duration::from_millis(i * 300));
        }
        assert!(s.scroll.order_due.is_none() && s.scroll.y["$files"] > 0.);
        assert_eq!(s.tools.as_ref().unwrap().files.last().unwrap().id, "a0");
        s.draw(&mut canvas);
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            let mut pixels = canvas.snapshot().unwrap().to_vec();
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            let file =
                std::fs::File::create(std::path::PathBuf::from(dir).join("shelf-batch-order.png"))
                    .unwrap();
            let mut out = png::Encoder::new(file, 562, 424);
            out.set_color(png::ColorType::Rgba);
            out.write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        s.finish_order(true);
        assert_eq!(s.tools.as_ref().unwrap().files[0].id, "a0");
        assert_eq!(s.scroll.y["$files"], 0.);
        assert!(s.scroll.order_due.is_none());
    }
    #[test]
    fn inbox_updates_preserve_a_scrolled_file_and_the_folder_position() {
        let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        s.width = 356.;
        s.height = 380.;
        s.text_scale = 1.;
        let mut state = sample();
        state["dialogMode"] = json!("open");
        s.notify("state", state);
        let old = (0..10)
            .map(|i| json!({"id":format!("id{i}"),"name":format!("文档{i}.pdf")}))
            .collect::<Vec<_>>();
        s.present_recents(json!(old));
        s.scroll.y.insert("$recent".into(), 101.);
        s.scroll.y.insert("$places:0".into(), 35.);
        let mut arrivals = old;
        arrivals.insert(
            0,
            json!({"id":"camera","name":"照片.jpg","source":"手机接收"}),
        );
        s.notify("recentArrival", json!(arrivals));
        assert_eq!(s.scroll.y["$recent"], 101. + s.scroll.picker_lines[1]);
        assert_eq!(s.scroll.y["$places:0"], 35.);
        s.scroll.y.insert("$recent".into(), 0.);
        arrivals.insert(
            0,
            json!({"id":"new","name":"新材料.docx","source":"手机接收"}),
        );
        s.notify("recentArrival", json!(arrivals));
        assert_eq!(s.scroll.y["$recent"], 0.);
        assert_eq!(s.recents.files[0].id, "new");
    }
    #[test]
    fn picker_allocates_whole_folders_and_files_across_short_heights() {
        let mut shelf = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        shelf.places.rows.resize(8, Default::default());
        shelf.width = 288.;
        for h in [190., 220., 309., 310., 380., 404., 548.] {
            for size in [1., 1.25, 1.5, 2.25] {
                shelf.height = h;
                shelf.text_scale = size;
                let [scale, head, switch, row, folders, item] = shelf.layout_picker();
                let count = (h - head - switch - folders - 17.) / item;
                assert!(
                    item >= 40. * scale && count >= 0.999 && (count - count.round()).abs() < 0.001
                );
                assert!(folders >= row && (folders / row - (folders / row).round()).abs() < 0.001);
                shelf.scroll.y.insert("$recent".into(), item * 2.);
                shelf.height = h + 8.;
                let new_height = shelf.layout_picker()[5];
                assert!((shelf.scroll.y["$recent"] - new_height * 2.).abs() < 0.01);
            }
        }
    }
    #[test]
    fn picker_ranks_matching_shelf_files_without_selecting_a_replacement() {
        let mut shelf = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        let mut data = sample();
        data["dialogMode"] = json!("open");
        data["columns"][1]["items"][3]["name"] = json!("封面.PNG");
        data["columns"][2]["items"][0]["name"] = json!("附件.png");
        data["uploadTypes"] = json!(["png"]);
        shelf.notify("state", data.clone());
        assert_eq!(shelf.recents.stored[0].id, "b3");
        assert_eq!(shelf.recents.stored[1].id, "c0");
        assert_eq!(shelf.recents.stored[2].id, "a0");
        shelf.tab = 1;
        shelf.scroll.y.insert("$stored".into(), 90.);
        let row = Action::RecentItem(Some("b".into()), "b3".into());
        shelf.press = Some(Press {
            act: row.clone(),
            x: 60.,
            y: 210.,
            dragged: false,
        });
        shelf.focus = Some(row);
        shelf.notify("fileTypes", json!(["docx"]));
        assert!(shelf.press.is_none() && shelf.focus.is_none());
        assert_eq!(shelf.tab, 1);
        assert!(!shelf.scroll.y.contains_key("$stored"));
        assert_eq!(shelf.recents.stored[0].id, "a0");
        shelf.notify("fileTypes", json!([]));
        assert_eq!(shelf.recents.stored[15].id, "b3");
        assert!(!shelf
            .pending
            .values()
            .any(|r| matches!(r, Reply::Use { .. })));
    }
    #[test]
    fn fresh_shelf_file_is_one_click_away_only_in_a_compatible_open_dialog() {
        for (mode, ext, tab) in [
            ("open", "png", 1),
            ("open", "pdf", 0),
            ("save", "png", 0),
            ("folder", "png", 0),
        ] {
            let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
            let mut data = sample();
            data["dialogMode"] = json!(mode);
            data["uploadTypes"] = json!([ext]);
            data["firstUpload"] = json!("b3");
            data["columns"][1]["items"][3]["name"] = json!("预览.PNG");
            s.notify("state", data.clone());
            assert_eq!(s.tab, tab);
            if tab == 1 {
                assert_eq!(s.recents.stored[0].id, "b3");
                assert!(!s.pending.values().any(|v| matches!(v, Reply::Use { .. })));
                s.tab = 0;
                s.notify("state", data);
                assert_eq!(s.tab, 0);
            }
        }
    }
    #[test]
    fn picker_tabs_keep_their_scroll_and_only_request_the_pointed_picture() {
        let mut shelf = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        shelf.width = 356.;
        shelf.height = 380.;
        shelf.text_scale = 1.;
        shelf.reduce = true;
        let mut state = sample();
        state["dialogMode"] = json!("open");
        shelf.notify("state", state);
        let mut c = Canvas::panel(356, 380, 1., &crate::data::fonts()).unwrap();
        let serial = shelf
            .pending
            .iter()
            .find_map(|(&n, r)| matches!(r, Reply::Recent(_)).then_some(n))
            .unwrap();
        let places = shelf
            .pending
            .iter()
            .find_map(|(&n, r)| matches!(r, Reply::Places(..)).then_some(n))
            .unwrap();
        shelf.reply(
            &mut c,
            places,
            true,
            json!({"rows":[
                {"id":"p1","name":"我的图片","pinned":true},
                {"id":"p2","name":"常用文档","pinned":true,"parent":"工作"},
                {"id":"p3","name":"常用文档","pinned":true,"parent":"个人"},
                {"id":"p4","name":"下载","pinned":true},
                {"id":"p5","name":"临时文件","pinned":true}
            ]}),
        );
        let mut entries = vec![
            json!({"id":"shot","source":"截图","name":"截图 10:20:36","parent":"2026-12-27 · 1080 × 640","iconKey":"recent:shot"}),
            json!({"id":"a","source":"文档","name":"笔记.pdf","parent":"工作 › 常用文档","distinguish":true}),
            json!({"id":"b","source":"文档","name":"笔记.pdf","parent":"个人 › 常用文档","distinguish":true}),
            json!({"id":"dir","source":"已打开","folder":true,"name":"周报","parent":"办公资料"}),
        ];
        entries.extend((0..12).map(
            |i| json!({"id":format!("test{i}"),"source":"桌面","name":format!("方案 {i}.xlsx")}),
        ));
        shelf.reply(&mut c, serial, true, json!(entries));
        shelf.draw(&mut c);
        assert!(!shelf.pending.values().any(|r| matches!(r, Reply::Icon(_))));
        assert_eq!(shelf.hit(80., 61.), Action::Place("visit", "p1".into()));
        assert_eq!(shelf.hit(323., 61.), Action::Place("enter", "p1".into()));
        let action = shelf.hit(88., 214.);
        assert_eq!(action, Action::RecentItem(None, "shot".into()));
        shelf.hover_to(action);
        shelf.draw(&mut c);
        let request = shelf
            .pending
            .iter()
            .find_map(|(&n, r)| matches!(r,Reply::Icon(id) if id=="recent:shot").then_some(n))
            .unwrap();
        let mut pixels = vec![255u8; 80 * 48 * 4];
        for row in [6, 14, 22, 30, 38] {
            for y in row..row + 3 {
                for x in 6..66 {
                    let p = (y * 80 + x) * 4;
                    pixels[p..p + 4].copy_from_slice(&[195, 107, 28, 255]);
                }
            }
        }
        use base64::Engine;
        let mut bytes = vec![];
        let mut png = png::Encoder::new(&mut bytes, 80, 48);
        png.set_color(png::ColorType::Rgba);
        png.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
        let preview = base64::engine::general_purpose::STANDARD.encode(&bytes);
        shelf.reply(&mut c, request, true, json!(preview));
        shelf.draw(&mut c);
        assert!(shelf.textures["recent:shot"].is_some());
        let snapshot = |c: &mut Canvas, name: &str| {
            if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
                let mut bgra = c.snapshot().unwrap().to_vec();
                for p in bgra.chunks_exact_mut(4) {
                    p.swap(0, 2);
                    p[3] = 255;
                }
                let file = std::fs::File::create(std::path::PathBuf::from(dir).join(name)).unwrap();
                let mut encoder = png::Encoder::new(file, 356, 380);
                encoder.set_color(png::ColorType::Rgba);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&bgra)
                    .unwrap();
            }
        };
        snapshot(&mut c, "picker-recent.png");
        assert!(shelf.roll(120., 242., 2., false));
        shelf.act(Action::Tab(1));
        shelf.draw(&mut c);
        assert!(shelf.roll(120., 242., 1., false));
        assert_eq!(shelf.scroll.y["$places:0"], 0.);
        // Dragging a pin must not move the recent-files list or choose a file.
        shelf.xy = Some((58., 140.));
        shelf.press = Some(Press {
            act: Action::Place("visit", "p1".into()),
            x: 58.,
            y: 60.,
            dragged: true,
        });
        let now = Instant::now();
        shelf.move_order(now);
        assert!(shelf.scroll.order_due.is_some());
        assert!(shelf.move_order(now + Duration::from_millis(290)));
        assert_eq!(shelf.scroll.y["$places:0"], 34.);
        assert_eq!(shelf.scroll.y["$recent"], 4. * shelf.scroll.picker_lines[1]);
        assert!(!shelf.recent_busy);
        shelf.finish_order(false);
        shelf.press = None;
        shelf.scroll.y.insert("$places:0".into(), 0.);
        assert!(shelf.roll(78., 94., 1., false));
        assert!(shelf.scroll.y["$places:0"] > 0.);
        shelf.act(Action::Tab(0));
        shelf.draw(&mut c);
        assert_eq!(shelf.scroll.y["$recent"], 4. * shelf.scroll.picker_lines[1]);
        shelf.act(Action::Tab(1));
        shelf.draw(&mut c);
        assert_eq!(shelf.scroll.y["$stored"], 2. * shelf.scroll.picker_lines[1]);
        shelf.act(Action::Tab(0));
        shelf.state.dialog_mode = "save".into();
        shelf.scroll.y.clear();
        shelf.places.rows.truncate(3);
        shelf.recents.clear_recent();
        shelf.places.roots = vec![10];
        for (id, name, group) in [
            ("a", "工作 › 常用文档", 10u64),
            ("b", "个人 › 常用文档", 20),
            (
                "c",
                "本地相册与手机照片分类备份及视频整理清单2027年第2版",
                30,
            ),
        ] {
            shelf.recents.insert(
                super::super::state::Recent {
                    id: id.into(),
                    name: name.into(),
                    source: if id == "c" {
                        "图片与视频备份清单2027-01-14_v6.3.xlsx"
                    } else {
                        "笔记.pdf"
                    }
                    .into(),
                    used: "10:21".into(),
                    folder: true,
                    group: Some(group),
                    ..Default::default()
                },
                true,
            );
        }
        shelf.hover_to(Action::RecentItem(None, "a".into()));
        shelf.draw(&mut c);
        assert_eq!(shelf.hit(301., 214.), Action::RecentItem(None, "a".into()));
        shelf.hover_to(Action::RecentItem(None, "b".into()));
        shelf.draw(&mut c);
        assert_eq!(
            shelf.hit(301., 262.),
            Action::Place("pinRecent", "b".into())
        );
        snapshot(&mut c, "picker-save.png");
        shelf.places.undo = "undoable".into();
        shelf.places.undo_until = Some(Instant::now() + Duration::from_secs(6));
        shelf.draw(&mut c);
        let undo = Action::Place("undoUnpin", "undoable".into());
        let (x, y) = shelf
            .hits
            .iter()
            .find(|v| v.action == undo)
            .unwrap()
            .rect
            .mid();
        assert_eq!(shelf.hit(x, y), undo);
        assert!(shelf
            .hits
            .iter()
            .any(|v| v.action == Action::Tab(1) && v.rect.x + v.rect.w < x));
        snapshot(&mut c, "picker-undo.png");
        shelf.places.undo_until = Some(Instant::now());
        shelf.draw(&mut c);
        assert_ne!(shelf.hit(x, y), undo);
        shelf.draw(&mut c);
        let target = shelf.hit(90., 214.);
        assert_eq!(target, Action::RecentItem(None, "a".into()));
        shelf.act(target);
        assert!(shelf.recent_busy);
        assert!(shelf
            .pending
            .values()
            .any(|r| matches!(r, Reply::Use { .. })));
        shelf.clear();
        assert!(shelf.recents.files.is_empty() && shelf.textures.is_empty());
    }

    #[test]
    fn shelf_wheel_and_rail_use_the_visible_axis_and_never_activate_a_file() {
        let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        s.width = 574.;
        s.height = 260.;
        s.text_scale = 1.;
        s.reduce = true;
        s.notify("state", sample());
        let mut c = Canvas::panel(574, 260, 1., &crate::data::fonts()).unwrap();
        s.draw(&mut c);
        assert!(s.roll(118., 70., 1., false));
        assert_eq!(s.scroll.x, 94.);
        assert_eq!(s.scroll.y["a"], 0.);
        s.draw(&mut c);
        assert!(s.roll(110., 135., 1., false));
        assert_eq!(s.scroll.y["a"], 74.);
        s.draw(&mut c);
        let pos = s
            .scroll
            .rails
            .iter()
            .find(|r| r.key == "a")
            .unwrap()
            .thumb
            .mid();
        assert!(s.grab_rail(pos.0, pos.1));
        assert!(s.pull_rail(pos.0, 600.));
        assert!(s.scroll.y["a"] > 300.);
        assert!(s.press.is_none() && !s.roll(110., 135., -1., false));
        s.scroll.grab = None;
        assert!(s.grab_rail(270., 257.));
        assert!(s.pull_rail(810., 257.));
        assert_eq!(s.scroll.x, s.scroll.max_x);
        s.scroll.grab = None;
        s.draw(&mut c);
        assert!(s
            .hits
            .iter()
            .any(|h| matches!(&h.action,Action::Open(col,_) if col=="e")));
        s.show_menu("e", None, (193., 127.));
        s.draw(&mut c);
        assert!(!s.grab_rail(200., 257.));
        assert!(!s.scroll.rails.iter().any(|r| r.key != "$menu"));
    }
    #[test]
    fn shelf_menu_retargets_only_other_menu_buttons() {
        let mut shelf = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        shelf.width = 574.;
        shelf.height = 260.;
        shelf.reduce = true;
        shelf.text_scale = 1.;
        let mut state = sample();
        state["columns"].as_array_mut().unwrap().truncate(2);
        shelf.notify("state", state);
        let mut c = Canvas::panel(574, 260, 1., &crate::data::fonts()).unwrap();
        shelf.draw(&mut c);
        let xy = |action: Action| {
            shelf
                .hits
                .iter()
                .find(|v| v.action == action)
                .unwrap()
                .rect
                .mid()
        };
        let row = Action::ItemMenu("b".into(), "b0".into());
        let menu = xy(row.clone());
        let body = xy(Action::Open("b".into(), "b0".into()));
        let first = xy(Action::Open("a".into(), "a0".into()));
        shelf.show_menu("a", Some("a0"), (18., 100.));
        shelf.draw(&mut c);
        assert!(shelf.menu.as_ref().unwrap().col.items.is_empty());
        assert_eq!(shelf.hit(body.0, body.1), Action::Dismiss);
        assert_eq!(shelf.hit(menu.0, menu.1), row);
        shelf.xy = Some(menu);
        shelf.act(row);
        shelf.draw(&mut c);
        assert_eq!(shelf.menu.as_ref().unwrap().item.as_ref().unwrap().id, "b0");
        shelf.context(first.0, first.1);
        assert_eq!(shelf.menu.as_ref().unwrap().item.as_ref().unwrap().id, "a0");
        assert!(!shelf
            .pending
            .values()
            .any(|r| matches!(r, Reply::Open(_) | Reply::Remove(_) | Reply::Copy(_))));
    }

    #[test]
    fn shelf_reconnect_preserves_local_menu_and_guards_only_the_old_recipient() {
        let mut s = Shelf::new(std::ptr::null_mut(), std::ptr::null_mut(), 1.);
        s.width = 574.;
        s.height = 260.;
        s.text_scale = 1.;
        s.reduce = true;
        s.notify("state", sample());
        s.show_menu("a", Some("a0"), (192., 109.));
        let menu = s.menu.as_ref().unwrap();
        let remote = menu
            .choices
            .iter()
            .position(|c| c.command == Cmd::Send)
            .unwrap();
        let local = menu
            .choices
            .iter()
            .position(|c| c.command == Cmd::Reveal)
            .unwrap();
        let mut next = sample();
        next["phoneId"] = json!("53");
        s.notify("state", next);
        let mut canvas = Canvas::panel(574, 260, 1., &crate::data::fonts()).unwrap();
        s.draw(&mut canvas);
        assert!(s.menu.is_some());
        assert!(!s.hits.iter().any(|h| h.action == Action::Menu(remote)));
        assert!(s.hits.iter().any(|h| h.action == Action::Menu(local)));
        s.act(Action::Menu(local));
        assert_eq!(
            codec::decode(&s.out.back().unwrap().bytes).unwrap()["method"],
            "revealItem"
        );
        s.pending.insert(3, Reply::Copy(2));
        s.reply(&mut canvas, 3, true, json!(true));
        assert_eq!(s.feedback.as_ref().unwrap().text, "已复制 2 项");
        s.pending.insert(4, Reply::Content("图片".into()));
        s.reply(&mut canvas, 4, false, json!("剪贴板已更新，本次未复制。"));
        assert_eq!(
            s.feedback.as_ref().unwrap().text,
            "剪贴板已更新，本次未复制。"
        );
    }
}
fn slide(value: &mut f32, delta: f32, max: f32) -> bool {
    let next = (*value + delta).clamp(0., max);
    if *value == next {
        return false;
    }
    *value = next;
    true
}
