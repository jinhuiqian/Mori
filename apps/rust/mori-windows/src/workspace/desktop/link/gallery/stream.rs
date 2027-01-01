//! Seekable, session-scoped access to a phone video. The companion opens
//! the same authenticated library_media channel as for a full original.
//! A range never becomes a temporary file or a locally reachable URL.
use super::*;
use std::sync::Condvar;
const WINDOW: u64 = 2 << 20;
const SLOTS: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(16);
struct Block {
    id: String,
    start: u64,
    count: usize,
    sent: bool,
    claimed: bool,
    data: Vec<u8>,
    failed: bool,
}
impl Block {
    fn contains(&self, pos: u64) -> bool {
        pos >= self.start && pos - self.start < self.count as u64
    }
}
#[derive(Default)]
struct State {
    stopped: bool,
    blocks: VecDeque<Block>,
}
pub(in super::super::super) struct Stream {
    token: Arc<str>,
    pub size: u64,
    state: Mutex<State>,
    changed: Condvar,
}
pub(super) struct Lease(pub Arc<Stream>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.close();
    }
}
impl Lease {
    pub(super) fn new(token: Arc<str>, size: u64) -> Option<Self> {
        if size == 0 || size > 1 << 30 {
            return None;
        }
        Some(Self(Arc::new(Stream {
            token,
            size,
            state: Default::default(),
            changed: Condvar::new(),
        })))
    }
}
impl Stream {
    pub fn close(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.stopped = true;
            s.blocks.clear();
            self.changed.notify_all();
        }
    }
    pub fn live(&self) -> bool {
        self.state.lock().is_ok_and(|s| !s.stopped)
    }
    pub(super) fn requests(&self, out: &mut VecDeque<Value>) {
        let Ok(mut s) = self.state.lock() else {
            return;
        };
        if s.stopped {
            return;
        }
        for block in &mut s.blocks {
            if !block.sent && !block.failed {
                block.sent = true;
                out.push_back(json!({"kind":"library_media_open","id":block.id,"item":self.token}));
            }
        }
    }
    fn add(&self, state: &mut State, from: u64) -> io::Result<()> {
        if from >= self.size || state.stopped {
            return Err(closed());
        }
        if state.blocks.len() >= SLOTS {
            let Some(old) = state
                .blocks
                .iter()
                .position(|v| v.data.len() == v.count || v.failed)
            else {
                return Err(bad());
            };
            state.blocks.remove(old);
        }
        let mut count = (self.size - from).min(WINDOW);
        for block in &state.blocks {
            if block.start > from {
                count = count.min(block.start - from);
            }
        }
        let id = draft::id().ok_or_else(bad)?;
        state.blocks.push_back(Block {
            id,
            start: from,
            count: count as usize,
            data: Vec::new(),
            sent: false,
            claimed: false,
            failed: false,
        });
        Ok(())
    }
    // Only Media Foundation readers may block. Never hold the gallery or
    // device mutex while waiting for an Android socket.
    pub fn read_at(&self, start: u64, output: &mut [u8]) -> io::Result<usize> {
        let mut done = 0;
        let mut since = Instant::now();
        let mut state = self.state.lock().map_err(|_| bad())?;
        loop {
            if state.stopped {
                return Err(closed());
            }
            let at = start.checked_add(done as u64).ok_or_else(bad)?;
            if done == output.len() || at >= self.size {
                return Ok(done);
            }
            if let Some(n) = state.blocks.iter().position(|b| b.contains(at)) {
                let b = &state.blocks[n];
                if b.failed {
                    return Err(closed());
                }
                let cursor = (at - b.start) as usize;
                if cursor < b.data.len() {
                    let take = (b.data.len() - cursor).min(output.len() - done);
                    output[done..done + take].copy_from_slice(&b.data[cursor..cursor + take]);
                    done += take;
                    since = Instant::now();
                    let next = b.start + b.count as u64;
                    let ahead = cursor + take >= b.count * 3 / 4
                        && next < self.size
                        && b.count >= 256 << 10;
                    if n + 1 < state.blocks.len() {
                        if let Some(block) = state.blocks.remove(n) {
                            state.blocks.push_back(block);
                        }
                    }
                    if ahead
                        && !state.blocks.iter().any(|v| v.contains(next))
                        && state
                            .blocks
                            .iter()
                            .filter(|v| v.data.len() < v.count && !v.failed)
                            .count()
                            < 2
                    {
                        let _ = self.add(&mut state, next);
                    }
                    continue;
                }
            } else if state.blocks.len() < SLOTS
                || state
                    .blocks
                    .iter()
                    .any(|b| b.data.len() == b.count || b.failed)
            {
                self.add(&mut state, at)?;
            }
            let remaining = TIMEOUT.saturating_sub(since.elapsed());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            state = self
                .changed
                .wait_timeout(state, remaining)
                .map_err(|_| bad())?
                .0;
        }
    }
    pub(super) fn claim(&self, id: &str) -> Option<(u64, usize)> {
        let mut guard = self.state.lock().ok()?;
        if guard.stopped {
            return None;
        }
        let block = guard
            .blocks
            .iter_mut()
            .find(|b| b.id == id && b.sent && !b.claimed && !b.failed)?;
        block.claimed = true;
        Some((block.start, block.count))
    }
    fn add_bytes(&self, id: &str, data: &[u8]) -> io::Result<()> {
        let mut state = self.state.lock().map_err(|_| bad())?;
        if state.stopped {
            return Err(closed());
        }
        let block = state
            .blocks
            .iter_mut()
            .find(|b| b.id == id && b.claimed && !b.failed)
            .ok_or_else(closed)?;
        if data.len() > block.count - block.data.len() {
            return Err(bad());
        }
        block.data.extend_from_slice(data);
        self.changed.notify_all();
        Ok(())
    }
    pub(super) fn receive(
        &self,
        gate: &Gate,
        ch: &mut Channel,
        id: &str,
        offset: u64,
        count: usize,
    ) -> io::Result<()> {
        let result = (|| {
            if !gate.live() || !self.live() {
                return Err(closed());
            }
            send(
                ch,
                &json!({"ok":true,"size":self.size,"offset":offset,"count":count}),
            )?;
            let header = read(ch, 4096)?;
            if header["ok"] != true || header["count"] != count {
                return Err(bad());
            }
            let mut left = count;
            let mut buffer = [0u8; 32768];
            while left != 0 {
                if !gate.live() || !self.live() {
                    return Err(closed());
                }
                let n = left.min(buffer.len());
                ch.read_exact(&mut buffer[..n])?;
                self.add_bytes(id, &buffer[..n])?;
                left -= n;
            }
            Ok(())
        })();
        if result.is_err() {
            if let Ok(mut s) = self.state.lock() {
                if let Some(b) = s.blocks.iter_mut().find(|v| v.id == id) {
                    b.failed = true;
                }
                self.changed.notify_all();
            }
        }
        result
    }
}
#[test]
fn seek_only_requests_bounded_ranges_and_revoke_wakes_readers() {
    let session = Lease::new("selected".into(), 192 << 20).unwrap();
    let input = session.0.clone();
    let mut queue = VecDeque::new();
    let fetch = |source: Arc<Stream>, start| {
        std::thread::spawn(move || {
            let mut bytes = [0; 16];
            source
                .read_at(start, &mut bytes)
                .map(|count| (count, bytes))
        })
    };
    let next = |out: &mut VecDeque<Value>| {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            input.requests(out);
            if let Some(msg) = out.pop_front() {
                return msg["id"].as_str().unwrap().to_owned();
            }
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
    };
    let head = fetch(input.clone(), 0);
    let id = next(&mut queue);
    assert_eq!(input.claim(&id), Some((0, WINDOW as usize)));
    assert!(input.claim(&id).is_none());
    input.add_bytes(&id, &[6; 16]).unwrap();
    assert_eq!(head.join().unwrap().unwrap(), (16, [6; 16]));
    let tail = fetch(input.clone(), input.size - 10);
    let end = next(&mut queue);
    assert_eq!(input.claim(&end), Some((input.size - 10, 10)));
    assert!(input.add_bytes(&end, &[1; 11]).is_err());
    input.add_bytes(&end, &[4; 10]).unwrap();
    assert_eq!(tail.join().unwrap().unwrap().0, 10);
    let outstanding = fetch(input.clone(), 51 << 20);
    let waiting = next(&mut queue);
    drop(session);
    assert!(outstanding.join().unwrap().is_err() && !input.live());
    assert!(input.claim(&waiting).is_none());
    assert!(input.add_bytes(&id, &[6; 16]).is_err());
}
