use super::*;
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(in super::super) struct Ribbon {
    hub: Weak<files::Hub>,
    pub animation: ui::Activity,
    progress: Option<Progress>,
    pub current: ui::TransferState,
    pub details: Option<ui::TransferDetails>,
    expires: Option<Instant>,
    pub refresh: bool,
    status: u32,
    batch: u64,
    attempt: u128,
}

// A visual sample never feeds transport state, hit identities or retry logic.
struct Progress {
    start: u64,
    from: f32,
    to: i32,
}
impl Ribbon {
    pub(super) fn moving(&self) -> bool {
        self.animation.moving() || self.progress.is_some()
    }
    fn advance(&mut self, now: u64, motion: bool) -> bool {
        let old = self.animation.current();
        let target = self.current;
        let same = old.ticket() == target.ticket()
            && old.phase() == target.phase()
            && old.incoming() == target.incoming()
            && old.batch() == target.batch();
        if !motion
            || !same
            || !matches!(target.phase(), ui::Phase::Sending | ui::Phase::Receiving)
            || target.percent() < old.percent()
            || target.percent() == 100
        {
            self.progress = None;
        } else if old.percent() < target.percent()
            && self
                .progress
                .as_ref()
                .is_none_or(|v| v.to != target.percent())
        {
            self.progress = Some(Progress {
                start: now,
                from: old.percent() as f32,
                to: target.percent(),
            });
        }
        let mut shown = target;
        if let Some(p) = &self.progress {
            let t = (now.saturating_sub(p.start) as f32 / 128.).min(1.);
            let amount = p.from + (p.to as f32 - p.from) * (1. - (1. - t).powi(3));
            let value = (amount.round() as i32).clamp(old.percent(), target.percent());
            if value == target.percent() || t >= 1. {
                self.progress = None;
            } else {
                let (index, count) = target.batch();
                shown = ui::TransferState::display(
                    target.phase(),
                    target.incoming(),
                    value,
                    target.ticket(),
                    index,
                    count,
                );
            }
        }
        if let Some(d) = self
            .details
            .as_mut()
            .filter(|d| d.state.ticket() == shown.ticket() && d.state.phase() == shown.phase())
        {
            d.state = shown;
        }
        let before = self.animation.amount();
        self.animation.tick(shown, motion, now);
        old != self.animation.current()
            || before != self.animation.amount()
            || self.animation.moving()
    }
}
#[test]
fn displayed_transfer_never_reuses_another_files_progress() {
    let mut ribbon = Ribbon::default();
    let state =
        |ticket, pct| ui::TransferState::display(ui::Phase::Sending, false, pct, ticket, 0, 0);
    ribbon.current = state(3, 12);
    ribbon.advance(0, false);
    ribbon.current = state(3, 64);
    ribbon.advance(1, true);
    ribbon.advance(38, true);
    assert!((13..64).contains(&ribbon.animation.current().percent()));
    assert_eq!(ribbon.current.percent(), 64);
    ribbon.current = state(4, 2);
    ribbon.advance(45, true);
    assert_eq!(ribbon.animation.current().percent(), 2);
    ribbon.current = state(4, 70);
    ribbon.advance(52, true);
    ribbon.advance(56, false);
    assert!(!ribbon.moving());
    assert_eq!(ribbon.animation.current().percent(), 70);
}
impl Island {
    pub(in super::super) fn reset_transfer(&mut self) {
        self.transfer = Default::default();
        if self.animation.panel == Panel::Transfer {
            self.animation = Default::default();
            self.popup = None;
            self.press = None;
        }
        self.dirty = true;
    }
    pub(super) fn transfer_sample(&mut self, app: &App, now: u64, motion: bool) {
        let Some(hub) = app
            .transfers
            .as_ref()
            .filter(|_| !app.switching && app.loaded && app.book.current != "local")
        else {
            if self.transfer.hub.strong_count() > 0 || self.transfer.animation.amount() > 0. {
                self.reset_transfer();
            }
            return;
        };
        if self.transfer.hub.as_ptr() != Arc::as_ptr(hub) {
            self.reset_transfer();
            self.transfer.hub = Arc::downgrade(hub);
            self.transfer.refresh = true;
        }
        let t = &mut self.transfer;
        let expanded = self.animation.panel == Panel::Transfer;
        if !expanded {
            t.details = None;
        }
        let expired = t.expires.is_some_and(|at| Instant::now() >= at);
        if t.status == 1 && !app.busy {
            t.status = if app.error.is_some() { 3 } else { 0 };
            t.refresh = true;
        }
        let reading = expanded && t.current.phase().readable();
        if t.refresh || (expired && !reading) || expanded && t.details.is_none() {
            let show = expanded.then(|| (app.book.label(), t.current.ticket()));
            if let Ok(sample) = hub.activity(show) {
                t.refresh = false;
                let next = sample.as_ref().map_or_else(Default::default, |v| v.state);
                let switched = next.ticket() != t.current.ticket();
                let phase = next.phase() != t.current.phase();
                let batch = sample.as_ref().map_or(0, |s| s.batch);
                let attempt = sample.as_ref().map_or(0, |s| s.attempt);
                let related =
                    batch != 0 && t.batch == batch || attempt != 0 && t.attempt == attempt;
                t.attempt = attempt;
                t.batch = batch;
                t.expires = sample.as_ref().and_then(|s| s.expires);
                if switched || phase {
                    t.status = 0;
                    if expanded
                        && (switched || next.phase().readable() || t.current.phase().readable())
                    {
                        // The next member or a resumed file can retain the card,
                        // never an earlier press or keyboard activation.
                        if switched && !related {
                            self.animation = Default::default();
                            self.popup = None;
                        }
                        self.hot = Hit::None;
                        if let Some(p) = &self.popup {
                            p.focused.set(Hit::None);
                        }
                        self.press = None;
                    }
                }
                t.details = sample
                    .and_then(|s| s.details)
                    .filter(|_| !switched || related);
                if let Some(detail) = &mut t.details {
                    detail.status = t.status;
                    detail.retry &= app.has_file_recipient();
                }
                if phase
                    && !switched
                    && motion
                    && matches!(next.phase(), ui::Phase::Received | ui::Phase::Sent)
                    && self.recording.is_none()
                    && self.notice.is_empty()
                {
                    if let Some(view) = &mut self.view {
                        view.react(ui::Reaction::Transferred, now);
                    }
                }
                self.dirty |= next != t.current || expanded;
                t.current = next;
            }
        }
        self.dirty |= t.advance(now, motion);
    }
    pub(super) fn transfer_hit(&self, p: POINT) -> Hit {
        let Some(t) = self.transfer.details.as_ref() else {
            return Hit::None;
        };
        let (x, y, width) = self.audio_point(p);
        t.hit(x, y, width)
    }
}
impl Host {
    pub(super) unsafe fn transfer_action(&self, hit: Hit) {
        let ticket = match hit {
            Hit::FileRecords(t) | Hit::PreviewFile(t) | Hit::CancelFile(t) | Hit::RetryFile(t) => t,
            _ => return,
        };
        let mut state = self.island.borrow_mut();
        let mut app = self.app.borrow_mut();
        let t = &mut state.transfer;
        if self.locked.get()
            || app.switching
            || !app.loaded
            || !t.animation.interactive()
            || t.current.ticket() != ticket
            || !app
                .transfers
                .as_ref()
                .is_some_and(|hub| t.hub.as_ptr() == Arc::as_ptr(hub))
        {
            return;
        }
        if matches!(hit, Hit::CancelFile(_) | Hit::RetryFile(_)) {
            let retry = matches!(hit, Hit::RetryFile(_));
            if !t.details.as_ref().is_some_and(|d| {
                if retry {
                    d.retry && app.has_file_recipient()
                } else {
                    d.cancel
                }
            }) || t.status == 1
            {
                return;
            }
            t.status = if app.busy {
                2
            } else {
                let op = if retry {
                    files::Edit::RetryShown(ticket)
                } else {
                    files::Edit::CancelShown(ticket)
                };
                app.request(Command::Transfer(op));
                if app.busy {
                    1
                } else {
                    3
                }
            };
            t.refresh = true;
            state.dirty = true;
            return;
        }
        let preview = matches!(hit, Hit::PreviewFile(_));
        if preview && !t.details.as_ref().is_some_and(|d| d.preview) {
            return;
        }
        let Some(destination) = app
            .transfers
            .as_ref()
            .and_then(|hub| hub.activity_target(ticket, preview))
        else {
            t.status = 4;
            t.refresh = true;
            state.dirty = true;
            return;
        };
        state.animation.dismiss(millis());
        drop(app);
        drop(state);
        self.visit_workspace(Page::Files, Some(quick::Arrival::Transfer(destination)));
    }
}
