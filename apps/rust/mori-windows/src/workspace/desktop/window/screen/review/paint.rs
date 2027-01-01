use super::*;
const PANEL: u32 = 0x171920;
const FAINT: u32 = 0xb5bbca;
const TEXT: u32 = 0xf4f6fa;
const MINT: u32 = 0x52e0a8;
impl Review {
    // Measure once before the window is placed. The DirectWrite layouts
    // are retained by Pairs and reused by painting, hit testing and copy.
    fn pair_height(&mut self, width: f32, max: f32) -> f32 {
        let body = (width - 46.).max(1.);
        let count = self.source.len();
        let done = self.translated.len();
        if self.busy || count == 0 {
            return max.min((count.max(1) as f32 * 88.) + 20.);
        }
        if self.pairs.measured(body, count, done).is_none() {
            if let Some(c) = &mut self.canvas {
                self.pairs.layout(c, body, &self.source, &self.translated);
            } else if let Ok(mut c) = Canvas::new(12, 12, self.scale, &font_root()) {
                self.pairs
                    .layout(&mut c, body, &self.source, &self.translated);
            }
        }
        self.pairs
            .measured(body, count, done)
            .unwrap_or(max)
            .ceil()
            .max(60.)
            .min(max)
    }
    pub(super) fn layout(&mut self) -> Geometry {
        let s = self.scale;
        let screen = self.monitor;
        let tw = (screen.right - screen.left) as f32 / s;
        let th = (screen.bottom - screen.top) as f32 / s;
        let px = |v: f32| (v * s).round() as i32;
        let center = |x: f32, y: f32| Point {
            x: screen.left + px(x),
            y: screen.top + px(y),
        };
        if self.page == Page::Text {
            let w = (tw - 48.).max(tw.min(320.)).min(1120.);
            let limit = (th - 48.).max(th.min(285.)).min(720.);
            let side = w >= 760.;
            let left = if side { ((w + 1.) / 2.).round() } else { 0. };
            // Decide from the crop before OCR starts. The window does not
            // change size when recognition finishes or the text wraps.
            let fitted = (left - 33.).max(1.) * self.scan.h as f32 / self.scan.w.max(1) as f32;
            let h = if side {
                limit.min((fitted + 145.).round().max(420.))
            } else {
                limit
            };
            let compact = h < 408.;
            let title = if compact { 48. } else { 65. };
            let tools = if compact && !side {
                4.
            } else if compact {
                38.
            } else {
                52.
            };
            let top = if side {
                title
            } else {
                title
                    + 1.
                    + ((h - title) * if compact { 0.31 } else { 0.39 })
                        .round()
                        .min((h - title - 158.).max(0.))
            };
            let edit_w = (w - left - 32.).max(1.);
            let actions = if edit_w < 392. && !compact { 78. } else { 36. };
            let head = if compact { 42. } else { 52. };
            let footer = 12.
                + actions
                + 16.
                + if self.feedback.is_empty() && self.error.is_empty() {
                    0.
                } else {
                    25.
                };
            let field = r(
                left + 16.,
                top + head,
                edit_w,
                (h - top - head - footer).max(26.),
            );
            return Geometry {
                w: px(w),
                h: px(h),
                at: center((tw - w) / 2., (th - h) / 2.),
                frame: r(0., 0., w, h),
                dock: r(left, top, w - left, h - top),
                source: r(
                    16.,
                    title + tools,
                    (if side { left - 33. } else { w - 32. }).max(1.),
                    ((if side { h - 16. } else { top - 9. }) - title - tools).max(1.),
                ),
                edit: field,
            };
        }
        let paired = self.page == Page::Pairs;
        let (iw, ih) = self
            .output
            .as_ref()
            .map_or((self.scan.w as f32, self.scan.h as f32), |img| {
                (img.image.size.w as f32, img.image.size.h as f32)
            });
        let ratio = ((tw - 20.) * s / iw).min(1.) / s;
        let fw = if paired {
            let brief = self.source.len() <= 6
                && self
                    .source
                    .iter()
                    .chain(&self.translated)
                    .all(|r| r.text.chars().take(27).count() <= 26);
            (tw - 24.).min(if brief { 508. } else { 700. })
        } else {
            (iw * ratio).max(4.)
        };
        let fh = if paired {
            self.pair_height(fw, (th - 124.).clamp(28., 660.))
        } else {
            (ih * ratio).min(th - 116.)
        }
        .max(4.);
        let dw = (tw - 20.).min(if self.pack_needed {
            434.
        } else if self.output.is_none() && !self.busy {
            428.
        } else {
            554.
        });
        let dh = if self.busy || !self.error.is_empty() || !self.feedback.is_empty() {
            86.
        } else {
            52.
        };
        let crop_x = (self.scan.x - screen.left) as f32 / s;
        let crop_y = (self.scan.y - screen.top) as f32 / s;
        let mid = crop_x + self.scan.w as f32 / s / 2.;
        let fx = if paired {
            (mid - fw / 2.).clamp(12., (tw - fw - 12.).max(12.))
        } else {
            crop_x.clamp(0., (tw - fw).max(0.))
        };
        let mut fy =
            (if paired { (th - fh - 94.) / 2. } else { crop_y }).clamp(0., (th - fh).max(0.));
        let dx = (mid - dw / 2.).clamp(10., (tw - dw - 10.).max(10.));
        let dy = if paired || th - fy - fh >= 106. {
            fy + fh + 10.
        } else if fy >= 106. {
            fy - 96.
        } else {
            fy = (th - 106. - fh).max(0.);
            fy + fh + 10.
        };
        let left = dx.min(fx);
        let top = dy.min(fy);
        let frame = r(fx - left, fy - top, fw, fh);
        Geometry {
            at: center(left, top),
            w: px((fx + fw).max(dx + dw) - left),
            h: px((fy + fh).max(dy + dh) - top),
            frame,
            dock: r(dx - left, dy - top, dw, dh),
            source: frame,
            edit: R::default(),
        }
    }
    unsafe fn fallback_clip(&self, w: HWND) {
        let px = |v: f32| (v * self.scale).round() as i32;
        let rect = |b: R, d: f32| {
            CreateRoundRectRgn(
                px(b.x),
                px(b.y),
                px(b.x + b.w) + 1,
                px(b.y + b.h) + 1,
                px(d),
                px(d),
            )
        };
        let body = rect(
            self.geo.frame,
            if self.page == Page::Pairs { 32. } else { 16. },
        );
        let bar = rect(self.geo.dock, 30.);
        CombineRgn(body, body, bar, RGN_OR);
        DeleteObject(bar);
        if SetWindowRgn(w, body, 0) == 0 {
            DeleteObject(body);
        }
    }
    pub(super) unsafe fn place(&mut self, w: HWND) {
        let new = self.layout();
        if self.geo.w != new.w || self.geo.h != new.h {
            self.canvas = None;
            self.image = None;
        }
        self.geo = new;
        if w.is_null() {
            return;
        }
        let geo = &self.geo;
        let px = |n: f32| (n * self.scale).round() as i32;
        if self.page == Page::Text {
            crate::chrome::popup_corners(w, geo.w, geo.h, px(32.));
        } else {
            if self.overlay {
                let style = GetWindowLongW(w, GWL_EXSTYLE) as u32;
                if style & WS_EX_LAYERED == 0 {
                    SetWindowLongW(w, GWL_EXSTYLE, (style | WS_EX_LAYERED) as i32);
                    self.overlay = GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0;
                }
            }
            if !self.overlay {
                self.fallback_clip(w);
            }
        }
        SetWindowPos(
            w,
            null_mut(),
            geo.at.x,
            geo.at.y,
            geo.w,
            geo.h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        if !self.input.is_null() {
            let field = geo.edit_interior();
            let show = self.page == Page::Text && !self.busy && !self.original.is_empty();
            SetWindowPos(
                self.input,
                null_mut(),
                px(field.x),
                px(field.y),
                px(field.w).max(1),
                px(field.h).max(1),
                SWP_NOZORDER | SWP_NOACTIVATE | if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW },
            );
        }
        self.buttons.clear();
        self.hot = None;
        self.down = None;
        InvalidateRect(w, null(), 0);
    }
    fn button(
        &mut self,
        c: &mut Canvas,
        b: R,
        k: Button,
        title: &str,
        icon: &str,
        ink: u32,
        bg: Option<u32>,
        enabled: bool,
    ) {
        if enabled {
            self.buttons.push((k, b))
        }
        if let Some(color) = bg {
            c.round(b, 9., color);
        }
        if enabled && self.hot == Some(k) {
            c.round_a(b, 9., ink, if self.down == Some(k) { 0.18 } else { 0.10 })
        }
        let color = if enabled {
            ink
        } else {
            crate::graphics::blend(
                ink,
                bg.unwrap_or(if self.page == Page::Text {
                    Colors::new(self.dark).paper
                } else {
                    PANEL
                }),
                0.60,
            )
        };
        let caption = if title.is_empty() {
            0.
        } else {
            c.measure(title, 13., 500)
        };
        let glyph = if self.page == Page::Text { 18. } else { 17. };
        let icon = if caption > 0. && caption + glyph + 8. > b.w {
            ""
        } else {
            icon
        };
        let gap = if !title.is_empty() && !icon.is_empty() {
            if self.page == Page::Text {
                8.
            } else {
                5.
            }
        } else {
            0.
        };
        let block = caption + gap + if !icon.is_empty() { glyph } else { 0. };
        let k = ((b.w - 3.) / block.max(1.)).clamp(0.1, 1.);
        let x = b.mid().0 - block * k * 0.5;
        if !icon.is_empty() {
            c.material(icon, x + glyph * k * 0.5, b.mid().1, glyph * k, color);
        }
        if !title.is_empty() {
            let mut area = b;
            if !icon.is_empty() {
                area.x = x + (glyph + gap) * k;
                area.w = caption * k + 0.5;
                c.text(area, title, 13. * k, 500, color);
            } else {
                c.center(area, title, 13. * k, 500, color);
            }
        }
    }
    fn source_image(&mut self, c: &mut Canvas) {
        let frame = self.geo.source;
        let text_page = self.page == Page::Text;
        let p = Colors::new(self.dark);
        c.round(
            frame,
            if text_page { 12. } else { 8. },
            if text_page { p.canvas } else { PANEL },
        );
        let data = self.translated_image().map(|p| &p.image);
        let (w, h, src) = data.map_or(
            (
                self.scan.w as u32,
                self.scan.h as u32,
                self.scan.bits.as_slice(),
            ),
            |img| (img.size.w as u32, img.size.h as u32, img.bits.as_slice()),
        );
        if self.image.is_none() {
            self.image = c.bitmap(w, h, src);
        }
        let Some(bitmap) = self.image.as_ref() else {
            c.center(
                frame,
                "原图过大，请缩小选区。",
                14.,
                400,
                if text_page { p.muted } else { FAINT },
            );
            return;
        };
        let bounds = self.image_bounds(self.source_view.zoom);
        let state = &mut self.source_view;
        state.x = state.x.clamp(0., (bounds.w - frame.w).max(0.));
        state.y = state.y.clamp(0., (bounds.h - frame.h).max(0.));
        let rect = bounds.offset(-state.x, -state.y);
        if text_page {
            let visible = r(
                rect.x.max(frame.x),
                rect.y.max(frame.y),
                rect.w.min(frame.w),
                rect.h.min(frame.h),
            );
            let radius = 12f32.min(visible.w.min(visible.h) * 0.13);
            c.rounded_view(bitmap, visible, rect, radius, false);
            c.rim(frame, 12., p.line, 1.);
        } else {
            c.rounded_view(bitmap, frame, rect, 8., true);
        }
        if let Some(thumb) = self.thumb() {
            c.round_a(thumb.inset(-1.), 2.5, 0xffffff, 0.42);
            c.round_a(
                thumb,
                1.5,
                if self.thumb_grab.is_some() {
                    0x285ad1
                } else {
                    0x344362
                },
                if self.thumb_grab.is_some() {
                    0.95
                } else {
                    0.66
                },
            );
        }
    }
    fn pairs(&mut self, c: &mut Canvas) {
        let b = self.geo.frame;
        c.round(b, 16., PANEL);
        c.rim(b, 16., 0xffffff, 34. / 255.);
        c.clip(b.inset(2.));
        self.pairs
            .layout(c, (b.w - 46.).max(1.), &self.source, &self.translated);
        self.max_scroll = self.pairs.max_scroll(b);
        self.scroll = self.scroll.clamp(0., self.max_scroll);
        self.pairs.paint(c, b, self.scroll);
        if let Some(thumb) = self.thumb() {
            c.round(
                thumb,
                2.,
                if self.thumb_grab.is_some() {
                    0xa8bedc
                } else {
                    0x626575
                },
            );
        }
        c.pop();
    }
    fn dock(&mut self, c: &mut Canvas) {
        let b = self.geo.dock;
        c.round(b, 15., PANEL);
        c.rim(b, 15., 0xffffff, 0.13);
        if self.pack_needed || self.unsupported && self.provider == 0 {
            let busy = self.download.is_some();
            let main = if self.error == crate::translation::MISSING {
                "本地翻译  ·  363 MB  ·  与划词共用"
            } else {
                &self.error
            };
            c.text(r(b.x + 16., b.y + 6., b.w - 58., 30.), main, 13., 500, TEXT);
            self.button(
                c,
                r(b.x + b.w - 40., b.y + 5., 30., 30.),
                Button::Back,
                "",
                "close_rounded",
                FAINT,
                None,
                true,
            );
            // With an unsupported source a download or a local retry won't
            // help. Keep the recognized text and offer explicit online use.
            let unsupported = self.unsupported;
            let count = if unsupported { 2 } else { 4 };
            let w = (b.w - 24.) / count as f32;
            for (i, (key, label)) in [
                (
                    Button::Model,
                    if busy {
                        "暂停"
                    } else if self.error == crate::translation::MISSING {
                        "同意并下载"
                    } else {
                        "继续下载"
                    },
                ),
                (Button::Service, "Google 在线"),
                (Button::Recognized, "查看文字"),
                (Button::License, "模型许可"),
            ]
            .into_iter()
            .filter(|(key, _)| !unsupported || matches!(key, Button::Service | Button::Recognized))
            .enumerate()
            {
                self.button(
                    c,
                    r(b.x + 12. + i as f32 * w, b.y + 41., w - 3., 34.),
                    key,
                    label,
                    "",
                    if i == 0 { MINT } else { TEXT },
                    (i == 0).then_some(0x23413d),
                    true,
                );
            }
            return;
        }
        let image_actions = self.output.is_some() || self.busy;
        let small = b.w < if image_actions { 533. } else { 405. };
        let group_w = if image_actions { 144. } else { 104. };
        let copy_w = if small { 34. } else { 94. };
        let pin_w = if !image_actions {
            0.
        } else if small {
            34.
        } else {
            81.
        };
        let service_w = if self.target.is_none() || self.unsupported {
            0.
        } else if b.w < 395. {
            68.
        } else {
            91.
        };
        let total = 81. + service_w + 6. + group_w + 6. + copy_w + pin_w + 3. + 34.;
        let scale = ((b.w - 16.) / total).clamp(0.1, 1.);
        let mut x = b.mid().0 - total * scale * 0.5;
        let mut slot = |w: f32| {
            let box_ = r(x, b.y + 10., w * scale, 32.);
            x += w * scale;
            box_
        };
        let auto = self.target.is_none();
        self.button(
            c,
            slot(81.),
            Button::Direction,
            match self.target {
                Some(true) => self.from_label,
                Some(false) if self.unsupported => "译成英文",
                Some(false) => "中译英",
                None => "自动",
            },
            "swap_horiz_rounded",
            MINT,
            None,
            !auto,
        );
        if !auto && service_w > 0. {
            self.button(
                c,
                slot(service_w),
                Button::Service,
                if self.provider == 1 {
                    "本地翻译"
                } else if service_w < 75. {
                    "Google"
                } else {
                    "Google 在线"
                },
                "",
                FAINT,
                None,
                !self.busy,
            );
        }
        let _ = slot(6.);
        let mut group = slot(group_w);
        group.y -= 3.;
        group.h += 6.;
        c.round(group, 10., 0x0b0c11);
        for (i, (target, name)) in [
            (Page::Image, "译图"),
            (Page::Original, "原图"),
            (Page::Pairs, "对照"),
        ]
        .into_iter()
        .filter(|(page, _)| image_actions || *page != Page::Image)
        .enumerate()
        {
            let key = Button::View(target);
            let active = target == self.page;
            let width = (group.w - 6.) / if image_actions { 3. } else { 2. };
            self.button(
                c,
                r(group.x + 3. + i as f32 * width, group.y + 3., width, 32.),
                key,
                name,
                "",
                if active { TEXT } else { FAINT },
                active.then_some(0x30333f),
                target != Page::Image || self.busy || self.output.is_some(),
            );
        }
        let _ = slot(6.);
        let ready = self.ready();
        let selected = self.page == Page::Pairs && self.pairs.has_selection() && ready;
        let readable = !self.busy && !self.error.is_empty() && !self.original.trim().is_empty();
        self.button(
            c,
            slot(copy_w),
            if readable {
                Button::Recognized
            } else if selected {
                Button::CopySelection
            } else {
                Button::Copy
            },
            if small {
                ""
            } else if readable {
                "查看文字"
            } else if selected {
                if self.copied_selection {
                    "已复制"
                } else {
                    "复制选段"
                }
            } else {
                "复制译文"
            },
            if readable {
                "document_scanner_outlined"
            } else if selected && self.copied_selection {
                "check_rounded"
            } else {
                "copy_rounded"
            },
            MINT,
            None,
            ready || readable,
        );
        if image_actions {
            self.button(
                c,
                slot(pin_w),
                Button::Pin,
                if small { "" } else { "贴译图" },
                "push_pin_outlined",
                FAINT,
                None,
                ready && self.output.is_some(),
            );
        }
        let _ = slot(3.);
        self.button(
            c,
            slot(34.),
            Button::Back,
            "",
            "close_rounded",
            FAINT,
            None,
            true,
        );
        if b.h > 60. {
            let msg = if !self.error.is_empty() {
                self.error.clone()
            } else if !self.feedback.is_empty() {
                self.feedback.to_owned()
            } else if self.building.is_some() {
                "正在准备译图…".into()
            } else if self.source.is_empty() {
                "正在识别文字…".into()
            } else {
                format!(
                    "{}  {} / {}",
                    if self.provider == 1 {
                        "Google 在线"
                    } else {
                        "本地翻译"
                    },
                    self.translated.len(),
                    self.source.len()
                )
            };
            let failed = !self.error.is_empty();
            c.text(
                r(
                    b.x + 16.,
                    b.y + 49.,
                    b.w - if failed { 100. } else { 30. },
                    30.,
                ),
                &msg,
                12.,
                400,
                if failed { 0xffb4ab } else { FAINT },
            );
            if failed {
                self.button(
                    c,
                    r(b.x + b.w - 80., b.y + 48., 68., 30.),
                    Button::Retry,
                    "重试",
                    "refresh_rounded",
                    MINT,
                    None,
                    true,
                )
            }
        }
    }
    unsafe fn text_page(&mut self, c: &mut Canvas) {
        let p = Colors::new(self.dark);
        let b = self.geo.frame;
        let panel = self.geo.dock;
        let img = self.geo.source;
        c.round(b, 16., p.paper);
        let compact = b.h < 408.;
        let header = if compact { 48. } else { 65. };
        let bar = if compact { 38. } else { 48. };
        let mid = (header - 1.) * 0.5;
        c.material("document_scanner_outlined", 31., mid, 22., p.ink);
        c.text(
            r(52., mid - 16., (b.w - 193.).max(84.), 32.),
            "文字识别",
            if compact { 18. } else { 20. },
            600,
            p.ink,
        );
        let combined = compact && panel.x == 0.;
        if b.w >= 280. && !combined {
            c.text(
                r(b.w - 116., mid - 13., 57., 26.),
                "本地识别",
                13.,
                400,
                p.muted,
            );
        }
        self.button(
            c,
            r(b.w - 52., mid - 20., 40., 40.),
            Button::Back,
            "",
            "close_rounded",
            p.ink,
            None,
            true,
        );
        c.rect(r(0., header - 1., b.w, 1.), p.line);
        if panel.x > 0. {
            c.rect(r(panel.x - 1., panel.y, 1., panel.h), p.line);
        } else {
            c.rect(r(0., panel.y - 1., b.w, 1.), p.line);
        }
        if !combined {
            c.text(r(img.x, header, 90., bar), "原图", 14., 400, p.ink);
        }
        let controls = if combined {
            r(b.w - 176., 6., 120., 36.)
        } else {
            r(img.x + img.w - 120., header + (bar - 36.) / 2., 120., 36.)
        };
        for (i, (n, icon)) in [
            (-1, "remove_rounded"),
            (1, "add_rounded"),
            (0, "fit_screen"),
        ]
        .into_iter()
        .enumerate()
        {
            self.button(
                c,
                r(controls.x + i as f32 * 40., controls.y, 40., 36.),
                Button::Zoom(n),
                "",
                icon,
                p.muted,
                None,
                true,
            );
        }
        self.source_image(c);
        if self.busy || self.original.is_empty() {
            let (x, y) = panel.mid();
            let title = if self.busy {
                "正在识别文字"
            } else {
                "暂时无法识别"
            };
            c.center(
                r(
                    panel.x + 8.,
                    y - if self.busy { 45. } else { 72. },
                    panel.w - 16.,
                    42.,
                ),
                title,
                17.,
                600,
                p.ink,
            );
            if !self.busy {
                c.label(
                    r(panel.x + 16., y - 32., panel.w - 32., 38.),
                    &self.error,
                    13.,
                    400,
                    p.muted,
                    false,
                    2,
                );
            }
            if self.busy {
                self.button(
                    c,
                    r(x - 48., y + 15., 96., 38.),
                    Button::Cancel,
                    "取消",
                    "",
                    p.action,
                    Some(p.selected),
                    true,
                )
            } else {
                self.button(
                    c,
                    r(x - 48., y + 15., 96., 38.),
                    Button::Retry,
                    "重试",
                    "",
                    0xffffff,
                    Some(p.accent),
                    true,
                )
            }
            return;
        }
        let field = self.geo.edit;
        let selected = self.range().is_some_and(|(a, b)| b > a);
        let active = GetWindowTextLengthW(self.input) > 0;
        let top = field.y - if compact { 39. } else { 48. };
        let center = top + if compact { 18. } else { 24. };
        let show_restore = self.edited
            && self.merge.as_ref().is_none_or(|(s, _, _)| {
                s.replace("\r\n", "\n") != self.original.replace("\r\n", "\n")
            });
        let mut right = field.x + field.w;
        if show_restore {
            self.button(
                c,
                r(right - 36., center - 18., 36., 36.),
                Button::Restore,
                "",
                "restore",
                p.muted,
                None,
                true,
            );
            right -= 44.;
        }
        if self.has_break || self.merge.is_some() {
            let (label, icon) = if self.merge.is_some() {
                ("还原换行", "undo_rounded")
            } else {
                ("合并换行", "wrap_text_rounded")
            };
            self.button(
                c,
                r(right - 99., center - 18., 99., 36.),
                Button::Merge,
                label,
                icon,
                p.action,
                None,
                active,
            );
            right -= 104.;
        }
        c.text(
            r(field.x, center - 14., (right - field.x).max(1.), 28.),
            if selected {
                "已选文字"
            } else {
                "识别结果"
            },
            14.,
            if selected { 600 } else { 400 },
            if selected { p.accent } else { p.ink },
        );
        c.round(field, 12., p.paper);
        c.rim(
            field,
            12.,
            if GetFocus() == self.input {
                p.accent
            } else {
                p.line
            },
            1.,
        );
        let mut x = field.x;
        let mut y = field.y + field.h + 12.;
        let squeeze = if compact {
            ((field.w - 18.) / 374.).clamp(0.40, 1.)
        } else {
            1.
        };
        for (action, label, icon, width) in [
            (
                if selected {
                    Button::CopySelection
                } else {
                    Button::Copy
                },
                if !selected {
                    "复制"
                } else if self.copied_selection {
                    "已复制"
                } else {
                    "复制选段"
                },
                if selected && self.copied_selection {
                    "check_rounded"
                } else {
                    "copy_outlined"
                },
                82.,
            ),
            (Button::Translate, "即时翻译", "translate_rounded", 107.),
            (Button::Todo, "转待办", "playlist_add_rounded", 94.),
            (
                Button::Favorite,
                if self.saving {
                    "收藏中…"
                } else {
                    "收藏"
                },
                "bookmark_add_outlined",
                91.,
            ),
        ] {
            let width = width * squeeze;
            if x + width > field.x + field.w + 0.5 {
                x = field.x;
                y += 42.
            }
            let area = r(x, y, width, 36.);
            if action == Button::Translate {
                c.rim(area, 9., p.line, 1.)
            }
            self.button(
                c,
                area,
                action,
                label,
                icon,
                if matches!(action, Button::Copy | Button::CopySelection) {
                    0xffffff
                } else if action == Button::Translate {
                    p.ink
                } else {
                    p.action
                },
                matches!(action, Button::Copy | Button::CopySelection).then_some(p.accent),
                active && !(self.saving && action == Button::Favorite),
            );
            x += width + 6.;
        }
        if !self.feedback.is_empty() || !self.error.is_empty() {
            let error = !self.error.is_empty();
            c.text(
                r(field.x, y + 39., field.w, 25.),
                if error { &self.error } else { self.feedback },
                12.5,
                400,
                if error { p.danger } else { p.muted },
            );
        }
    }
    pub(super) unsafe fn draw(&mut self, c: &mut Canvas) -> bool {
        self.buttons.clear();
        if self.page == Page::Text {
            c.start(Colors::new(self.dark).paper);
        } else {
            c.start_transparent();
        }
        match self.page {
            Page::Text => self.text_page(c),
            Page::Pairs => self.pairs(c),
            _ => self.source_image(c),
        }
        if self.page != Page::Text {
            self.dock(c);
        }
        c.finish()
    }
    pub(super) unsafe fn paint(&mut self, w: HWND) {
        let mut ps = zeroed();
        let dc = BeginPaint(w, &mut ps);
        let mut c = self
            .canvas
            .take()
            .or_else(|| Canvas::new(self.geo.w, self.geo.h, self.scale, &font_root()).ok());
        if let Some(canvas) = &mut c {
            if self.draw(canvas) {
                // The picture, comparison and action row share one alpha
                // surface. Keep the space between them click-through, including
                // during zoom, without cutting either edge to integer pixels.
                if self.overlay && self.page != Page::Text {
                    let size = SIZE {
                        cx: self.geo.w,
                        cy: self.geo.h,
                    };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    if UpdateLayeredWindow(
                        w,
                        null_mut(),
                        null(),
                        &size,
                        canvas.dc(),
                        &zeroed(),
                        0,
                        &blend,
                        ULW_ALPHA,
                    ) == 0
                    {
                        self.overlay = false;
                        SetWindowLongW(
                            w,
                            GWL_EXSTYLE,
                            GetWindowLongW(w, GWL_EXSTYLE) & !(WS_EX_LAYERED as i32),
                        );
                        self.fallback_clip(w);
                        InvalidateRect(w, null(), 0);
                    }
                } else {
                    canvas.blit(dc);
                }
            } else {
                self.image = None;
                c = None;
            }
        }
        self.canvas = c;
        EndPaint(w, &ps);
    }
}
