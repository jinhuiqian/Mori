//! Bounded document grid. Visible text has one DirectWrite hit map for
//! drawing and selection. Off-screen rows retain only cumulative heights.
use super::*;
use crate::graphics::DocumentText;

type Position = (usize, usize, usize);
#[derive(Clone, Copy)]
enum Drag {
    Text,
    Horizontal(f32, f32),
    Vertical(f32, f32),
}
struct Span {
    row: usize,
    column: usize,
    x: f32,
    y: f32,
    text: DocumentText,
}
#[derive(Default)]
pub(super) struct Sheet {
    layout: Option<(f32, bool, f32)>,
    pad: f32,
    all: bool,
    widths: Vec<f32>,
    numeric: Vec<bool>,
    starts: Vec<f32>,
    heading: bool,
    sticky: bool,
    frame: R,
    horizontal: R,
    vertical: R,
    spans: Vec<Span>,
    drag: Option<Drag>,
    selection: Option<(Position, Position)>,
}
fn number(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let s = s.strip_suffix('%').unwrap_or(s);
    let whole = if let Some((whole, decimals)) = s.split_once('.') {
        if decimals.is_empty() || !decimals.bytes().all(|n| n.is_ascii_digit()) {
            return false;
        }
        whole
    } else {
        s
    };
    !whole.is_empty() && whole.bytes().all(|n| n.is_ascii_digit() || n == b',')
}
fn length(s: &str) -> f32 {
    let mut len = 0.;
    for ch in s.chars() {
        len += if ch >= '\u{2e80}' { 1.05 } else { 0.62 };
        if len > 20. {
            break;
        }
    }
    len
}
impl Sheet {
    fn layout(
        &mut self,
        ui: &mut Ui,
        rows: &[Vec<String>],
        width: f32,
        full: bool,
        em: f32,
        pad: f32,
        py: f32,
    ) {
        let scaled = em * ui.c.text_scale();
        if self.layout == Some((width, full, scaled)) {
            return;
        }
        self.layout = Some((width, full, scaled));
        self.drag = None;
        self.heading = rows.len() > 1
            && rows[0].iter().filter(|v| !v.is_empty()).count() >= 2
            && rows[0].iter().all(|v| !number(v));
        let n = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        self.widths = vec![scaled * 3.3 + 2. * pad; n];
        let mut numbers = vec![None; n];
        for (i, row) in rows.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                self.widths[j] = self.widths[j]
                    .max(scaled * length(v).min(if full { 20. } else { 12. }) + 2. * pad + 3.);
                if (i != 0 || !self.heading) && !v.is_empty() {
                    numbers[j] = Some(numbers[j].unwrap_or(true) && number(v));
                }
            }
        }
        self.numeric = numbers.into_iter().map(|n| n.unwrap_or(false)).collect();
        // A short table can usually fit by sharing the excess over its
        // gutters. Never shrink the type or wrap a number just to make it fit.
        let spare = (width - self.widths.iter().sum::<f32>()) / n as f32;
        let extra = if spare >= -pad { spare } else { 0. };
        self.pad = pad + extra.min(0.) * 0.5;
        let pad = self.pad;
        for w in &mut self.widths {
            *w += extra;
        }
        self.starts.clear();
        let mut top = 0.;
        for (i, row) in rows.iter().enumerate() {
            self.starts.push(top);
            let mut height = scaled * 1.4;
            let weight = if i == 0 && self.heading { 600 } else { 400 };
            for (j, v) in row.iter().enumerate() {
                let available = self.widths[j] - 2. * pad;
                // Only shape a non-visible cell now if it might wrap.
                if !v.contains('\n')
                    && (v.chars().take(256).count() as f32) * scaled * 1.06 <= available
                {
                    continue;
                }
                if let Some(run) =
                    ui.c.document_text(v, available, em, weight, self.numeric[j])
                {
                    height = height.max(run.height);
                }
            }
            top += height + 2. * py;
        }
        self.starts.push(top);
    }
    fn ordered(&self) -> Option<(Position, Position)> {
        let (a, b) = self.selection?;
        (a != b).then_some((a.min(b), a.max(b)))
    }
    fn range(&self, i: usize, j: usize, raw: &str) -> std::ops::Range<usize> {
        let Some((a, b)) = self.ordered() else {
            return 0..0;
        };
        if a.0 != b.0 && !self.all {
            return if (a.0..=b.0).contains(&i) && (a.1.min(b.1)..=a.1.max(b.1)).contains(&j) {
                0..raw.encode_utf16().count()
            } else {
                0..0
            };
        }
        if (i, j) < (a.0, a.1) || (i, j) > (b.0, b.1) {
            return 0..0;
        }
        let len = raw.encode_utf16().count();
        let lo = if (a.0, a.1) == (i, j) {
            a.2.min(len)
        } else {
            0
        };
        let hi = if (b.0, b.1) == (i, j) {
            b.2.min(len)
        } else {
            len
        };
        lo..hi
    }
    pub(super) fn selected(&self, rows: &[Vec<String>]) -> Option<String> {
        let (a, b) = self.ordered()?;
        let mut result = String::new();
        let block = a.0 != b.0 && !self.all;
        for i in a.0..=b.0 {
            let row = rows.get(i)?;
            if i > a.0 {
                result.push('\n');
            }
            let (start, end) = if block {
                (a.1.min(b.1), a.1.max(b.1) + 1)
            } else if self.all {
                (0, row.len())
            } else {
                (a.1, b.1 + 1)
            };
            for j in start..end {
                if j > start {
                    result.push('\t');
                }
                let Some(v) = row.get(j) else { continue };
                if block || self.all {
                    if (a.0 != b.0 || end - start > 1) && v.contains(['\n', '\r', '\t', '"']) {
                        result.push('"');
                        for ch in v.chars() {
                            if ch == '"' {
                                result.push('"')
                            }
                            result.push(ch);
                        }
                        result.push('"');
                    } else {
                        result.push_str(v);
                    }
                } else {
                    let part = self.range(i, j, v);
                    if part.start == 0 && part.end == v.encode_utf16().count() {
                        result.push_str(v);
                    } else {
                        let units = v
                            .encode_utf16()
                            .skip(part.start)
                            .take(part.len())
                            .collect::<Vec<_>>();
                        result.push_str(&String::from_utf16_lossy(&units));
                    }
                }
            }
        }
        (!result.is_empty()).then_some(result)
    }
    pub(super) fn select_all(&mut self, rows: &[Vec<String>]) {
        if let Some(v) = rows.last().and_then(|r| r.last()) {
            self.all = true;
            self.selection = Some((
                (0, 0, 0),
                (
                    rows.len() - 1,
                    rows.last().unwrap().len() - 1,
                    v.encode_utf16().count(),
                ),
            ));
        }
    }
    fn position(&self, x: f32, y: f32, sx: f32, sy: f32, rows: &[Vec<String>]) -> Option<Position> {
        let left = x - self.frame.x + sx;
        let top = y - self.frame.y;
        let offset = if self.sticky && top < self.starts[1] {
            top
        } else {
            top + sy
        };
        let i = self
            .starts
            .partition_point(|y| *y <= offset)
            .saturating_sub(1)
            .min(rows.len() - 1);
        let row = rows.get(i)?;
        let mut remaining = left;
        let mut j = 0;
        while j + 1 < row.len() && remaining > self.widths[j] {
            remaining -= self.widths[j];
            j += 1;
        }
        let raw = row.get(j)?;
        let n = self
            .spans
            .iter()
            .find(|s| s.row == i && s.column == j)
            .map(|s| s.text.offset(x - s.x, y - s.y))
            .unwrap_or_else(|| {
                if remaining > self.widths[j] / 2. {
                    raw.encode_utf16().count()
                } else {
                    0
                }
            });
        Some((i, j, n))
    }
    pub(super) fn paint(
        &mut self,
        ui: &mut Ui,
        rows: &[Vec<String>],
        mut view: R,
        full: bool,
        x: &mut f32,
        scroll: &mut f32,
        limit: &mut f32,
        max: &mut f32,
    ) {
        let (em, pad, py) = if full { (14., 12., 10.) } else { (12., 8., 7.) };
        self.layout(ui, rows, view.w, full, em, pad, py);
        let pad = self.pad;
        let width = self.widths.iter().sum::<f32>();
        *limit = if width > view.w + 0.1 {
            width - view.w
        } else {
            0.
        };
        if *limit > 0. {
            view.h = (view.h - 14.).max(1.);
        }
        *max = (self.starts[rows.len()] - view.h).max(0.);
        *scroll = scroll.clamp(0., *max);
        *x = x.clamp(0., *limit);
        self.sticky = self.heading
            && view.h >= 7. * em * ui.c.text_scale()
            && self.starts[1] < view.h * 0.45
            && rows[0]
                .iter()
                .all(|s| s.encode_utf16().count() <= 16 && !s.contains('\n'));
        let fixed = if self.sticky { self.starts[1] } else { 0. };
        self.frame = view;
        self.spans.clear();
        let p = ui.p;
        let first = self
            .starts
            .partition_point(|&v| v <= *scroll + fixed)
            .saturating_sub(1);
        let stop = self
            .starts
            .partition_point(|y| *y < *scroll + view.h)
            .min(rows.len());
        for i in (first..stop).chain(self.sticky.then_some(0)) {
            let header = i == 0 && self.heading;
            let y = view.y + self.starts[i] - if i == 0 && self.sticky { 0. } else { *scroll };
            if y >= view.y + view.h {
                continue;
            }
            let height = self.starts[i + 1] - self.starts[i];
            let v = if i == 0 { 0. } else { fixed };
            ui.c.clip(r(view.x, view.y + v, view.w, view.h - v));
            if header {
                ui.c.round(
                    r(view.x, y, view.w, height),
                    0.,
                    crate::graphics::blend(p.paper, p.ink, 0.05),
                );
            }
            ui.separator(r(view.x, y + height - 1., view.w, 1.));
            let mut left = view.x - *x;
            for (j, raw) in rows[i].iter().enumerate() {
                let w = self.widths[j];
                if left >= view.x + view.w {
                    break;
                }
                if left + w >= view.x {
                    if let Some(run) = ui.c.document_text(
                        raw,
                        w - 2. * pad,
                        em,
                        if header { 600 } else { 400 },
                        self.numeric[j],
                    ) {
                        let start = left + pad;
                        ui.c.draw_document_text(
                            &run,
                            start,
                            y + py,
                            if header { p.muted } else { p.ink },
                            self.range(i, j, raw),
                            crate::graphics::blend(p.paper, p.action, 0.24),
                        );
                        self.spans.push(Span {
                            row: i,
                            column: j,
                            x: start,
                            y: y + py,
                            text: run,
                        });
                    }
                }
                left += w;
            }
            ui.c.pop();
        }
        self.horizontal = R::default();
        self.vertical = R::default();
        if *limit > 0. {
            let w = (view.w * view.w / width).max(14.).min(view.w);
            self.horizontal = r(
                view.x + (view.w - w) * *x / *limit,
                view.y + view.h + 6.,
                w,
                7.,
            );
            ui.c.round_a(self.horizontal, 3.5, p.muted, 0.50);
        }
        if *max > 0. && view.h > fixed {
            let track = view.h - fixed;
            let h = (track * track / (track + *max)).max(14.).min(track);
            self.vertical = r(
                view.x + view.w - 6.,
                view.y + fixed + (track - h) * *scroll / *max,
                5.,
                h,
            );
            ui.c.round_a(self.vertical, 2.5, p.muted, 0.45);
        }
    }
}
impl Inspector {
    fn cells(&self) -> Option<&[Vec<String>]> {
        match self.content.as_ref()? {
            Content::Text {
                table: Some(rows), ..
            } => Some(rows),
            _ => None,
        }
    }
    pub fn sheet_start(&mut self, x: f32, y: f32) -> bool {
        let Some(rows) = self.cells() else {
            return false;
        };
        let s = &self.sheet;
        let drag = if self.limit > 0. && s.horizontal.inset(-3.).contains(x, y) {
            Drag::Horizontal(x, self.x)
        } else if self.max > 0. && s.vertical.inset(-3.).contains(x, y) {
            Drag::Vertical(y, self.scroll)
        } else if s.frame.contains(x, y) {
            let Some(at) = s.position(x, y, self.x, self.scroll, rows) else {
                return false;
            };
            self.sheet.all = false;
            self.sheet.selection = Some((at, at));
            Drag::Text
        } else {
            return false;
        };
        self.sheet.drag = Some(drag);
        true
    }
    pub fn sheet_move(&mut self, x: f32, y: f32, release: bool) -> bool {
        let Some(drag) = self.sheet.drag else {
            return false;
        };
        let s = &self.sheet;
        match drag {
            Drag::Text => {
                if let Some((from, _)) = s.selection {
                    if let Some(at) = self
                        .cells()
                        .and_then(|rows| s.position(x, y, self.x, self.scroll, rows))
                    {
                        self.sheet.selection = Some((from, at));
                    }
                }
            }
            Drag::Horizontal(at, start) => {
                self.x = (start + (x - at) * self.limit / (s.frame.w - s.horizontal.w).max(1.))
                    .clamp(0., self.limit)
            }
            Drag::Vertical(at, start) => {
                let fixed = if s.sticky { s.starts[1] } else { 0. };
                self.scroll = (start
                    + (y - at) * self.max / (s.frame.h - fixed - s.vertical.h).max(1.))
                .clamp(0., self.max)
            }
        }
        if release {
            self.sheet_cancel();
        }
        true
    }
    pub fn sheet_cancel(&mut self) {
        self.sheet.drag = None;
    }
}
impl App {
    pub fn select_table(&mut self, copy: bool) -> bool {
        let Some(p) = self.preview.as_ref() else {
            return false;
        };
        if !p.active(self) || self.panel.is_some() || self.photos.viewer.is_some() {
            return false;
        }
        let view = self.preview.as_mut().unwrap();
        let Some(Content::Text {
            table: Some(rows), ..
        }) = view.content.as_ref()
        else {
            return false;
        };
        if copy {
            let Some(text) = view.sheet.selected(rows) else {
                return false;
            };
            self.intent = Some(Intent::Copy(text, false));
        } else {
            view.sheet.select_all(rows);
        }
        true
    }
}
#[test]
fn grid_gutters_keep_small_reports_visible_and_copy_only_the_marked_block() {
    let rows = vec![
        vec!["项目名称", "交付进度", "计划交付日", "负责人"],
        vec!["海桥客户合同", "62.5%", "2024-01-01", "方宁"],
        vec!["新增补充协议", "50%", "2024-01-02", "何佳"],
        vec!["差旅报销明细", "100%", "2024-01-03", "林工"],
    ]
    .into_iter()
    .map(|r| r.into_iter().map(str::to_owned).collect())
    .collect::<Vec<Vec<_>>>();
    let mut canvas = crate::graphics::Canvas::new(312, 205, 1., &crate::data::fonts()).unwrap();
    let mut controls = Controls::default();
    let mut sheet = Sheet::default();
    let (mut x, mut y, mut limit, mut max) = (0., 0., 0., 0.);
    for factor in [1., 1.5] {
        canvas.set_text_scale(factor);
        canvas.start(0xffffff);
        let mut ui = Ui {
            c: &mut canvas,
            p: Colors::new(false),
            inputs: &mut controls,
        };
        sheet.paint(
            &mut ui,
            &rows,
            r(8., 6., 295., 188.),
            false,
            &mut x,
            &mut y,
            &mut limit,
            &mut max,
        );
        assert!(canvas.finish());
        if factor == 1. {
            assert_eq!(limit, 0.);
            assert!(sheet.pad >= 4.);
            assert!(sheet.spans.iter().any(|s| s.column == 3 && s.row == 3));
            let p = sheet.position(9., 10., 0., 0., &rows).unwrap();
            let q = sheet
                .position(
                    8. + sheet.widths[0] + sheet.widths[1] - 1.,
                    10.,
                    0.,
                    0.,
                    &rows,
                )
                .unwrap();
            sheet.selection = Some((p, q));
            assert_eq!(sheet.selected(&rows).unwrap(), "项目名称\t交付进度");
        } else {
            assert!(limit > 0.);
        }
    }
    sheet.selection = Some(((3, 1, 0), (1, 2, 2)));
    assert_eq!(sheet.range(2, 3, "何佳"), 0..0);
    assert_eq!(
        sheet.selected(&rows).unwrap(),
        "62.5%\t2024-01-01\n50%\t2024-01-02\n100%\t2024-01-03"
    );
    let rows = vec![vec!["a".into(), "长\n行".into()], vec!["c".into()]];
    sheet.selection = Some(((0, 1, 1), (1, 0, 0)));
    assert_eq!(sheet.selected(&rows).unwrap(), "a\t\"长\n行\"\nc\t");
    sheet.select_all(&rows);
    assert_eq!(sheet.selected(&rows).unwrap(), "a\t\"长\n行\"\nc");
}
#[cfg(test)]
impl Inspector {
    pub fn verify_sheet(&mut self) {
        assert!(self.sheet.sticky && self.sheet.numeric[1] && !self.sheet.numeric[0]);
        let s = &self.sheet;
        let start = (s.frame.x + 1., s.frame.y + 6.);
        let end = (s.frame.x + s.widths[0] + s.widths[1] - 1., s.frame.y + 10.);
        assert!(self.sheet_start(start.0, start.1));
        assert!(self.sheet_move(end.0, end.1, true));
        let selected = self.sheet.selected(self.cells().unwrap()).unwrap();
        assert_eq!(selected, "项目名称\t交付进度");
    }
    pub fn sample_excerpt(&mut self, raw: &str) {
        self.request.name = "会议记录.csv".into();
        self.content = Some(documents::inspect(&self.request.name, raw.as_bytes(), 0).unwrap());
        self.sheet = Default::default();
        self.scroll = 0.;
        self.x = 0.;
    }
    pub fn check_scrolled(&self) {
        assert!(self.scroll > 0. && self.sheet.sticky);
        assert_eq!(
            self.sheet
                .position(
                    self.sheet.frame.x + 10.,
                    self.sheet.frame.y + 5.,
                    self.x,
                    self.scroll,
                    self.cells().unwrap()
                )
                .unwrap()
                .0,
            0
        );
    }
}
