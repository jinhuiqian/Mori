//! Two independent lists. Do not change the target under a pressed pointer
//! when a folder read finishes or a recent screenshot thumbnail arrives.
use super::*;

// A folder often differs from its siblings only at the very end (version,
// department or date). Preserve both ends and never split a grapheme.
fn folder_fit<'a>(
    c: &mut Canvas,
    name: &'a str,
    width: f32,
    size: f32,
    weight: i32,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    if name.len() as f32 * size * 1.15 <= width || c.measure(name, size, weight) <= width {
        return Cow::Borrowed(name);
    }
    let mut cuts = name
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if cuts.len() < 3 {
        return Cow::Borrowed(name);
    }
    let n = cuts.len();
    cuts.push(name.len());
    let (mut lo, mut hi) = (1, n - 1);
    let mut best = String::from("…");
    let mut keep = None;
    while lo <= hi {
        let k = (lo + hi) / 2;
        let tail = (k * 2 / 5).max(1);
        let candidate = format!("{}…{}", &name[..cuts[k - tail]], &name[cuts[n - tail]..]);
        if c.measure(&candidate, size, weight) <= width {
            keep = Some((k - tail, n - tail));
            best = candidate;
            lo = k + 1
        } else {
            hi = k - 1
        }
    }
    if let Some((mut head, mut start)) = keep {
        let digit = |i: usize| {
            name[cuts[i]..cuts[i + 1]]
                .chars()
                .next()
                .is_some_and(|v| v.is_ascii_digit() || ('０'..='９').contains(&v))
        };
        // Don't make a directory appear to belong to another year or
        // revision. Reclaim room from the prefix only if a number was cut.
        let end = start;
        if !digit(start)
            && start + 1 < n
            && digit(start + 1)
            && matches!(&name[cuts[start]..cuts[start + 1]], "." | "-" | "_")
        {
            start += 1;
        }
        if digit(start) {
            while start > 0 && start + 14 > end {
                let prev = &name[cuts[start - 1]..cuts[start]];
                if digit(start - 1) {
                    start -= 1
                } else if start > 1 && matches!(prev, "." | "-" | "_") && digit(start - 2) {
                    start -= 2
                } else {
                    if matches!(prev, "v" | "V" | "第") {
                        start -= 1
                    }
                    break;
                }
            }
        }
        if start < end && start >= 2 && start + 14 > end {
            head = head.min(start - 1);
            while head > 0 {
                let prefix = name[..cuts[head]].trim_end_matches([' ', '-', '_', '›']);
                let label = format!("{prefix}…{}", &name[cuts[start]..]);
                if c.measure(&label, size, weight) <= width {
                    return Cow::Owned(label);
                }
                head -= 1;
            }
        }
    }
    Cow::Owned(best)
}
fn place(op: &'static str, key: &str) -> Action {
    Action::Place(op, key.into())
}

impl Shelf {
    pub(super) fn recent_page(&mut self, c: &mut Canvas) {
        let w = self.width;
        let [scale, head, switch, row, folders, height] = self.layout_picker();
        let area = r(8., head, w - 16., folders);
        let places = std::mem::take(&mut self.places);
        let recent = std::mem::take(&mut self.recents);
        let nested = places.depth > 0;
        let cy = head / 2. + 1.;
        let mut tx;
        if nested {
            self.button(
                c,
                r(8., cy - 15., 30., 30.),
                place("up", ""),
                "arrow_back_rounded",
                17.,
                "上一级",
            );
            tx = 43.;
            if places.depth > 1 {
                self.button(
                    c,
                    r(tx - 4., cy - 15., 30., 30.),
                    place("home", ""),
                    "home_rounded",
                    16.,
                    "返回常用文件夹",
                );
                tx += 30.;
            }
        } else {
            c.icon("feature:folder", 24., cy, 19., None);
            tx = 40.;
        }
        let title = if nested {
            places.title.as_str()
        } else {
            "常用文件夹"
        };
        let title_room = (w - tx - if nested { 107. } else { 85. }).max(24.);
        let label = folder_fit(c, title, title_room, 14. * scale, 600);
        c.text(
            r(tx, cy - 15., title_room, 30.),
            &label,
            14. * scale,
            600,
            TEXT,
        );
        if nested && !places.current.is_empty() && !places.busy && !self.recent_busy {
            // The heading is itself a destination, even for an empty folder.
            let visit = place("visit", &places.current);
            let end = (tx + c.measure(&label, 14. * scale, 600) + 14.).min(w - 90.);
            let hint = if self.state.dialog_mode == "folder" {
                "选择此文件夹"
            } else {
                "前往此文件夹"
            };
            self.zone(
                r(tx - 3., cy - 15., w - tx - 74., 30.),
                visit.clone(),
                format!("{hint} · {title}"),
            );
            c.material(
                "folder_open_outlined",
                end,
                cy,
                16.,
                if self.hover == visit { MINT } else { SUB },
            );
        }
        if !places.busy {
            let mark = r(w - 77., cy - 15., 31., 30.);
            if nested && !places.current.is_empty() {
                self.button(
                    c,
                    mark,
                    place(if places.pinned { "unpin" } else { "pin" }, &places.current),
                    if places.pinned {
                        "push_pin_rounded"
                    } else {
                        "push_pin_outlined"
                    },
                    16.,
                    if places.pinned {
                        "取消固定"
                    } else {
                        "固定此文件夹"
                    },
                );
            } else {
                self.button(
                    c,
                    mark,
                    place("add", ""),
                    "add_rounded",
                    19.,
                    "添加常用文件夹",
                );
            }
        } else {
            c.center(r(w - 77., cy - 15., 31., 30.), "…", 14., 500, MUTE);
        }
        self.button(
            c,
            r(w - 41., cy - 15., 31., 30.),
            Action::Close,
            "close_rounded",
            16.,
            "关闭",
        );
        let key = format!("$places:{}", places.depth);
        let n = places.rows.len();
        let content = row * (n + usize::from(places.more)) as f32;
        let offset = self.scroll_area(&key, area, content);
        self.clip = Some(area);
        c.clip(area);
        if n == 0 {
            if places.failure {
                self.action(
                    c,
                    r(w / 2. - 46., area.mid().1 - 14., 92., 28.),
                    place("load", ""),
                    "重新读取",
                    None,
                );
            } else {
                c.center(
                    area,
                    if places.busy {
                        "正在读取…"
                    } else if nested {
                        "没有子文件夹"
                    } else {
                        "暂无常用文件夹"
                    },
                    12.5 * scale,
                    400,
                    MUTE,
                );
            }
        }
        let dragging = self
            .press
            .as_ref()
            .filter(|p| p.dragged && !nested)
            .and_then(|p| match &p.act {
                Action::Place("visit", id) => places.rows.iter().position(|v| v.id == *id),
                _ => None,
            });
        let start = (offset / row).floor() as usize;
        for (i, entry) in places.rows.iter().enumerate().skip(start) {
            let top = area.y + row * i as f32 - offset;
            if top >= area.y + area.h {
                break;
            }
            let b = r(area.x, top + 1., area.w - 2., row - 2.);
            let mid = b.mid().1;
            let hot = |a: &Action| matches!(a,Action::Place(_,id) if id==&entry.id);
            let selected = hot(&self.hover) || self.focus.as_ref().is_some_and(hot);
            let heat = self.heat(hot);
            let pin = place(if entry.pinned { "unpin" } else { "pin" }, &entry.id);
            let browse = place("enter", &entry.id);
            let choose = place("visit", &entry.id);
            let pending = self.copied.as_ref() == Some(&entry.id);
            let over = dragging.is_some() && selected && dragging != Some(i);
            if over {
                c.round_a(b, 8., MINT, 0.08);
                c.round(
                    r(
                        b.x + 5.,
                        if dragging.unwrap() < i {
                            b.y + b.h - 1.
                        } else {
                            b.y
                        },
                        b.w - 10.,
                        1.5,
                    ),
                    0.75,
                    MINT,
                );
            } else if heat > 0. || pending || dragging == Some(i) {
                c.round_a(
                    b,
                    8.,
                    if pending { MINT } else { WHITE },
                    if pending {
                        0.12
                    } else if dragging == Some(i) {
                        0.13
                    } else {
                        0.085 * heat
                    },
                );
            }
            c.icon("feature:folder", b.x + 18., mid, 18., None);
            let right = b.x + b.w - 36.;
            let desc = if entry.missing {
                "不可用"
            } else {
                &entry.parent
            };
            let hint_w = if desc.is_empty() {
                0.
            } else {
                (c.measure(desc, 11.5 * scale, 400) + 10.).min(w * 0.29)
            };
            let available = (right - 30. - b.x - 35. - hint_w).max(38.);
            let label = folder_fit(c, &entry.name, available, 13.5 * scale, 500);
            c.text(
                r(b.x + 35., b.y, available, b.h),
                &label,
                13.5 * scale,
                500,
                if entry.missing { MUTE } else { TEXT },
            );
            if hint_w > 0. {
                let desc = folder_fit(c, desc, hint_w - 4., 11.5 * scale, 400);
                c.text(
                    r(right - 29. - hint_w, b.y, hint_w - 4., b.h),
                    &desc,
                    11.5 * scale,
                    400,
                    if entry.missing { RED } else { MUTE },
                );
            }
            if !self.recent_busy && !places.busy {
                let tip = if label != entry.name || !entry.parent.is_empty() {
                    format!("{}   {}", entry.name, entry.parent)
                } else {
                    String::new()
                };
                if entry.missing {
                    self.zone(
                        b,
                        place("retry", &entry.id),
                        format!("重新检查 · {}", entry.name),
                    );
                    c.material(
                        "refresh_rounded",
                        right + 16.,
                        mid,
                        16.,
                        if selected { MINT } else { SUB },
                    );
                } else {
                    self.zone(b, choose, tip);
                    self.button(
                        c,
                        r(right + 2., mid - 14., 28., 28.),
                        browse,
                        "chevron_right_rounded",
                        16.,
                        "浏览子文件夹",
                    );
                }
                if (selected || entry.missing) && dragging.is_none() {
                    self.button(
                        c,
                        r(right - 28., mid - 14., 28., 28.),
                        pin,
                        if entry.pinned {
                            "push_pin_rounded"
                        } else {
                            "push_pin_outlined"
                        },
                        15.,
                        if entry.pinned {
                            "取消固定"
                        } else {
                            "固定到常用文件夹"
                        },
                    );
                }
            }
        }
        if places.more {
            let b = r(area.x, area.y + row * n as f32 - offset, area.w, row);
            if b.y < area.y + area.h {
                self.action(c, b, place("more", ""), "更多子文件夹", None);
            }
        }
        c.pop();
        self.clip = None;
        self.rail(c, &key, area, content, offset);
        if self.place_hover {
            c.round(area, 9., 0x19322d);
            c.rim(area, 9., MINT, 0.65);
            c.center(area, "松开以固定文件夹", 13. * scale, 500, MINT);
        }
        let divider = area.y + area.h + 5.;
        c.round_a(r(14., divider, w - 28., 1.), 0., WHITE, 0.1);
        let menu_y = divider + 4.;
        let files = self.state.dialog_mode == "open";
        let stored = !recent.stored.is_empty();
        if !stored && self.tab == 1 {
            self.tab = 0;
        }
        if self.tab > 1 {
            self.tab = 0;
        }
        let tab = self.tab;
        let mut left = 12.;
        let recent_label = if files {
            "最近文件"
        } else {
            "最近位置"
        };
        for (idx, label) in [recent_label, "收纳盒"].into_iter().enumerate() {
            if idx == 1 && !stored {
                break;
            }
            let chosen = idx == tab;
            let tw = c.measure(label, 13. * scale, 600).ceil() + 16.;
            let chip = (19. * scale + 5.).max(27.);
            let b = r(left, menu_y + (switch - chip) / 2., tw, chip);
            if chosen && stored {
                c.round_a(b, 7., WHITE, 0.085);
            }
            if !chosen {
                let level = self.heat(|a| *a == Action::Tab(idx));
                if level > 0. {
                    c.round_a(b, 7., WHITE, level * 0.065);
                }
                self.zone(b, Action::Tab(idx), "");
            }
            c.center(
                b,
                label,
                13. * scale,
                if chosen { 600 } else { 400 },
                if chosen { TEXT } else { MUTE },
            );
            left += tw + 3.;
        }
        if !places.busy
            && !self.recent_busy
            && self.feedback.is_none()
            && places
                .undo_until
                .is_some_and(|until| until > Instant::now())
        {
            let room = w - left - 12.;
            let fs = (12.5 * scale).min(17.);
            let width = (c.measure("撤销", fs, 500) + 20.).min(room);
            let h = (fs * 1.35 + 10.).min(switch - 3.);
            if width >= 28. {
                let chip = r(w - 12. - width, menu_y + (switch - h) * 0.5, width, h);
                let undo = place("undoUnpin", &places.undo);
                if room - width > c.measure("已取消固定", fs, 400) + 16. {
                    let label = c.measure("已取消固定", fs, 400) + 2.;
                    c.text(
                        r(chip.x - label - 10., chip.y, label, h),
                        "已取消固定",
                        fs,
                        400,
                        MUTE,
                    );
                }
                c.round_a(chip, 8., MINT, if self.hover == undo { 0.2 } else { 0.1 });
                c.center(chip, "撤销", fs.min((width - 4.) * 0.5), 500, MINT);
                self.zone(chip, undo, "恢复到原来的位置");
            }
        }
        let top = menu_y + switch;
        let area = r(8., top, w - 16., (self.height - top - 8.).max(0.));
        let rows = if tab == 1 {
            recent.stored.as_slice()
        } else {
            recent.shown()
        };
        let scroll_key = if tab == 1 { "$stored" } else { "$recent" };
        let content = height * rows.len() as f32;
        let offset = self.scroll_area(scroll_key, area, content);
        self.clip = Some(area);
        c.clip(area);
        if rows.is_empty() {
            if self.recent_failure && tab == 0 {
                self.action(
                    c,
                    r(w / 2. - 46., area.mid().1 - 15., 92., 30.),
                    Action::Retry,
                    "重新读取",
                    None,
                );
            } else {
                c.center(
                    area,
                    if self.reading {
                        "正在读取…"
                    } else if !files {
                        "最近七天没有可用位置"
                    } else {
                        "最近七天没有可用文件"
                    },
                    12.5,
                    400,
                    MUTE,
                );
            }
        }
        let mut y = area.y - offset;
        for row in rows {
            if y >= area.y + area.h {
                break;
            }
            if y + height > area.y {
                let b = r(area.x, y + 1., area.w - 2., height - 2.);
                let act = Action::RecentItem(row.column.clone(), row.id.clone());
                let focused = self.focus.as_ref() == Some(&act);
                let matching = |a: &Action| {
                    *a == act || matches!(a,Action::Place("pinRecent",id) if id==&row.id)
                };
                let hot = matching(&self.hover) || focused;
                let heat = self.heat(matching);
                if heat > 0. || focused {
                    c.round_a(b, 9., WHITE, if focused { 0.085 } else { 0.085 * heat });
                }
                let mid = b.mid().1;
                let preview = !row.icon_key.is_empty() && (hot || row.column.is_some());
                if preview
                    && (row.column.is_some()
                        || focused
                        || self
                            .transition
                            .is_none_or(|t| t.elapsed().as_millis() >= 75))
                {
                    // Only a deliberate hover or focus may decode a recent screenshot.
                    self.request_texture(&row.icon_key);
                }
                let bitmap = preview
                    .then(|| self.textures.get(&row.icon_key))
                    .flatten()
                    .and_then(|t| t.as_ref());
                if let Some(image) = bitmap {
                    c.rounded_image(image, r(14., mid - 15., 30., 30.), 6., true);
                } else if row.folder {
                    c.icon("feature:folder", 30., mid, 24., None)
                } else {
                    c.file_mark(&row.name, 30., mid, 25.);
                }
                let photo = row.photo();
                let main = photo.as_ref().map_or(row.name.as_str(), |p| p.0.as_str());
                let mut desc = row.source.clone();
                if let Some((_, date)) = &photo {
                    desc.push_str(&format!(" · {date} · JPG"));
                }
                if row.column.is_none()
                    && !row.folder
                    && !row.parent.is_empty()
                    && desc != row.parent
                    && (row.distinguish
                        || matches!(
                            row.source.as_str(),
                            "文档" | "截图" | "最近打开" | "Mori 另存"
                        ))
                {
                    desc.push_str(" · ");
                    desc.push_str(&row.parent);
                }
                if (row.source == "截图" || !files && !row.folder) && !row.parent.is_empty() {
                    desc = row.parent.clone();
                }
                if !row.used.is_empty() && photo.is_none() && row.column.is_none() {
                    if row.source == "最近打开" && !row.parent.is_empty() {
                        desc = row.parent.clone();
                    }
                    if !desc.is_empty() {
                        desc.push_str(" · ");
                    }
                    desc.push_str(&row.used);
                }
                let pin = row.column.is_none()
                    && row.source != "截图"
                    && row.group.is_none_or(|tag| !places.roots.contains(&tag));
                let available = (w - if pin { 119. } else { 94. }).max(28.);
                let size = 13.5 * scale;
                let short = if row.folder {
                    folder_fit(c, main, available, size, 500)
                } else {
                    c.fit_name(main, available, size, 500, 1)
                };
                let sub_size = 12. * scale;
                let compact = if !files && tab == 0 && row.folder {
                    let used = if row.used.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", row.used)
                    };
                    let room = (available - c.measure(&used, sub_size, 400)).max(12.);
                    let file = c.fit_name(&row.source, room, sub_size, 400, 1);
                    std::borrow::Cow::Owned(format!("{file}{used}"))
                } else {
                    std::borrow::Cow::Borrowed(desc.as_str())
                };
                c.text(
                    r(51., mid - 20. * scale, available, 22. * scale),
                    &short,
                    size,
                    500,
                    TEXT,
                );
                c.text(
                    r(51., mid + 1. * scale, available, 18. * scale),
                    &compact,
                    sub_size,
                    400,
                    MUTE,
                );
                let pending = self.copied.as_ref() == Some(&row.id);
                if !self.recent_busy {
                    let tip = if short != main
                        || compact != desc
                        || c.measure(&desc, sub_size, 400) > available
                        || c.measure(main, size, 500) > available
                    {
                        format!("{} · {}", row.name, desc)
                    } else {
                        String::new()
                    };
                    self.zone(b, act, tip);
                    if pin && hot && !places.busy {
                        self.button(
                            c,
                            r(w - 69., mid - 14., 28., 28.),
                            place("pinRecent", &row.id),
                            "push_pin_outlined",
                            15.,
                            if row.folder {
                                "固定此文件夹"
                            } else {
                                "固定所在文件夹"
                            },
                        );
                    }
                }
                if pending {
                    c.center(r(w - 44., mid - 14., 30., 28.), "…", 13., 500, MINT);
                } else if hot {
                    c.material(
                        if row.folder {
                            "folder_open_outlined"
                        } else {
                            "arrow_forward_rounded"
                        },
                        w - 27.,
                        mid,
                        16.,
                        MINT,
                    );
                }
            }
            y += height;
        }
        c.pop();
        self.clip = None;
        self.rail(c, scroll_key, area, content, offset);
        self.places = places;
        self.recents = recent;
        self.centers(head, json!({}), None);
        if let Some(note) = self.feedback.as_ref() {
            let b = r(11., menu_y, w - 22., switch - 1.);
            c.round(b, 7., 0x22252c);
            c.center(b, &note.text, 12., 500, if note.error { RED } else { MINT });
            self.zone(b, Action::Block, "");
        }
    }
}
