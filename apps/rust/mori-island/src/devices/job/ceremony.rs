//! DeviceInformationPairing.PairAsync is unsupported in an unpackaged
//! desktop process. Use Custom, with Windows still owning system consent.
//! https://learn.microsoft.com/windows/apps/desktop/modernize/winrt-api-desktop-app-support
use super::*;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;
use windows::{
    Devices::Enumeration::{
        DeviceInformationCustomPairing as Custom, DevicePairingKinds as Kind,
        DevicePairingRequestedEventArgs as Request, DevicePairingResult,
    },
    Foundation::{AsyncOperationCompletedHandler, AsyncStatus, Deferral, EventRegistrationToken, TypedEventHandler},
};

pub(super) struct Prompt {
    text: Vec<u16>,
    verify: Option<(u64, Sender<Event>)>,
}
static NEXT_PROMPT: AtomicU64 = AtomicU64::new(1);

struct Subscription<'a>(&'a Custom, EventRegistrationToken);
impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        let _ = self.0.RemovePairingRequested(self.1);
    }
}

// A deferral is completed even on timeout, cancellation or a late callback.
// Only the job thread calls Accept on a comparison request.
struct Challenge(Request, Deferral);
impl Drop for Challenge {
    fn drop(&mut self) {
        let _ = self.1.Complete();
    }
}
enum Event {
    Challenge(Challenge),
    Answer(bool),
    Finished(AsyncStatus),
}

fn supported() -> Kind {
    Kind::ConfirmOnly | Kind::DisplayPin | Kind::ConfirmPinMatch
}
fn question(kind: Kind, digits: &[u16]) -> Option<Vec<u16>> {
    if !(1..=16).contains(&digits.len()) || !digits.iter().all(|c| (48..=57).contains(c)) {
        return None;
    }
    let prefix = match kind {
        Kind::ConfirmPinMatch => "核对配对码  ",
        Kind::DisplayPin => "请在设备上输入  ",
        _ => return None,
    };
    Some(prefix.encode_utf16().chain(digits.iter().copied()).collect())
}

impl Job {
    pub(in crate::devices) fn prompt(&self) -> Option<(Vec<u16>, Option<u64>)> {
        let state = self.prompt.lock().ok()?;
        let prompt = state.as_ref()?;
        Some((prompt.text.clone(), prompt.verify.as_ref().map(|(token, _)| *token)))
    }
    pub(in crate::devices) fn answer(&self, token: u64, matches: bool) {
        let Ok(mut state) = self.prompt.lock() else { return };
        if state.as_ref().and_then(|p| p.verify.as_ref()).is_some_and(|v| v.0 == token) {
            if let Some((_, tx)) = state.take().and_then(|p| p.verify) {
                let _ = tx.send(Event::Answer(matches));
            }
        }
    }

    pub(super) fn pair_on_desktop(self: &Arc<Self>, pairing: &Custom) -> Result<i32> {
        let (tx, rx) = mpsc::channel();
        let submit = tx.clone();
        let weak = Arc::downgrade(self);
        let token = pairing.PairingRequested(&TypedEventHandler::<Custom, Request>::new(
            move |_, request| {
                let (Some(job), Some(args)) = (weak.upgrade(), request.as_ref()) else {
                    return Ok(());
                };
                if job.cancelled() || args.DeviceInformation()?.Id()?.as_wide() != job.device.id {
                    return Ok(());
                }
                match args.PairingKind()? {
                    // Windows presents the system consent UI. Never guess or
                    // auto-confirm a PIN comparison on the user's behalf.
                    Kind::ConfirmOnly => args.Accept()?,
                    Kind::DisplayPin | Kind::ConfirmPinMatch => {
                        let event = Challenge(args.clone(), args.GetDeferral()?);
                        let _ = submit.send(Event::Challenge(event));
                    }
                    _ => {}
                }
                Ok(())
            },
        ))?;
        let _subscription = Subscription(pairing, token);
        let op = pairing.PairAsync(supported())?;
        let result = (|| {
            let complete = tx.clone();
            op.SetCompleted(&AsyncOperationCompletedHandler::<DevicePairingResult>::new(
                move |_, status| {
                    let _ = complete.send(Event::Finished(status));
                    Ok(())
                },
            ))?;
            let mut pending: Option<Challenge> = None;
            loop {
                let remaining = self.deadline.saturating_sub(ticks());
                if remaining == 0 || self.cancelled() {
                    return Ok(TIMEOUT);
                }
                match rx.recv_timeout(Duration::from_millis(remaining)) {
                    Ok(Event::Finished(AsyncStatus::Canceled)) => return Ok(CANCELLED),
                    Ok(Event::Finished(_)) => return Ok(pair_outcome(op.GetResults()?.Status()?)),
                    Ok(Event::Challenge(event)) => {
                        let kind = event.0.PairingKind()?;
                        let Some(text) = question(kind, event.0.Pin()?.as_wide()) else {
                            return Ok(UNSUPPORTED);
                        };
                        if pending.is_some() || self.cancelled() {
                            return Ok(CANCELLED);
                        }
                        let verify = (kind == Kind::ConfirmPinMatch)
                            .then(|| (NEXT_PROMPT.fetch_add(1, Ordering::Relaxed), tx.clone()));
                        *self.prompt.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(Prompt { text, verify });
                        if kind == Kind::DisplayPin {
                            event.0.Accept()?;
                        } else {
                            pending = Some(event);
                        }
                    }
                    Ok(Event::Answer(ok)) => {
                        let Some(event) = pending.take() else { continue };
                        if !ok || self.cancelled() {
                            return Ok(CANCELLED);
                        }
                        event.0.Accept()?;
                    }
                    Err(_) => return Ok(TIMEOUT),
                }
            }
        })();
        drop(_subscription);
        self.prompt.lock().unwrap_or_else(|e| e.into_inner()).take();
        if !matches!(result, Ok(SUCCESS)) {
            let _ = op.Cancel();
        }
        result
    }
}

#[test]
fn desktop_pairing_requires_explicit_pin_match() {
    assert!(supported().contains(Kind::ConfirmOnly));
    assert!(supported().contains(Kind::ConfirmPinMatch));
    assert!(!supported().contains(Kind::ProvidePin));
    let pin = "002145".encode_utf16().collect::<Vec<_>>();
    let note = question(Kind::ConfirmPinMatch, &pin).unwrap();
    assert!(note.ends_with(&pin));
    assert!(question(Kind::DisplayPin, &[]).is_none());
    assert!(question(Kind::ConfirmPinMatch, &[10, 49]).is_none());
    assert!(question(Kind::ConfirmOnly, &pin).is_none());
}
