//! The capture stays alive underneath the review. Escape returns to the
//! previous crop; only an explicit pin or copy finalizes it.
use super::translated::Rendered;
use super::*;
use crate::translation::{
    ocr::Line,
    packages::{self, Job as Download, Operation, State as DownloadState},
    worker::{self, Service, Update},
};
use mori_workspace::Page as PageTarget;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc,
};
static NEXT_TICKET: AtomicU64 = AtomicU64::new(0xD300000000000000);
mod input;
mod paint;
mod pairs;
#[cfg(test)]
mod tests;
const BACK: usize = 401;
const COPY: usize = 402;
const PART: usize = 408;
const PART_FEEDBACK: usize = 0x775;
const PIN: usize = 403;
const INDEX: usize = 404;
const FAVORITE: usize = 405;
const TODO: usize = 406;
const TRANSLATE: usize = 407;
const BUILD: u32 = WM_APP + 0x773;
const MODEL_EVENT: u32 = WM_APP + 0x77b;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Text,
    Image,
    Original,
    Pairs,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Back,
    Retry,
    Recognized,
    Cancel,
    Copy,
    CopySelection,
    Pin,
    Translate,
    Favorite,
    Todo,
    Merge,
    Restore,
    Zoom(i8),
    Direction,
    Model,
    License,
    Service,
    View(Page),
}
#[derive(Default)]
struct Geometry {
    w: i32,
    h: i32,
    at: Point,
    frame: R,
    dock: R,
    edit: R,
    source: R,
}
impl Geometry {
    fn edit_interior(&self) -> R {
        let b = self.edit;
        let pad = if b.h >= 96. {
            12.
        } else if b.h >= 56. {
            4.
        } else {
            1.
        };
        r(
            b.x + 16.,
            b.y + pad,
            (b.w - 32.).max(1.),
            (b.h - 2. * pad).max(1.),
        )
    }
}
struct ViewImage {
    zoom: f32,
    x: f32,
    y: f32,
    src: Option<(Point, f32, f32)>,
}
impl Default for ViewImage {
    fn default() -> Self {
        Self {
            zoom: 1.,
            x: 0.,
            y: 0.,
            src: None,
        }
    }
}
struct Prepared {
    stop: Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<Option<Rendered>>,
}
impl Drop for Prepared {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}
pub(super) struct Review {
    pub(super) picker: HWND,
    pub(super) modal: bool,
    device: String,
    hash: Option<String>,
    scan: Scan,
    service: Service,
    provider: u8,
    download: Option<Download>,
    pack_needed: bool,
    from_label: &'static str,
    unsupported: bool,
    deadline: Option<std::time::Instant>,
    source: Vec<Line>,
    translated: Vec<Line>,
    // Scope reuse to this capture, provider and direction. No extra image buffers.
    phrases: [std::collections::HashMap<String, String>; 4],
    output: Option<Rendered>,
    building: Option<Prepared>,
    token: usize,
    page: Page,
    overlay: bool,
    original: String,
    error: String,
    feedback: &'static str,
    copied_selection: bool,
    busy: bool,
    saving: bool,
    save_ticket: u64,
    target: Option<bool>,
    edited: bool,
    merge: Option<(String, u32, u32)>,
    dark: bool,
    scale: f32,
    monitor: RECT,
    geo: Geometry,
    input: HWND,
    rich: Option<drawing::rich::Library>,
    has_break: bool,
    font: HFONT,
    reader: crate::accessible::Field,
    canvas: Option<Canvas>,
    image: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap>,
    source_view: ViewImage,
    crop_origin: (f32, f32),
    pairs: pairs::Pairs,
    scroll: f32,
    max_scroll: f32,
    thumb_grab: Option<f32>,
    edge_pointer: Option<(f32, f32)>,
    buttons: Vec<(Button, R)>,
    hot: Option<Button>,
    down: Option<Button>,
}
impl Review {
    // Drawing and pointer zoom must use the same fit. For a portrait
    // image the text workspace also adds a horizontal inset.
    fn tall_source(&self) -> bool {
        let b = self.geo.source;
        self.page == Page::Text
            && self.scan.h as f32 > self.scan.w as f32 * 1.55
            && self.scan.h as f32 * (b.w / self.scan.w.max(1) as f32) > b.h * 1.4
    }
    fn image_bounds(&self, zoom: f32) -> R {
        let b = self.geo.source;
        let (w, h) = self.source_size();
        let fit = b.w / w.max(1) as f32;
        let ratio = if self.page == Page::Text && !self.tall_source() {
            fit.min(b.h / h.max(1) as f32)
        } else {
            fit.min(1. / self.scale)
        } * zoom;
        let width = ratio * w as f32;
        let pad = if self.page == Page::Text {
            (b.w - width).max(0.) * 0.5
        } else {
            0.
        };
        let height = h as f32 * ratio;
        let top = if self.page == Page::Text {
            (b.h - height).max(0.) * 0.5
        } else {
            0.
        };
        r(b.x + pad, b.y + top, width, height)
    }
    fn translated_image(&self) -> Option<&Rendered> {
        self.output.as_ref().filter(|_| self.page == Page::Image)
    }
    fn source_size(&self) -> (usize, usize) {
        self.translated_image()
            .map_or((self.scan.w, self.scan.h), |p| {
                (
                    p.image.size.w.max(1) as usize,
                    p.image.size.h.max(1) as usize,
                )
            })
    }
    // Store the visible top left in the original crop's pixels. A translation
    // may wrap onto extra rows or widen the canvas to keep text legible.
    fn remember_crop(&mut self) {
        if !matches!(self.page, Page::Original | Page::Image) {
            return;
        }
        let v = &self.source_view;
        let bounds = self.image_bounds(v.zoom);
        if bounds.w <= 0. {
            return;
        }
        let scale = self.source_size().0 as f32 / bounds.w;
        let x = v.x.clamp(0., (bounds.w - self.geo.source.w).max(0.)) * scale;
        let y = v.y.clamp(0., (bounds.h - self.geo.source.h).max(0.)) * scale;
        self.crop_origin = (
            x,
            self.translated_image().map_or(y, |out| out.original_y(y)),
        );
    }
    fn restore_crop(&mut self) {
        if !matches!(self.page, Page::Original | Page::Image) {
            return;
        }
        let (x, y) = self.crop_origin;
        let bounds = self.image_bounds(self.source_view.zoom);
        let scale = bounds.w / self.source_size().0.max(1) as f32;
        self.source_view.x = (x * scale).min((bounds.w - self.geo.source.w).max(0.));
        self.source_view.y = (self.translated_image().map_or(y, |out| out.translated_y(y)) * scale)
            .min((bounds.h - self.geo.source.h).max(0.));
    }
    fn reset_reading(&mut self) {
        self.copied_selection = false;
        self.thumb_grab = None;
        self.edge_pointer = None;
        self.pairs = Default::default();
        self.scroll = 0.;
        self.max_scroll = 0.;
        self.source_view = Default::default();
        self.crop_origin = (0., 0.);
        self.image = None;
    }
    // The list, OCR preview and translated canvas share one thumb geometry.
    // Each viewport keeps its own position when switching reading modes.
    fn rail_frame(&self) -> R {
        if self.page == Page::Pairs {
            self.geo.frame
        } else {
            self.geo.source
        }
    }
    fn thumb_track(&self) -> R {
        let b = self.rail_frame();
        let pairs = self.page == Page::Pairs;
        let pad = (if pairs { 10f32 } else { 7. }).min(((b.h - 24.) * 0.5).max(0.));
        let width = if pairs { 4. } else { 3. };
        r(b.x + b.w - 2. * width, b.y + pad, width, b.h - 2. * pad)
    }
    fn scroll_range(&self) -> (f32, f32) {
        if self.page == Page::Pairs {
            return (self.scroll, self.max_scroll);
        }
        let height = self.image_bounds(self.source_view.zoom).h;
        (self.source_view.y, (height - self.geo.source.h).max(0.))
    }
    fn thumb(&self) -> Option<R> {
        let frame = self.rail_frame();
        let (position, max) = self.scroll_range();
        if frame.w < 12.
            || max <= 1.
            || frame.h <= 20.
            || (self.page != Page::Pairs && frame.h <= 35.)
        {
            return None;
        }
        let track = self.thumb_track();
        let height = (track.h * frame.h / (frame.h + max)).clamp(20., (track.h - 1.).max(20.));
        Some(r(
            track.x,
            track.y + (track.h - height) * (position / max).clamp(0., 1.),
            track.w,
            height,
        ))
    }
    fn over_rail(&self, x: f32, y: f32) -> bool {
        let area = self.rail_frame();
        area.contains(x, y) && x >= area.x + area.w - 11. && self.thumb().is_some()
    }
    fn begin_rail(&mut self, x: f32, y: f32) -> bool {
        if !self.over_rail(x, y) {
            return false;
        }
        let Some(thumb) = self.thumb() else {
            return false;
        };
        let grab = (y - thumb.y) / thumb.h;
        self.thumb_grab = Some(if (0.0..=1.0).contains(&grab) {
            grab
        } else {
            0.5
        });
        self.move_thumb(y);
        true
    }
    fn move_thumb(&mut self, y: f32) {
        if let (Some(grab), Some(b)) = (self.thumb_grab, self.thumb()) {
            let track = self.thumb_track();
            let pos = ((y - track.y - b.h * grab) / (track.h - b.h).max(1.)).clamp(0., 1.)
                * self.scroll_range().1;
            if self.page == Page::Pairs {
                self.scroll = pos
            } else {
                self.source_view.y = pos
            }
        }
    }
    fn pan_image(&mut self, point: Point) {
        let Some((start, dx, dy)) = self.source_view.src else {
            return;
        };
        let visible = self.geo.source;
        let bounds = self.image_bounds(self.source_view.zoom);
        self.source_view.x = (dx + (start.x - point.x) as f32 / self.scale)
            .clamp(0., (bounds.w - visible.w).max(0.));
        self.source_view.y = (dy + (start.y - point.y) as f32 / self.scale)
            .clamp(0., (bounds.h - visible.h).max(0.));
    }
}
impl Drop for Review {
    fn drop(&mut self) {
        self.reader.clear();
        // An attach failure or an explicit view removal can drop Review
        // before its owner. Destroy the edit while its window class and
        // font are still live, and never touch a recycled HWND.
        unsafe {
            self.release_input();
        }
        self.building.take();
        self.service.shutdown();
        if !self.font.is_null() {
            unsafe {
                DeleteObject(self.font);
            }
        }
    }
}
impl Review {
    pub(super) unsafe fn todo_saved(&mut self, w: HWND) {
        self.status(w, "已转为待办");
    }
    fn ready(&self) -> bool {
        !self.busy && !self.translated.is_empty() && self.translated.len() == self.source.len()
    }
    fn new(
        picker: HWND,
        device: String,
        hash: Option<String>,
        scan: Scan,
        direct: bool,
        dark: bool,
        service: Service,
        monitor: RECT,
        scale: f32,
    ) -> Self {
        let mut v = Self {
            picker,
            device,
            hash,
            scan,
            service,
            provider: 0,
            download: None,
            pack_needed: false,
            from_label: "英译中",
            unsupported: false,
            deadline: None,
            source: vec![],
            translated: vec![],
            phrases: Default::default(),
            output: None,
            building: None,
            token: 0,
            page: if direct { Page::Image } else { Page::Text },
            overlay: direct,
            original: String::new(),
            error: String::new(),
            feedback: "",
            copied_selection: false,
            busy: true,
            saving: false,
            save_ticket: NEXT_TICKET.fetch_add(1, Ordering::Relaxed),
            target: None,
            edited: false,
            merge: None,
            dark,
            scale,
            monitor,
            geo: Default::default(),
            modal: false,
            input: null_mut(),
            rich: None,
            has_break: false,
            font: null_mut(),
            reader: Default::default(),
            canvas: None,
            image: None,
            source_view: Default::default(),
            crop_origin: (0., 0.),
            pairs: Default::default(),
            scroll: 0.,
            max_scroll: 0.,
            thumb_grab: None,
            edge_pointer: None,
            buttons: vec![],
            hot: None,
            down: None,
        };
        v.geo = v.layout();
        v
    }
    pub(super) fn bounds(&self) -> (Point, Size) {
        (
            self.geo.at,
            Size {
                w: self.geo.w,
                h: self.geo.h,
            },
        )
    }
    unsafe fn status(&mut self, w: HWND, text: &'static str) {
        let resize = self.feedback.is_empty() != text.is_empty();
        self.feedback = text;
        if resize {
            self.place(w);
        } else {
            InvalidateRect(w, null(), 0);
        }
    }
    fn phrase_slot(&self) -> usize {
        self.provider as usize * 2 + usize::from(self.target == Some(true))
    }
    unsafe fn watch_worker(&mut self, w: HWND) {
        let ms = match (self.target, self.provider) {
            (None, _) => 70_000,
            (Some(_), 0) => 15_000,
            _ => 22_000,
        };
        self.deadline =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(ms as u64));
        if SetTimer(w, worker::TIMEOUT, ms, None) == 0 {
            self.fail(w, "处理未启动，请重试。");
        }
    }
    unsafe fn stop_watch(&mut self, w: HWND) {
        if self.deadline.take().is_some() {
            KillTimer(w, worker::TIMEOUT);
        }
    }
    unsafe fn fail(&mut self, w: HWND, s: impl Into<String>) {
        self.stop_watch(w);
        self.service.cancel();
        self.building.take();
        self.busy = false;
        self.error = s.into();
        self.pack_needed = self.provider == 0 && packages::needs_model(&self.error);
        self.place(w);
    }
    unsafe fn model_action(&mut self, w: HWND) {
        if !self.pack_needed {
            return;
        }
        if let Some(j) = self.download.as_ref() {
            j.pause();
            return;
        }
        self.service.shutdown();
        self.token = self.token.wrapping_add(1);
        match Download::start(w as usize, MODEL_EVENT, self.token, Operation::Download) {
            Ok(task) => {
                self.download = Some(task);
                self.error = "正在下载 VoxNexus…".into();
            }
            Err(e) => self.error = e.into(),
        }
        self.place(w);
    }
    unsafe fn model_update(&mut self, w: HWND) {
        let Some(job) = &self.download else {
            return;
        };
        match job.state() {
            DownloadState::Progress(n) => self.error = format!("正在下载 VoxNexus  ·  {n}%"),
            DownloadState::Done(r) => {
                self.download = None;
                match r {
                    Ok(()) => {
                        if self.pack_needed && self.provider == 0 {
                            if let Some(zh) = self.target {
                                self.translate(w, zh);
                                return;
                            }
                        }
                    }
                    Err(e) => self.error = e.into(),
                }
            }
        }
        InvalidateRect(w, null(), 0);
    }
    unsafe fn toggle_service(&mut self, w: HWND) {
        let Some(zh) = self.target else {
            return;
        };
        if self.busy {
            return;
        }
        self.provider = 1 - self.provider;

        self.translate(w, zh);
    }
    pub(super) unsafe fn begin(&mut self, w: HWND) {
        self.stop_watch(w);
        self.unsupported = false;
        self.provider = 0;
        self.pack_needed = false;
        self.download = None;
        self.service.cancel();
        self.busy = true;
        self.error.clear();
        self.feedback = "";
        self.reset_reading();
        self.source.clear();
        self.phrases = Default::default();
        self.translated.clear();
        self.target = None;
        self.output = None;
        self.building.take();
        self.original.clear();
        self.edited = false;
        self.merge = None;
        self.token = self.token.wrapping_add(1);
        self.place(w);
        if !cfg!(test) {
            if let Err(e) = self.service.scan(
                w as usize,
                self.scan.w,
                self.scan.h,
                self.scan.bits.clone(),
                false,
            ) {
                self.fail(w, e);
            } else {
                self.watch_worker(w);
            }
        }
    }
    /// Reuse OCR on a translation failure. This changes only the local
    /// presentation. Text never leaves the PC unless a provider is chosen.
    unsafe fn show_recognized(&mut self, w: HWND, note: &'static str) {
        if self.original.trim().is_empty() {
            return;
        }
        if w.is_null() || !self.ensure_input(w) {
            self.fail(w, "文字窗口暂不可用，请重试。");
            return;
        }
        self.end_edge(w);
        self.service.shutdown();
        self.download = None;
        self.pack_needed = false;
        self.building.take();
        self.token = self.token.wrapping_add(1);
        self.busy = false;
        self.error.clear();
        self.feedback = note;
        self.has_break = self.original.contains(['\r', '\n']);
        self.edited = false;
        self.merge = None;
        self.target = None;
        self.translated.clear();
        self.output = None;
        self.reset_reading();
        if self.overlay {
            let style = GetWindowLongW(w, GWL_EXSTYLE) as u32;
            SetWindowLongW(w, GWL_EXSTYLE, (style & !WS_EX_LAYERED) as i32);
            self.overlay = false;
        }
        self.page = Page::Text;
        self.set_text(&self.original);
        self.place(w);
        if GetForegroundWindow() == w {
            SetFocus(self.input);
        }
    }
    unsafe fn accept(&mut self, w: HWND, update: Update) {
        match update {
            Update::Partial(_) => {
                if self.busy && self.deadline.is_some() {
                    self.watch_worker(w);
                }
                return;
            }
            Update::Failure(reason) => self.fail(w, reason),
            Update::Scan {
                original,
                regions,
                problem,
                ..
            } => {
                self.stop_watch(w);
                if original.trim().is_empty() {
                    self.fail(
                        w,
                        problem.unwrap_or_else(|| "未识别到文字，请调整选区。".to_owned()),
                    );
                    return;
                }
                self.original = original;
                self.source = regions;
                self.busy = false;
                if self.hash.is_some() {
                    dispatch(w, INDEX);
                }
                if self.page == Page::Text {
                    self.show_recognized(w, "");
                } else if self.original.encode_utf16().count() > 5000 {
                    self.show_recognized(w, "文字较长，可选中一段再翻译。");
                } else if problem.is_some() || self.source.is_empty() {
                    self.show_recognized(w, "已保留识别结果，可选中文字再翻译。");
                } else {
                    let source = crate::translation::Language::detect(&self.original);
                    self.unsupported = !source.local();
                    self.from_label = match source {
                        crate::translation::Language::Other => "译成中文",
                        crate::translation::Language::Japanese => "日译中",
                        crate::translation::Language::Korean => "韩译中",
                        _ => "英译中",
                    };
                    if source.local() {
                        self.translate(w, source != crate::translation::Language::Chinese);
                    } else {
                        self.target = Some(true);
                        self.fail(w, "本地暂不支持此语种");
                    }
                }
            }
            Update::Ready(output, _) => {
                if !self.busy {
                    return;
                }
                let Some(line) = self.source.get(self.translated.len()).cloned() else {
                    return;
                };
                self.append(line, output);
                self.next(w);
            }
        }
    }
    fn caption(&self, line: &Line) -> Option<String> {
        if self.provider == 0 && self.target == Some(true) {
            self.scan.ui_caption(line)
        } else {
            None
        }
    }
    fn push_line(&mut self, mut line: Line, rendered: String) {
        line.keep = rendered == line.text;
        line.text = rendered;
        self.translated.push(line);
    }
    fn append(&mut self, line: Line, output: String) {
        // A contextual control caption must never leak into matching prose.
        let rendered = self.caption(&line).unwrap_or_else(|| {
            let slot = self.phrase_slot();
            self.phrases[slot].insert(line.text.clone(), output.clone());
            output
        });
        self.push_line(line, rendered);
    }
    fn reuse_lines(&mut self) {
        let zh = self.target == Some(true);
        while let Some(line) = self.source.get(self.translated.len()) {
            let resolved = self
                .caption(line)
                .or_else(|| self.phrases[self.phrase_slot()].get(&line.text).cloned())
                .or_else(|| {
                    if self.provider != 0 {
                        return None;
                    }
                    let lang = crate::translation::Language::detect(&line.text);
                    if matches!(
                        lang,
                        crate::translation::Language::Japanese
                            | crate::translation::Language::Korean
                            | crate::translation::Language::Other
                    ) {
                        return None;
                    }
                    crate::translation::local_term(&line.text, i32::from(!zh))
                        .map(str::to_owned)
                        .or_else(|| crate::translation::local_literal(&line.text, zh))
                });
            let Some(text) = resolved else { break };
            self.push_line(line.clone(), text);
        }
    }
    unsafe fn translate(&mut self, w: HWND, zh: bool) {
        self.stop_watch(w);
        if self.source.is_empty() {
            self.fail(w, "文字超过 5000 字，请缩小选区。");
            return;
        }
        self.token = self.token.wrapping_add(1);
        self.service.cancel();
        self.building.take();
        self.remember_crop();
        let (origin, zoom, scroll) = (self.crop_origin, self.source_view.zoom, self.scroll);
        self.end_edge(w);
        self.reset_reading();
        self.crop_origin = origin;
        self.source_view.zoom = zoom;
        self.scroll = scroll;
        self.translated.clear();
        self.output = None;
        self.error.clear();
        self.feedback = "";
        self.target = Some(zh);
        self.download = None;
        self.pack_needed = false;
        self.busy = true;
        self.place(w);
        self.restore_crop();
        self.next(w);
    }
    unsafe fn next(&mut self, w: HWND) {
        let first_request = self.translated.is_empty();
        self.reuse_lines();
        if let Some(line) = self.source.get(self.translated.len()) {
            let lang = if self.target == Some(true) { 0 } else { 1 };
            if self.provider == 0 && first_request && !packages::installed() {
                if let Some((task, percent)) = Download::watch(w as usize, MODEL_EVENT, self.token)
                {
                    self.download = Some(task);
                    self.busy = false;
                    self.pack_needed = true;
                    self.error = format!("正在下载 VoxNexus  ·  {percent}%");
                    self.place(w);
                    return;
                }
                // The transfer may have finished between the check and subscription.
                if !packages::installed() {
                    self.fail(w, crate::translation::MISSING);
                    return;
                }
            }
            if let Err(e) = self
                .service
                .start(w as usize, lang, self.provider, line.text.clone())
            {
                self.fail(w, e);
                return;
            }
            self.watch_worker(w);
            InvalidateRect(w, null(), 0);
            return;
        }
        self.stop_watch(w);
        // No model is needed while the user reads, zooms or copies a result.
        // Release it before allocating the translated image.
        self.service.shutdown();
        // Build the image away from the input loop. Only this request can
        // attach the result, even when a second direction is chosen.
        let scan = self.scan.clone();
        let lines = self.translated.clone();
        let scale = self.scale;
        let width = (self.monitor.right - self.monitor.left) as f32 - 20. * scale;
        let pixel_scale = (scan.w as f32 / width.max(1.)).max(1.);
        let min = if self.target == Some(true) { 16. } else { 17. } * scale * pixel_scale;
        let token = self.token;
        let hwnd = w as usize;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = mpsc::channel();
        self.building = Some(Prepared { stop, rx });
        if std::thread::Builder::new()
            .name("mori-translated-page".into())
            .spawn(move || {
                let _apt = link::gallery::Apartment::new();
                if flag.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                let result = scan.page(&lines, min, width * pixel_scale);
                if !flag.load(std::sync::atomic::Ordering::Acquire) && tx.send(result).is_ok() {
                    PostMessageW(hwnd as HWND, BUILD, token, 0);
                }
            })
            .is_err()
        {
            self.complete(w, None);
        } else {
            InvalidateRect(w, null(), 0);
        }
    }
    unsafe fn complete(&mut self, w: HWND, result: Option<Rendered>) {
        self.building.take();
        self.stop_watch(w);
        self.busy = false;
        self.remember_crop();
        self.output = result;
        if self.output.is_none() {
            if self.page == Page::Image {
                self.page = Page::Pairs;
            }
            self.feedback = "译文较长，已保留完整对照";
        }
        self.image = None;
        self.place(w);
        self.restore_crop();
    }
    fn translation(&self) -> String {
        self.translated
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Host {
    pub(super) unsafe fn open_review(
        &self,
        img: Image,
        direct: bool,
        picker: HWND,
        hash: Option<String>,
    ) {
        if self.locked.get() || self.screen.review.get() != null_mut() {
            return;
        }
        let focus = POINT {
            x: img.at.x + img.size.w / 2,
            y: img.at.y + img.size.h / 2,
        };
        let monitor = MonitorFromPoint(focus, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let (mut dpi, mut dy) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let (device, dark) = {
            let app = self.app.borrow();
            (app.book.current.clone(), app.dark())
        };
        let review = Review::new(
            picker,
            device,
            hash,
            img.into(),
            direct,
            dark,
            self.selection.take_service(),
            info.rcWork,
            dpi.max(96) as f32 / 96.,
        );
        capture_dialog(picker, true);
        if let Some(w) = open(self.hwnd, Surface::Read(Box::new(review)), Point::default()) {
            self.screen.review.set(w);
        } else {
            capture_dialog(picker, false);
            self.capture_problem(picker, "无法显示识别结果，请重试。");
        }
    }
    pub(super) unsafe fn review_command(&self, w: HWND, id: usize) {
        let Some((picker, source, device)) = VIEWS.with_borrow(|views| {
            let Surface::Read(q) = views.get(&w)? else {
                return None;
            };
            Some((
                q.picker,
                if id == PART {
                    q.selection_only()
                } else if matches!(id, COPY | TRANSLATE | FAVORITE | TODO) {
                    q.selected()
                } else {
                    String::new()
                },
                q.device.clone(),
            ))
        }) else {
            return;
        };
        let feedback = |note| {
            VIEWS.with_borrow_mut(|views| {
                if let Some(Surface::Read(r)) = views.get_mut(&w) {
                    r.status(w, note);
                }
            })
        };
        let app = self.app.borrow();
        let current = !app.switching && app.book.current == device;
        drop(app);
        if id != BACK && !current {
            return;
        }
        match id {
            INDEX => {
                VIEWS.with_borrow_mut(|v| {
                    if let Some(Surface::Read(q)) = v.get_mut(&w) {
                        if let Some(hash) = q.hash.take() {
                            self.app
                                .borrow_mut()
                                .shot(history::Op::Index(hash, q.original.clone()));
                        }
                    }
                });
                return;
            }
            TODO => {
                if source.trim().is_empty() || source.encode_utf16().count() > 8000 {
                    feedback("请选取不超过 8000 字的段落。");
                    return;
                }
                self.show_quick_todo(w, source, None);
                return;
            }
            FAVORITE => {
                if source.trim().is_empty() {
                    return;
                }
                VIEWS.with_borrow_mut(|v| {
                    if let Some(Surface::Read(q)) = v.get_mut(&w) {
                        if q.saving {
                            return;
                        }
                        let value = source.trim().to_owned();
                        q.saving =
                            self.app
                                .borrow()
                                .worker
                                .send(Command::Library(library::Request {
                                    token: q.save_ticket,
                                    page: PageTarget::Favorites,
                                    op: library::Op::Save(None, value.into(), false),
                                }));
                        q.status(
                            w,
                            if q.saving {
                                "正在收藏…"
                            } else {
                                "收藏失败，请重试。"
                            },
                        );
                    }
                });
                return;
            }
            TRANSLATE => {
                if source.trim().is_empty() {
                    return;
                }
                if source.encode_utf16().count() > 5000 {
                    feedback("请选取不超过 5000 字的段落。");
                    return;
                }
                self.selection.translate(self.hwnd, source, "auto");
                return;
            }
            PIN => {
                let page = VIEWS.with_borrow_mut(|v| {
                    let Surface::Read(q) = v.get_mut(&w)? else {
                        return None;
                    };
                    if !q.ready() {
                        return None;
                    }
                    let image = &q.output.as_ref()?.image;
                    Some(Image {
                        size: image.size,
                        at: image.at,
                        bits: image.bits.clone(),
                    })
                });
                let Some(img) = page else {
                    return;
                };
                let at = img.at;
                if img
                    .png()
                    .and_then(|png| pin::Pinned::make(png))
                    .and_then(|p| open(self.hwnd, Surface::Pin(p), at))
                    .is_none()
                {
                    feedback("贴图失败，请重试。");
                    return;
                }
            }
            PART => {
                if source.is_empty() {
                    return;
                }
                if !clip::copy(self.hwnd, &source) {
                    feedback("剪贴板暂不可用，请重试。");
                    return;
                }
                VIEWS.with_borrow_mut(|views| {
                    if let Some(Surface::Read(q)) = views.get_mut(&w) {
                        q.copied_selection = SetTimer(w, PART_FEEDBACK, 1450, None) != 0;
                        InvalidateRect(w, null(), 0);
                    }
                });
                return;
            }
            COPY => {
                if source.trim().is_empty() {
                    return;
                }
                if !clip::copy(self.hwnd, &source) {
                    feedback("剪贴板暂不可用，请重试。");
                    return;
                }
            }
            BACK => {}
            _ => return,
        }
        if self.screen.review.get() != w {
            return;
        }
        self.screen.review.set(null_mut());
        let owned = GetForegroundWindow() == w;
        DestroyWindow(w);
        if !picker.is_null() && self.screen.picker.get() == picker {
            if id == BACK {
                capture_dialog(picker, false);
                if owned {
                    SetForegroundWindow(picker);
                }
            } else {
                self.screen.finish_picker(picker);
            }
        }
    }
    pub(in super::super) fn favorite_receipt(&self, token: u64, ok: bool) {
        let w = self.screen.review.get();
        if !w.is_null() {
            VIEWS.with_borrow_mut(|views| {
                if let Some(Surface::Read(r)) = views.get_mut(&w) {
                    if token == r.save_ticket && r.saving {
                        r.saving = false;
                        unsafe {
                            r.status(
                                w,
                                if ok {
                                    "已收入收藏夹"
                                } else {
                                    "未能收藏，请重试。"
                                },
                            );
                        }
                    }
                }
            });
        }
    }
}
