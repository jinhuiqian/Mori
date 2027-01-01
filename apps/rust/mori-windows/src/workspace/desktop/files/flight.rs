//! Per-attempt cancellation. Only active transfers have a registration.
//! Journal changes invalidate registrations instead of walking all history
//! on every block. The duplicate socket interrupts a blocked read or write.
use super::*;
use std::{
    io::Read,
    net::{Shutdown, TcpStream},
};

pub(super) struct Flight {
    id: String,
    wire: String,
    cancelled: AtomicBool,
    stream: Option<TcpStream>,
}
impl Flight {
    fn matches(&self, row: &Job) -> bool {
        row.id == self.id && row.wire == self.wire
    }
    fn interrupt(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            if let Some(socket) = &self.stream {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

pub(super) struct Watch<'a> {
    owner: &'a Hub,
    flight: Arc<Flight>,
}
impl Watch<'_> {
    pub(super) fn live(&self) -> bool {
        !self.flight.cancelled.load(Ordering::Acquire)
            && !self.owner.retired.load(Ordering::Acquire)
    }
}
impl Drop for Watch<'_> {
    fn drop(&mut self) {
        if let Ok(mut flights) = self.owner.flights.lock() {
            flights.retain(|item| !Arc::ptr_eq(item, &self.flight));
        }
    }
}

impl Hub {
    pub(super) fn watch(
        &self,
        id: &str,
        wire: &str,
        phase: State,
        socket: Option<&TcpStream>,
    ) -> Result<Watch<'_>> {
        let flight = Arc::new(Flight {
            id: id.into(),
            wire: wire.into(),
            cancelled: AtomicBool::new(false),
            stream: socket
                .map(TcpStream::try_clone)
                .transpose()
                .map_err(|_| IO)?,
        });
        // Publish and validate under the same lock used by interrupt_stale.
        // A cancellation can win on either side of registration.
        let mut flights = self.flights.lock().map_err(|_| IO)?;
        if self.retired.load(Ordering::Acquire)
            || !self
                .snapshot()?
                .jobs
                .iter()
                .any(|j| flight.matches(j) && j.state == phase)
        {
            return Err(IO);
        }
        flights.push(flight.clone());
        Ok(Watch {
            owner: self,
            flight,
        })
    }

    pub(super) fn interrupt_stale(&self, rows: &[Job]) {
        if let Ok(flights) = self.flights.lock() {
            for flight in flights.iter() {
                // Leave the receipt channel open after publication. Failed
                // incoming transfers also have a final error frame to send.
                if !rows.iter().any(|j| {
                    flight.matches(j)
                        && j.state != State::Cancelled
                        && (j.inbound || !matches!(j.state, State::Delivered | State::Failed))
                }) {
                    flight.interrupt();
                }
            }
        }
    }

    pub(in super::super) fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        self.interrupt_stale(&[]);
        self.wake();
    }
}

pub(super) struct Checked<R, F>(pub R, pub F);
impl<R: Read, F: Fn() -> bool> Read for Checked<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !(self.1)() {
            // read_exact retries Interrupted.
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        self.0.read(buf)
    }
}

#[test]
fn cancelling_during_staging_stops_on_the_next_block_and_rolls_back() {
    struct Cancel<'a>(&'a Hub, &'a mut usize);
    impl Read for Cancel<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            *self.1 += 1;
            assert_eq!(*self.1, 1);
            let rows = self.0.snapshot().unwrap();
            let row = &rows.jobs[0];
            self.0.cancel(&row.id, &row.wire).unwrap();
            bytes[..32].fill(1);
            Ok(32)
        }
    }
    let root = std::env::temp_dir().join(format!("mori-stage-stop-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let hub = Hub::load(&root).unwrap();
    let mut reads = 0;
    hub.stage("draft.pdf", LIMIT, 0, 0, Cancel(&hub, &mut reads))
        .unwrap();
    assert_eq!(reads, 1);
    let data = hub.snapshot().unwrap();
    let row = &data.jobs[0];
    assert!(row.state == State::Cancelled && !hub.path(row).exists());
    assert!(hub.flights.lock().unwrap().is_empty());
    assert!(hub
        .watch(&row.id, &row.wire, State::Preparing, None)
        .is_err());
    fs::remove_dir_all(root).unwrap();
}
