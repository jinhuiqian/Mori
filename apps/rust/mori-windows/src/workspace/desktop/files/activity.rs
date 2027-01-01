//! Taskbar projection of a single device's transfer journal. Only the
//! expanded panel may resolve a ticket to a file name or cancel a job.
use super::*;
use mori_island::desktop::{Phase, TransferDetails, TransferState};
use std::{
    sync::atomic::{AtomicI64, AtomicU64},
    time::Instant,
};

const GONE: &str = "传输任务已变化。";
pub(super) fn batch_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
fn ticket() -> i64 {
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Default)]
struct Group {
    bytes: u64,
    done: u64,
    position: i32,
    count: i32,
}
#[derive(Clone, Default)]
pub(super) struct Tracker {
    slot: usize,
    ticket: i64,
    wire: String,
    phase: Phase,
    group: Group,
    expires: Option<Instant>,
    issue: Option<String>,
}
impl Tracker {
    // An open result can still be read after the collapsed badge has
    // expired. A paused receive can also be cancelled from that same card.
    pub(super) fn slot(&self, ticket: i64) -> Result<usize> {
        if ticket <= 0 || ticket != self.ticket {
            return Err(GONE);
        }
        if matches!(self.phase, Phase::Paused | Phase::Attention)
            || self.expires.is_none_or(|at| at > Instant::now())
        {
            Ok(self.slot)
        } else {
            Err(GONE)
        }
    }
    fn read_slot(&self, held: Option<i64>) -> Result<usize> {
        if self.ticket > 0
            && (self.phase.readable() && held == Some(self.ticket)
                || self.expires.is_none_or(|at| at > Instant::now()))
        {
            Ok(self.slot)
        } else {
            Err(GONE)
        }
    }
    // Recompute indices only on journal transactions, off the UI thread.
    // Updating byte counters during a download does not scan file history.
    pub(super) fn refresh(&mut self, jobs: &mut [Job]) {
        let now = Instant::now();
        let mut live: Option<(u8, usize, Phase)> = None;
        let mut receipt = None;
        let mut previous = None;
        let mut issue = None;
        for (i, j) in jobs.iter_mut().enumerate() {
            let prior = j.observed.replace(j.state);
            let changed = prior != Some(j.state);
            if !changed && j.wire == self.wire && self.expires.is_some_and(|at| now < at) {
                previous = Some((i, self.phase));
            }
            let choice = match j.state {
                State::Sending => Some((0, i, Phase::Sending)),
                State::Incoming => Some((1, i, Phase::Receiving)),
                State::Waiting => Some((2, i, Phase::Confirm)),
                State::Preparing => Some((3, i, Phase::Preparing)),
                State::Queued if changed => {
                    receipt.get_or_insert((i, Phase::Queued));
                    None
                }
                State::Delivered | State::Received if changed && prior.is_some() => {
                    receipt = Some((
                        i,
                        if j.inbound {
                            Phase::Received
                        } else {
                            Phase::Sent
                        },
                    ));
                    None
                }
                State::Failed | State::Interrupted => {
                    if changed || self.issue.as_ref() == Some(&j.wire) {
                        issue.get_or_insert(i);
                    }
                    None
                }
                _ => None,
            };
            if let Some(hit) = choice {
                if live.is_none_or(|v| v.0 > hit.0) {
                    live = Some(hit);
                }
            }
        }
        if let Some((i, Phase::Sent)) = receipt {
            let batch = jobs[i].batch;
            if batch != 0
                && jobs
                    .iter()
                    .any(|j| j.batch == batch && j.state != State::Delivered)
            {
                receipt = jobs
                    .iter()
                    .position(|j| j.batch == batch && j.state == State::Queued)
                    .map(|next| (next, Phase::Queued));
            }
        }
        let same_warning = previous.filter(|(_, p)| matches!(p, Phase::Attention | Phase::Paused));
        if live.is_some() {
            self.issue = issue
                .or_else(|| same_warning.map(|(i, _)| i))
                .map(|i| jobs[i].wire.clone());
        } else {
            self.issue = None;
        }
        let Some((slot, phase)) = live
            .map(|(_, i, p)| (i, p))
            .or(issue.map(|i| {
                (
                    i,
                    if jobs[i].state == State::Interrupted {
                        Phase::Paused
                    } else {
                        Phase::Attention
                    },
                )
            }))
            .or(same_warning)
            .or(receipt)
            .or(previous)
        else {
            *self = Self::default();
            return;
        };
        let row = &jobs[slot];
        if self.wire != row.wire
            || self.ticket == 0
            || self.expires.is_some_and(|at| at <= now)
            || self.phase == Phase::Paused && phase != Phase::Paused
        {
            self.ticket = ticket();
            self.wire.clone_from(&row.wire);
        }
        self.slot = slot;
        self.phase = phase;
        self.expires = if live.is_some() {
            None
        } else if previous == Some((slot, phase)) {
            self.expires
        } else {
            Some(
                now + Duration::from_millis(if matches!(phase, Phase::Attention | Phase::Paused) {
                    5000
                } else {
                    2400
                }),
            )
        };
        let mut g = Group::default();
        if row.batch != 0
            && matches!(
                phase,
                Phase::Sending | Phase::Preparing | Phase::Queued | Phase::Confirm
            )
        {
            for j in jobs.iter().filter(|r| {
                r.batch == row.batch && !matches!(r.state, State::Cancelled | State::Failed)
            }) {
                g.bytes += j.size.max(1);
                g.count += 1;
                if matches!(j.state, State::Delivered | State::Waiting) {
                    g.done += j.size.max(1)
                }
                if j.state == State::Delivered {
                    g.position += 1
                }
            }
            g.position = (g.position + 1).min(g.count);
        }
        self.group = g;
    }
    fn signal(&self, row: &Job) -> TransferState {
        let mut phase = self.phase;
        if phase == Phase::Receiving && row.done.get() >= row.size {
            phase = Phase::Saving;
        }
        let batch = self.group.count > 1;
        let progress = if batch {
            let extra = if phase == Phase::Sending {
                row.done.get().min(row.size)
            } else {
                0
            };
            (self.group.done + extra) * 100 / self.group.bytes.max(1)
        } else if matches!(
            phase,
            Phase::Sent | Phase::Received | Phase::Confirm | Phase::Saving
        ) {
            100
        } else {
            row.done.get().min(row.size) * 100 / row.size.max(1)
        };
        let progress = progress.min(if matches!(phase, Phase::Sending | Phase::Receiving) {
            99
        } else {
            100
        }) as i32;
        let (index, count) = if batch {
            (self.group.position, self.group.count)
        } else {
            (0, 0)
        };
        TransferState::display(phase, row.inbound, progress, self.ticket, index, count)
    }
}
impl Job {
    fn retry_on_card(&self) -> bool {
        self.can_retry() && !matches!(self.failure, Some(Failure::Source | Failure::TooLarge))
    }
    fn receipt_preview(&self) -> bool {
        self.inbound
            && self.state == State::Received
            && self.available()
            && documents::previewable(self.filename())
    }
    pub(super) fn cancellable(&self) -> bool {
        matches!(
            self.state,
            State::Preparing | State::Queued | State::Sending | State::Waiting
        ) || self.state == State::Incoming && self.done.get() < self.size
    }
}

// Validate the visible ticket once, at the click. A task edit can defer the
// visit. In that case follow the same journal row, even if a different file
// now owns the strip. Keep no local path or old journal alive.
pub struct Destination {
    owner: Recipient,
    pub(in super::super) inbound: bool,
    pub(in super::super) key: u128,
    pub(in super::super) preview: bool,
    attempt: u128,
}
impl Destination {
    pub(super) fn resolve(&self, hub: &Arc<Hub>) -> Option<Job> {
        if hub.retired.load(Ordering::Acquire)
            || self.owner.0.as_ptr() != Arc::as_ptr(hub)
            || self.owner.1 != hub.recipient_epoch.load(Ordering::Acquire)
        {
            return None;
        }
        let id = format!("{:032x}", self.key);
        hub.snapshot()
            .ok()?
            .jobs
            .iter()
            .find(|row| {
                row.id == id
                    && row.inbound == self.inbound
                    && row.attempt() == self.attempt
                    && (!self.preview || row.receipt_preview())
            })
            .cloned()
    }
}

pub(in super::super) struct Summary {
    pub state: TransferState,
    pub attempt: u128,
    pub batch: u64,
    pub expires: Option<Instant>,
    pub details: Option<TransferDetails>,
}
impl Hub {
    pub(in super::super) fn activity(
        &self,
        expanded: Option<(&str, i64)>,
    ) -> std::result::Result<Option<Summary>, ()> {
        if self.retired.load(Ordering::Acquire) {
            return Ok(None);
        }
        let journal = self.snapshot().map_err(|_| ())?;
        let tracker = &journal.indicator;
        let Ok(index) = tracker.read_slot(expanded.map(|(_, ticket)| ticket)) else {
            return Ok(None);
        };
        let row = &journal.jobs[index];
        let state = tracker.signal(row);
        let details = expanded.map(|(phone, _)| TransferDetails {
            state,
            phone: phone.encode_utf16().collect(),
            filename: row.filename().encode_utf16().collect(),
            size: if row.state == State::Interrupted {
                "连接恢复后自动续传".encode_utf16().collect()
            } else if row.state == State::Failed && row.failure.is_some() {
                row.visible_status(true, true).encode_utf16().collect()
            } else if row.size == 0 {
                vec![]
            } else {
                view::size(row.size).encode_utf16().collect()
            },
            cancel: row.cancellable() || row.state == State::Interrupted,
            retry: row.retry_on_card(),
            preview: row.receipt_preview(),
            status: 0,
        });
        Ok(Some(Summary {
            state,
            batch: row.batch,
            attempt: row.attempt(),
            expires: tracker.expires,
            details,
        }))
    }
    pub(in super::super) fn activity_target(
        self: &Arc<Self>,
        ticket: i64,
        preview: bool,
    ) -> Option<Destination> {
        if self.retired.load(Ordering::Acquire) {
            return None;
        }
        let journal = self.snapshot().ok()?;
        let tracker = &journal.indicator;
        if ticket != tracker.ticket {
            return None;
        }
        let j = journal.jobs.get(tracker.read_slot(Some(ticket)).ok()?)?;
        if preview && !j.receipt_preview() {
            return None;
        }
        Some(Destination {
            owner: self.recipient(),
            inbound: j.inbound,
            key: u128::from_str_radix(&j.id, 16).ok()?,
            preview,
            attempt: j.attempt(),
        })
    }
    pub(super) fn retry_shown(&self, ticket: i64) -> Result<()> {
        // Accept exactly the failed attempt behind the visible card. No
        // fallback to "latest" and no resend of another member of its batch.
        self.commit_checked(Some(ticket), |rows, slot| {
            let job = rows
                .get_mut(slot.ok_or(GONE)?)
                .filter(|r| r.retry_on_card())
                .ok_or(GONE)?;
            let source = self.path(job);
            if !documents::regular(&source)
                || fs::metadata(&source).map_or(true, |m| m.len() != job.size)
            {
                return Err("发送副本不可用，请重新选择文件。");
            }
            job.requeue(batch_id())
        })
    }
    pub(super) fn cancel_shown(&self, ticket: i64) -> Result<()> {
        let discard = self.commit_checked(Some(ticket), |rows, slot| {
            // Validate and mutate under the same journal lock. A retry has
            // a new wire identity even if the visible row ID is unchanged.
            let j = rows
                .get_mut(slot.ok_or(GONE)?)
                .filter(|r| r.cancellable() || r.state == State::Interrupted)
                .ok_or(GONE)?;
            let discard = (j.inbound && j.state == State::Interrupted).then(|| j.id.clone());
            j.state = State::Cancelled;
            Ok(discard)
        })?;
        if let Some(id) = discard {
            let _ = fs::remove_file(self.part(&id));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removed_batch_members_cannot_strand_progress_below_completion() {
        let root = std::env::temp_dir().join(format!("mori-batch-stop-{}", draft::id().unwrap()));
        fs::create_dir_all(&root).unwrap();
        let hub = Hub::load(&root).unwrap();
        hub.seed_activity();
        hub.commit(|rows| {
            for j in rows.iter_mut() {
                j.batch = 55;
                j.state = State::Cancelled;
            }
            rows[0].state = State::Sending;
            rows[0].size = 300;
            rows[0].done.set(100);
            rows[1].state = State::Delivered;
            rows[1].size = 100;
            rows[2].state = State::Failed;
            Ok(())
        })
        .unwrap();
        let live = hub.activity(None).unwrap().unwrap().state;
        assert_eq!((live.batch(), live.percent()), ((2, 2), 50));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retry_touches_only_the_failed_attempt_shown_on_the_card() {
        let root = std::env::temp_dir().join(format!("mori-failed-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let hub = Hub::load(&root).unwrap();
        let file = root.join("报价.pdf");
        fs::write(&file, b"test").unwrap();
        hub.prepare(&file).unwrap();
        let job = hub.snapshot().unwrap().jobs[0].clone();
        hub.change(&job.id, |row| {
            row.state = State::Failed;
            row.failure = Some(Failure::Space);
            Ok(())
        })
        .unwrap();
        let detail = hub
            .activity(Some(("手机", 0)))
            .unwrap()
            .unwrap()
            .details
            .unwrap();
        let old = detail.state.ticket();
        assert!(detail.retry && !detail.cancel);
        assert!(hub.cancel_shown(old).is_err());
        hub.edit(Edit::RetryShown(old)).unwrap();
        let next = hub.snapshot().unwrap().jobs[0].clone();
        assert_eq!(next.state, State::Queued);
        assert_eq!(next.retry_of.as_deref(), Some(job.wire.as_str()));
        assert_ne!(next.wire, job.wire);
        assert!(hub.edit(Edit::RetryShown(old)).is_err());
        hub.change(&job.id, |row| {
            row.state = State::Failed;
            row.failure = Some(Failure::Source);
            Ok(())
        })
        .unwrap();
        let failed = hub
            .activity(Some(("手机", 0)))
            .unwrap()
            .unwrap()
            .details
            .unwrap();
        assert!(!failed.retry);
        assert!(hub.edit(Edit::RetryShown(failed.state.ticket())).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"test");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn paused_receipt_releases_the_strip_but_preserves_an_open_card() {
        let root = std::env::temp_dir().join(format!("mori-paused-{}", draft::id().unwrap()));
        fs::create_dir_all(&root).unwrap();
        let hub = Hub::load(&root).unwrap();
        hub.seed_activity();
        let key = hub
            .commit(|rows| {
                rows.truncate(1);
                let row = &mut rows[0];
                row.state = State::Interrupted;
                row.inbound = true;
                Ok(row.id.clone())
            })
            .unwrap();
        fs::write(hub.part(&key), b"partial").unwrap();
        let t = hub.activity(None).unwrap().unwrap().state;
        assert_eq!(t.phase(), Phase::Paused);
        {
            let mut guard = hub.data.lock().unwrap();
            Arc::make_mut(&mut guard).indicator.expires = Some(Instant::now());
        }
        assert!(hub.activity(None).unwrap().is_none());
        assert!(
            hub.activity(Some(("手机", t.ticket())))
                .unwrap()
                .unwrap()
                .details
                .unwrap()
                .cancel
        );
        hub.change(&key, |j| {
            j.state = State::Incoming;
            Ok(())
        })
        .unwrap();
        assert!(hub.cancel_shown(t.ticket()).is_err());
        assert!(hub.part(&key).exists());
        hub.change(&key, |j| {
            j.state = State::Interrupted;
            Ok(())
        })
        .unwrap();
        let next = hub.activity(None).unwrap().unwrap().state;
        hub.cancel_shown(next.ticket()).unwrap();
        assert!(!hub.part(&key).exists());
        assert!(hub.activity(None).unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn transfer_tickets_track_batch_bytes_and_reject_stale_cancel() {
        let root = std::env::temp_dir().join(format!("mori-activity-{}", draft::id().unwrap()));
        fs::create_dir_all(&root).unwrap();
        let hub = Hub::load(&root).unwrap();
        let paths = [root.join("a.txt"), root.join("b.txt")];
        fs::write(&paths[0], [1; 100]).unwrap();
        fs::write(&paths[1], [2; 300]).unwrap();
        let batch = batch_id();
        for path in &paths {
            hub.prepare_in(path, batch, hub.recipient_epoch.load(Ordering::Acquire))
                .unwrap();
        }
        let ids = hub
            .data
            .lock()
            .unwrap()
            .jobs
            .iter()
            .map(|j| j.id.clone())
            .collect::<Vec<_>>();
        let signal = || hub.activity(None).unwrap().unwrap().state;
        let change = |i: usize, state| {
            hub.change(&ids[i], |r| {
                r.state = state;
                Ok(())
            })
            .unwrap()
        };
        let queued = signal();
        assert_eq!(hub.activity(None).unwrap().unwrap().batch, batch);
        assert_eq!(queued.phase(), Phase::Queued);
        assert!(hub.activity(None).unwrap().unwrap().details.is_none());
        change(1, State::Sending);
        hub.progress(&ids[1], &ids[1], State::Sending, 80).unwrap();
        let first = signal();
        assert!(
            first.ticket() != queued.ticket() && first.percent() == 20 && first.batch() == (1, 2)
        );
        let detail = hub
            .activity(Some(("工作手机", first.ticket())))
            .unwrap()
            .unwrap()
            .details
            .unwrap();
        assert_eq!(String::from_utf16_lossy(&detail.filename), "a.txt");
        assert!(detail.cancel);
        change(1, State::Delivered);
        assert_eq!(signal().phase(), Phase::Queued);
        change(0, State::Sending);
        hub.progress(&ids[0], &ids[0], State::Sending, 140).unwrap();
        let next = signal();
        assert_eq!(hub.activity(None).unwrap().unwrap().batch, batch);
        assert_eq!((next.percent(), next.batch()), (60, (2, 2)));
        assert!(hub.cancel_shown(first.ticket()).is_err());
        assert_eq!(signal().ticket(), next.ticket());
        let watch = hub.watch(&ids[0], &ids[0], State::Sending, None).unwrap();
        hub.cancel_shown(next.ticket()).unwrap();
        assert!(!watch.live());
        assert!(hub.activity(None).unwrap().is_none());
        let old = hub.snapshot().unwrap().jobs[0].wire.clone();
        hub.retry(&ids[0], &old).unwrap();
        assert!(hub.cancel(&ids[0], &old).is_err());
        assert!(hub.retry(&ids[0], &old).is_err());
        assert_ne!(signal().ticket(), next.ticket());
        assert!(hub.cancel_shown(next.ticket()).is_err());
        change(0, State::Sending);
        assert!(hub.progress(&ids[0], &old, State::Sending, 200).is_err());
        assert!(!watch.live());
        let fresh = hub.snapshot().unwrap().jobs[0].wire.clone();
        hub.progress(&ids[0], &fresh, State::Sending, 1).unwrap();
        change(0, State::Delivered);
        assert!(hub.forget(&ids[0], &old).is_err());
        assert!(hub.retry(&ids[0], &old).is_err());
        assert_eq!(signal().phase(), Phase::Sent);
        assert!(hub.cancel_shown(signal().ticket()).is_err());
        let last = signal().ticket();
        assert!(hub.activity_target(last, true).is_none());
        assert!(hub.activity_target(first.ticket(), false).is_none());
        {
            let mut guard = hub.data.lock().unwrap();
            Arc::make_mut(&mut guard).indicator.expires = Some(Instant::now());
        }
        assert!(hub.activity(None).unwrap().is_none());
        assert!(hub
            .activity(Some(("工作手机", first.ticket())))
            .unwrap()
            .is_none());
        assert!(hub.activity(Some(("工作手机", last))).unwrap().is_some());
        assert!(hub.activity_target(last, false).is_some());
        assert!(hub.cancel_shown(last).is_err());
        assert!(Hub::load(&root).unwrap().activity(None).unwrap().is_none());
        assert_eq!(fs::read(&paths[1]).unwrap(), [2; 300]);
        fs::remove_dir_all(root).unwrap();
    }
}
