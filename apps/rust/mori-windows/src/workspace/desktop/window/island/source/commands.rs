//! Only the last position of one continuous slider gesture matters. Preserve
//! the order of discrete actions (mute, transport, source changes, closing).
use super::{mpsc, Arc, Command, Hit, Receiver, SyncSender, Track};
use std::{collections::VecDeque, sync::Mutex, time::Instant};

#[derive(Default)]
struct Pending {
    events: VecDeque<(Command, u64)>,
    serial: u64,
}

#[derive(Clone)]
pub(super) struct Commands {
    queue: Arc<Mutex<Pending>>,
    wake: SyncSender<()>,
}

impl Commands {
    pub(super) fn new() -> (Self, Receiver<()>) {
        let (wake, rx) = mpsc::sync_channel(1);
        (
            Self {
                queue: Default::default(),
                wake,
            },
            rx,
        )
    }

    pub(super) fn try_send(&self, event: Command) -> Result<u64, ()> {
        let mut pending = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(event, Command::Sleep) {
            pending.events.clear();
        } else if matches!(event, Command::Refresh | Command::Locate | Command::Metadata | Command::CoverReady)
            && pending.events.iter().any(|(e, _)| {
                matches!(
                    (e, event),
                    (Command::Refresh, Command::Refresh) | (Command::Locate, Command::Locate)
                    | (Command::Metadata, Command::Metadata) | (Command::CoverReady, Command::CoverReady)
                )
            })
        {
            // Coalesce shell notifications independently of media updates.
            return Ok(pending.serial);
        } else if let Command::Control(track, hit @ (Hit::Gain(_) | Hit::Seek), _) = event {
            if matches!(pending.events.back(),Some((Command::Control(t,last,_),_)) if *t==track && *last==hit)
            {
                pending.events.pop_back();
            }
        }
        if pending.events.len() >= 12 {
            return Err(());
        }
        pending.serial = pending.serial.wrapping_add(1);
        let seq = pending.serial;
        pending.events.push_back((event, seq));
        drop(pending);
        match self.wake.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => Ok(seq),
            Err(mpsc::TrySendError::Disconnected(())) => Err(()),
        }
    }
    pub(super) fn receive(
        &self,
        rx: &Receiver<()>,
        due: Instant,
        applied: &mut u64,
    ) -> Result<Command, mpsc::RecvTimeoutError> {
        loop {
            let event = self
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .events
                .pop_front();
            if let Some((command, seq)) = event {
                *applied = seq;
                return Ok(command);
            }
            rx.recv_timeout(due.saturating_duration_since(Instant::now()))?;
        }
    }
}

struct Gain {
    track: u64,
    id: u64,
    seq: u64,
    value: f32,
}

#[derive(Default)]
pub(super) struct Preview(Vec<Gain>);
impl Preview {
    pub(super) fn send(&mut self, commands: &Commands, track: u64, id: u64, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let value = value.clamp(0., 1.);
        let previous = self.0.iter_mut().find(|v| v.id == id && v.track == track);
        if previous.as_ref().is_some_and(|v| v.value == value) {
            return true;
        }
        let Ok(seq) = commands.try_send(Command::Control(track, Hit::Gain(id), value)) else {
            return false;
        };
        let gain = Gain {
            track,
            id,
            seq,
            value,
        };
        if let Some(prev) = previous {
            *prev = gain;
        } else {
            self.0.push(gain);
        }
        true
    }
    // The UI can receive several samples taken before a move was processed.
    // Trust the first real reading after that move, including a failed write.
    pub(super) fn reconcile(&mut self, t: &mut Track, applied: u64) {
        self.0.retain(|g| {
            if t.id != g.track || applied >= g.seq {
                return false;
            }
            t.set_gain(g.id, g.value);
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_events_coalesce_without_losing_media_refresh() {
        let (tx, rx) = Commands::new();
        for _ in 0..10 {
            tx.try_send(Command::Locate).unwrap();
            tx.try_send(Command::Refresh).unwrap();
        }
        let mut applied = 0;
        assert!(matches!(
            tx.receive(&rx, Instant::now(), &mut applied),
            Ok(Command::Locate)
        ));
        assert!(matches!(
            tx.receive(&rx, Instant::now(), &mut applied),
            Ok(Command::Refresh)
        ));
        assert!(tx.receive(&rx, Instant::now(), &mut applied).is_err());
    }
    #[test]
    fn rapid_gain_updates_do_not_rewind_or_crowd_out_transport() {
        let (tx, rx) = Commands::new();
        let mut pending = Preview::default();
        let mut applied = 0;
        let mut track = Track {
            id: 44,
            ..Default::default()
        };
        track.mix.current = Some(mori_island::AudioRow {
            id: 9,
            volume: 0.1,
            ..Default::default()
        });
        for n in 1..=120 {
            assert!(pending.send(&tx, 44, 9, n as f32 / 200.));
            tx.try_send(Command::Refresh).unwrap();
        }
        tx.try_send(Command::Control(44, Hit::Mute(9), 0.)).unwrap();
        assert!(pending.send(&tx, 44, 9, 0.8));
        assert!(pending.send(&tx, 44, 9, 0.77));
        tx.try_send(Command::Control(44, Hit::Next, 0.)).unwrap();
        let mut seen = Vec::new();
        while let Ok(c) = tx.receive(&rx, Instant::now(), &mut applied) {
            if let Command::Control(44, hit, value) = c {
                seen.push((hit, value));
            }
            track.mix.current.as_mut().unwrap().volume = 0.2;
            pending.reconcile(&mut track, applied);
            if seen.len() < 4 {
                assert_eq!(track.mix.current.as_ref().unwrap().volume, 0.77);
            }
        }
        assert_eq!(
            seen,
            vec![
                (Hit::Gain(9), 0.005),
                (Hit::Gain(9), 0.6),
                (Hit::Mute(9), 0.),
                (Hit::Gain(9), 0.77),
                (Hit::Next, 0.)
            ]
        );
        assert_eq!(track.mix.current.as_ref().unwrap().volume, 0.2);
        assert!(pending.0.is_empty());
    }
    #[test]
    fn adjacent_seeks_coalesce_but_never_cross_a_track_or_transport_action() {
        let (tx, rx) = Commands::new();
        for i in 1..=35 {
            tx.try_send(Command::Control(15, Hit::Seek, i as f32 / 100.))
                .unwrap();
        }
        tx.try_send(Command::Control(15, Hit::Play, 0.)).unwrap();
        tx.try_send(Command::Control(15, Hit::Seek, 0.65)).unwrap();
        tx.try_send(Command::Control(16, Hit::Seek, 0.22)).unwrap();
        let mut seq = 0;
        let mut received = vec![];
        while let Ok(Command::Control(track, hit, pos)) = tx.receive(&rx, Instant::now(), &mut seq)
        {
            received.push((track, hit, pos, seq))
        }
        assert_eq!(
            received,
            [
                (15, Hit::Seek, 0.35, 35),
                (15, Hit::Play, 0., 36),
                (15, Hit::Seek, 0.65, 37),
                (16, Hit::Seek, 0.22, 38)
            ]
        );
    }
    #[test]
    fn mixer_inputs_never_share_a_command_or_follow_a_new_track() {
        let (tx, rx) = Commands::new();
        let mut pending = Preview::default();
        assert!(pending.send(&tx, 1, 17, 0.4));
        assert!(pending.send(&tx, 1, 19, 0.7));
        let mut seq = 0;
        for id in [17, 19] {
            assert!(
                matches!(tx.receive(&rx,Instant::now(),&mut seq),Ok(Command::Control(1,Hit::Gain(v),_)) if v==id)
            );
        }
        assert!(pending.send(&tx, 1, 17, 0.5));
        let mut track = Track {
            id: 2,
            ..Default::default()
        };
        pending.reconcile(&mut track, 0);
        assert!(pending.0.is_empty());
    }
}
