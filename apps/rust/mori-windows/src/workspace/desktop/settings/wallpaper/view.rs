use super::*;

fn paint_hills(canvas: &Canvas, b: R) {
    use windows::Win32::Graphics::Direct2D::Common::*;
    let p = |x, y| D2D_POINT_2F {
        x: b.x + x,
        y: b.y + y,
    };
    let (w, h) = (b.w, b.h);
    let radius = 7f32.min(w / 2.);
    let tangent = radius * 0.5522848;
    unsafe {
        let Result::Ok(shape) = canvas
            .target
            .GetFactory()
            .and_then(|f| f.CreatePathGeometry())
        else {
            return;
        };
        let Result::Ok(sink) = shape.Open() else {
            return;
        };
        sink.BeginFigure(p(0., h * 0.66), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&[
            p(w * 0.3, h * 0.46),
            p(w * 0.54, h * 0.68),
            p(w * 0.81, h * 0.53),
            p(w, h * 0.65),
            p(w, h - radius),
        ]);
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(w, h - radius + tangent),
            point2: p(w - radius + tangent, h),
            point3: p(w - radius, h),
        });
        sink.AddLine(p(radius, h));
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(radius - tangent, h),
            point2: p(0., h - radius + tangent),
            point3: p(0., h - radius),
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_ok() {
            canvas
                .brush
                .SetColor(&crate::graphics::color(0x141729, 137. / 255.));
            canvas.target.FillGeometry(&shape, &canvas.brush, None)
        }
    }
}

const TILE_H: f32 = 48.;
const GAP: f32 = 6.;
pub(in super::super) struct Grid {
    columns: usize,
    x: f32,
    y: f32,
    width: f32,
    pub height: f32,
}
impl Gallery {
    pub(in super::super) fn layout(&self, width: f32, scale: f32) -> Grid {
        let total = 4 + self.shelf.as_ref().map_or(0, |s| s.items.len());
        let label = 90. * scale + 18.;
        let stacked = width < label + 4. * 68. - GAP;
        let room = if stacked { width } else { width - label };
        // Prefer one row. When wrapping, don't strand just the add button.
        let capacity = (((room + GAP) / 56.).floor() as usize).max(1);
        let mut columns = if total <= capacity {
            total
        } else {
            (((room + GAP) / 68.).floor() as usize).max(1)
        };
        if columns > 3 && total % columns == 1 {
            columns -= 1;
        }
        let cell = ((room + GAP) / columns as f32).floor().min(80.);
        let rows = total.div_ceil(columns);
        let x = if stacked {
            0.
        } else {
            width + GAP - cell * columns as f32
        };
        let y = if stacked {
            10. + (20. * scale).round()
        } else {
            0.
        };
        Grid {
            columns,
            x,
            y,
            width: cell - GAP,
            height: y + rows as f32 * (TILE_H + GAP) - GAP,
        }
    }
    pub(in super::super) fn row(
        &mut self,
        ui: &mut Ui,
        b: R,
        grid: Grid,
        selected: u8,
        available: bool,
    ) {
        let p = ui.p;
        ui.c.text(
            if grid.y > 0. {
                r(b.x, b.y, b.w, grid.y - 6.)
            } else {
                r(b.x, b.y, grid.x - 6., TILE_H)
            },
            "展开面板背景",
            15.,
            500,
            p.ink,
        );
        let items = self.shelf.as_ref().map_or(&[][..], |s| s.items.as_slice());
        for i in 0..4 + items.len() {
            let col = (i % grid.columns) as f32;
            let line = (i / grid.columns) as f32;
            let x = b.x + grid.x + col * (grid.width + GAP);
            let y = b.y + grid.y + line * (TILE_H + GAP);
            let tile = r(x, y, grid.width, TILE_H);
            let sw = tile.inset(4.);
            let photo = i.checked_sub(3).and_then(|i| items.get(i));
            let preset = i < 3;
            let action = Action::Setting(match photo {
                Some(pic) => Button::Picture(pic.id),
                None => Button::Wallpaper(i.min(3) as u8),
            });
            let active = if let Some(pic) = photo {
                self.selected(pic.id, selected)
            } else {
                preset && selected == i as u8
            };
            let hot = ui.inputs.hot == Some(action);
            if available {
                ui.hit(action, tile, 11.);
            }
            if active {
                ui.c.rim(tile.inset(0.5), 10.5, p.action, 1.);
                ui.c.rim(tile.inset(1.5), 9.5, p.action, 0.85);
            } else if hot {
                ui.c.rim(tile.inset(0.5), 10.5, p.muted, 0.6);
            }
            if let Some(pic) = photo {
                ui.c.round(sw, 7., 0x1a1d25);
                if self
                    .textures
                    .get(&pic.id)
                    .is_none_or(|(t, _)| *t != ui.c.target)
                {
                    let Pixels(w, h, bytes) = &pic.pixels;
                    if let Some(image) = ui.c.bitmap(*w, *h, bytes) {
                        self.textures.insert(pic.id, (ui.c.target.clone(), image));
                    }
                }
                if let Some((_, image)) = self.textures.get(&pic.id) {
                    ui.c.rounded_image(image, sw, 7., true);
                }
                let remove = Action::Setting(Button::RemovePicture(pic.id));
                let show = hot
                    || ui.inputs.hot == Some(remove)
                    || ui.inputs.focus == Some(remove)
                    || ui.inputs.down == Some(remove);
                if available {
                    let hit = r(x + tile.w - 23., y, 23., 23.);
                    if show {
                        ui.hit(remove, hit, 11.);
                        let (cx, cy) = hit.mid();
                        let ink = if ui.inputs.hot == Some(remove) {
                            p.danger
                        } else {
                            0x161a24
                        };
                        ui.c.round_a(hit.inset(2.), 9.5, ink, 0.92);
                        ui.c.icon("close", cx, cy, 12., Some(0xffffff));
                    } else {
                        ui.inputs.areas.push((remove, hit));
                        ui.inputs.focus_only.push(remove);
                    }
                }
            } else if preset {
                let colors = [
                    [0x252731, 0x181a21, 0x0c0d11],
                    [0x141932, 0x157775, 0x252257],
                    [0x311e46, 0x953d51, 0x3b2257],
                ][i];
                ui.c.gradient_direction(sw, 7., colors, 0.5, true);
                if i == 2 {
                    ui.c.round(
                        r(sw.x + sw.w * 0.72 - 4., sw.y + sw.h * 0.4 - 4., 8., 8.),
                        4.,
                        0xffb285,
                    );
                }
                if i != 0 {
                    paint_hills(ui.c, sw);
                }
                ui.c.round_a(r(sw.x + 7., sw.y + 8., 16., 2.), 1., 0xffffff, 0.686);
                ui.c.round_a(r(sw.x + 7., sw.y + 14., 24., 2.), 1., 0xffffff, 0.435);
            } else {
                let ink = if hot { p.action } else { p.muted };
                ui.c.round(sw, 7., p.soft);
                ui.c.rim(sw, 7., p.line, 1.);
                let (cx, cy) = sw.mid();
                let scale = ui.c.text_scale();
                if sw.w >= 26. * scale + 26. {
                    let start = cx - (26. * scale + 18.) / 2.;
                    ui.c.material("add_rounded", start + 7., cy, 16., ink);
                    ui.c.center(
                        r(start + 16., sw.y, 26. * scale + 4., sw.h),
                        "添加",
                        13.,
                        500,
                        ink,
                    );
                } else if sw.w >= 26. * scale + 6. {
                    ui.c.center(sw, "添加", 13., 500, ink);
                } else {
                    ui.c.material("add_photo_alternate_outlined", cx, cy, 20., ink);
                }
            }
            if active {
                let mark = r(sw.x + 3., sw.y + sw.h - 18., 15., 15.);
                ui.c.round(mark, 7.5, p.action);
                ui.c.rim(mark, 7.5, 0xffffff, 0.9);
                ui.c.icon("check", mark.mid().0, mark.mid().1, 11., Some(0xffffff));
            }
        }
    }
}
