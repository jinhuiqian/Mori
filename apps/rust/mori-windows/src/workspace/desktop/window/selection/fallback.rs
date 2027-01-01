//! Only a translate click on an unsupported, verified text control can
//! enter this path. A late result cannot act on a different gesture.
use super::{source::Origin, *};
use clip::SelectionCopy;
use std::time::Duration;
const COPY_BUDGET: Duration = Duration::from_millis(2300);
const CHANGED: &str = "没有读到原来的选区，请重新划选。";

const UNREADABLE: &str = "未能确认选中文字，请重新划选或使用截图翻译。";
enum ResultSource {
    Copied(SelectionCopy),
    Pixels(visual::Patch, Option<u32>),
}
pub(super) struct Reading {
    started: Instant,
    target: Origin,
    band: visual::Band,
    // Never fall through to destructive Copy. If visual recognition fails,
    // ask again for explicit consent bound to the original sequence.
    confirm: Option<u32>,
}
pub(super) struct Task {
    owner: usize,
    started: Instant,
    live: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<ResultSource, &'static str>>,
    target: Origin,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        unsafe {
            KillTimer(self.owner as HWND, COPY_TIMER);
        }
    }
}
unsafe fn keys(terminal: bool) -> bool {
    if cfg!(test) {
        return false;
    }
    let button = if terminal { VK_INSERT } else { VK_C };
    let batch = [
        (VK_CONTROL, 0),
        (button, 0),
        (button, KEYEVENTF_KEYUP),
        (VK_CONTROL, KEYEVENTF_KEYUP),
    ]
    .map(|(key, mut flags)| {
        if key == VK_INSERT {
            flags |= KEYEVENTF_EXTENDEDKEY
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    dwFlags: flags,
                    ..zeroed()
                },
            },
        }
    });
    SendInput(
        batch.len() as u32,
        batch.as_ptr(),
        size_of::<INPUT>() as i32,
    ) as usize
        == batch.len()
}
unsafe fn capture(
    owner: usize,
    target: &Origin,
    confirm: Option<u32>,
    live: &AtomicBool,
) -> Result<ResultSource, &'static str> {
    if cfg!(test) {
        return Err(CHANGED);
    }
    let start = Instant::now();
    let current =
        || live.load(Ordering::Acquire) && start.elapsed() < COPY_BUDGET && target.current();
    if !current() {
        return Err(CHANGED);
    }
    let _com = link::gallery::Apartment::new();
    // Some providers finish loading between mouse-up and the click.
    let resolve = || {
        source::selected(
            target.root,
            target.pid,
            target.pid,
            target.point,
            target.end,
            target.beam,
            Some(target),
        )
    };
    let verify = |captured| match captured {
        Some(Captured::Text(s)) => Ok(Some(ResultSource::Copied(SelectionCopy::Text(s)))),
        Some(Captured::TooLong) => Err(TOO_LONG),
        Some(Captured::NeedCopy(origin)) if &origin == target => Ok(None),
        _ => Err(CHANGED),
    };
    let selected = verify(resolve())?;
    if !current() {
        return Err(CHANGED);
    }
    if let Some(result) = selected {
        return Ok(result);
    }
    let mut permission = None;
    if target.can_copy {
        let result = clip::with_copy(owner as HWND, target.pid, confirm, current, || {
            current()
                && [
                    VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON,
                ]
                .iter()
                .all(|&k| GetAsyncKeyState(k as i32) >= 0)
                && target
                    .direct_copy()
                    .unwrap_or_else(|| keys(target.terminal))
        });
        match result {
            Ok(SelectionCopy::Confirm(seq)) if confirm.is_none() => permission = Some(seq),
            Ok(copy) => return Ok(ResultSource::Copied(copy)),
            Err(e) if !clip::can_read_region(e) || target.region.is_none() || confirm.is_some() => {
                return Err(e)
            }
            Err(_) => {
                // The document can reflow or switch controls during a slow copy.
                if let Some(result) = verify(resolve())? {
                    return Ok(result);
                }
            }
        }
    }
    if !current() {
        return Err(CHANGED);
    }
    if let Some(patch) = target
        .region
        .and_then(|r| r.capture(target.root as HWND, current))
    {
        return Ok(ResultSource::Pixels(patch, permission));
    }
    permission
        .map(|seq| ResultSource::Copied(SelectionCopy::Confirm(seq)))
        .ok_or(UNREADABLE)
}
impl Selection {
    pub(super) fn issue(&self, w: HWND, why: &'static str) {
        self.show(
            w,
            Card {
                title: "划词翻译".into(),
                kind: mode::ISSUE,
                note: why.into(),
                ..Default::default()
            },
        )
    }
    pub(super) unsafe fn copy_after_click(&self, w: HWND, target: Origin, confirm: Option<u32>) {
        self.dismiss();
        let ticket = self.serial.get();
        let owner = w as usize;
        let check = target.clone();
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        let (tx, result) = mpsc::channel();
        if SetTimer(w, COPY_TIMER, COPY_BUDGET.as_millis() as u32 + 50, None) == 0 {
            self.issue(w, CHANGED);
            return;
        }
        bindings::watch_selection(Some((ticket, null_mut())));
        self.copy_job.replace(Some(Task {
            owner,
            started: Instant::now(),
            live,
            result,
            target,
        }));
        if std::thread::Builder::new()
            .name("mori-selected-text".into())
            .spawn(move || {
                let result = capture(owner, &check, confirm, &active);
                if active.load(Ordering::Acquire) && tx.send(result).is_ok() {
                    PostMessageW(owner as HWND, COPY_DONE, ticket as usize, 0);
                }
            })
            .is_err()
        {
            self.issue(w, CHANGED)
        }
    }
    unsafe fn start_ocr(
        &self,
        w: HWND,
        target: Origin,
        patch: visual::Patch,
        confirm: Option<u32>,
    ) {
        let reading = Reading {
            started: Instant::now(),
            target,
            band: patch.band,
            confirm,
        };
        let result = self.service.borrow_mut().scan(
            w as usize,
            patch.width,
            patch.height,
            patch.pixels,
            false,
        );
        if result.is_err() || !self.arm_timeout(w, 5000) {
            self.service.borrow_mut().shutdown();
            self.finish_ocr(w, reading, Update::Failure(UNREADABLE.into()));
            return;
        }
        self.scan.replace(Some(reading));
        // The pixels have already been captured and the copy watchdog
        // released. Reuse its one-shot timer, never cover the selection first.
        SetTimer(w, COPY_TIMER, 180, None);
    }
    pub(super) fn show_recognizing(&self, w: HWND) {
        self.card.replace(Card {
            title: "正在识别选中文字…".into(),
            kind: mode::ISSUE,
            pending: true,
            ..Default::default()
        });
        if !self.render(w, true) {
            let handle = self.popup.replace(0);
            if handle != 0 {
                native::mori_translation_dismiss_v1(handle, 1)
            }
            self.card.take();
        }
    }
    pub(super) fn recognized(&self, w: HWND, text: String) {
        let next = Card::translated(text, -1);
        if self.popup.get() != 0 && self.card.borrow().pending {
            bindings::watch_selection(None);
            self.card.replace(next);
            self.start(w);
            if !self.render(w, false) {
                self.dismiss();
            }
        } else {
            self.show(w, next)
        }
    }
    pub(super) unsafe fn finish_ocr(&self, w: HWND, reading: Reading, result: Update) {
        KillTimer(w, COPY_TIMER);
        if !reading.target.on_screen() {
            self.dismiss();
            return;
        }
        let text = match result {
            Update::Scan { regions, .. } => reading.band.read(regions),
            _ => None,
        };
        if let Some(value) = text {
            // Re-enter the normal local dictionary/model path. No OCR text
            // is sent to an online provider without a new explicit choice.
            self.recognized(w, value);
        } else if let Some(seq) = reading.confirm {
            self.dismiss();
            self.show_badge(w, Captured::Confirm(reading.target, seq));
        } else {
            self.issue(w, UNREADABLE);
        }
    }
    pub(super) unsafe fn expire_copy(&self, w: HWND) {
        let Some(job) = self.copy_job.take() else {
            KillTimer(w, COPY_TIMER);
            let due = self
                .scan
                .borrow()
                .as_ref()
                .map(|r| (r.started, r.target.on_screen()));
            if let Some((started, true)) = due {
                let remaining = Duration::from_millis(180).saturating_sub(started.elapsed());
                if !remaining.is_zero() {
                    SetTimer(w, COPY_TIMER, remaining.as_millis().max(1) as u32, None);
                } else if self.popup.get() == 0 {
                    self.show_recognizing(w)
                }
            }
            return;
        };
        // A queued timer message can predate the current gesture.
        if job.started.elapsed() < COPY_BUDGET {
            self.copy_job.replace(Some(job));
            return;
        }
        let show = job.target.on_screen();
        drop(job);
        if show {
            self.issue(w, "取词超时，请重新划选。");
        } else {
            self.dismiss();
        }
    }
}
impl Host {
    pub(super) unsafe fn finish_copy(&self) {
        let s = &self.selection;
        let Some(job) = s.copy_job.take() else { return };
        let target = job.target.clone();
        let result = job.result.try_recv().unwrap_or(Err(CHANGED));
        drop(job);
        if !self.bindings.active.get().is_some_and(|b| b.selection)
            || !target.on_screen()
            || !self.launcher.current().is_null()
        {
            s.dismiss();
            return;
        }
        match result {
            Ok(ResultSource::Pixels(patch, confirm)) => {
                s.start_ocr(self.hwnd, target, patch, confirm)
            }
            Ok(ResultSource::Copied(SelectionCopy::Text(value))) => {
                s.show(self.hwnd, Card::translated(value, -1))
            }
            Ok(ResultSource::Copied(SelectionCopy::Confirm(seq))) => {
                s.show_badge(self.hwnd, Captured::Confirm(target, seq))
            }
            Err(reason) => s.issue(self.hwnd, reason),
        }
    }
}
