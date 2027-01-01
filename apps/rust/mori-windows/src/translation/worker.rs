//! Only the child owns the CPU runtime and one bilingual/multilingual context. Pipe
//! payloads contain no paths, executable names, HWNDs or actionable commands.
use super::{
    memo::{Key, Memo},
    text, Engine, Language, Result, MODEL,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
pub const RESULT: u32 = WM_APP + 0x752;
pub const TIMEOUT: usize = 0x753;
pub const ARG: &str = "--mori-local-translation";
const FAILED: &str = "翻译服务已停止，请重试。";
#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub enum Update {
    Partial(String),
    Scan {
        original: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        regions: Vec<super::ocr::Line>,
        translated: Option<Vec<super::ocr::Line>>,
        problem: Option<String>,
    },
    Ready(String, Vec<(usize, usize)>),
    Failure(String),
}
fn send<T: serde::Serialize>(io: &mut impl Write, msg: &T) -> Result<()> {
    serde_json::to_writer(&mut *io, msg).map_err(|_| FAILED)?;
    io.write_all(b"\n")
        .and_then(|_| io.flush())
        .map_err(|_| FAILED)
}
fn receive<T: serde::de::DeserializeOwned>(io: &mut impl BufRead, limit: u64) -> Result<T> {
    let mut line = Vec::new();
    (&mut *io)
        .take(limit)
        .read_until(b'\n', &mut line)
        .map_err(|_| FAILED)?;
    if line.last() != Some(&b'\n') {
        return Err(FAILED);
    }
    serde_json::from_slice(&line).map_err(|_| FAILED)
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Request {
    Local(bool, String),
    LocalTo {
        target: i32,
        source: String,
    },
    Scan {
        width: usize,
        height: usize,
        translate: bool,
    },
    Online {
        provider: u8,
        lang: i32,
        source: String,
    },
}
fn infer(active: &mut Option<Engine>, from: Language, to: Language, s: &str) -> Result<String> {
    if active.is_none() {
        *active = Some(Engine::open()?);
    }
    active.as_mut().ok_or(MODEL)?.infer(s, from, to)
}
fn local(
    active: &mut Option<Engine>,
    source: &str,
    target: i32,
    progress: impl FnMut(usize, &str, bool) -> Result<()>,
) -> Result<String> {
    let from = Language::detect(source);
    let to = Language::target(target).ok_or(MODEL)?;
    if !from.local() {
        return Err("未识别出原文语言，可选择 Google 在线。");
    }
    if from == to && !source.contains('\n') {
        return Ok(source.to_owned());
    }
    text::translate_pair(
        source,
        from,
        target,
        |language, part| infer(active, language, to, part),
        progress,
    )
}
fn scan(
    active: &mut Option<Engine>,
    pixels: Vec<u8>,
    w: usize,
    h: usize,
    translate: bool,
) -> Result<Update> {
    use super::ocr;
    drop(active.take());
    let lines = ocr::Reader::open()?.read(&pixels, w, h)?;
    drop(pixels);
    let original = ocr::formatted(&lines);
    if original.len() > 192 * 1024 {
        return Err("文字过多，请分段识别。");
    }
    let mut blocks = ocr::paragraphs(lines);
    if !translate {
        // Keep geometry for the original/translated comparison. Switching
        // direction can now reuse OCR without re-reading any pixels.
        let regions = if original.encode_utf16().count() <= 5000 {
            blocks
        } else {
            vec![]
        };
        return Ok(Update::Scan {
            original,
            regions,
            translated: None,
            problem: None,
        });
    }
    let zh = !super::chinese(&original);
    if original.encode_utf16().count() > 5000 {
        return Ok(Update::Scan {
            original,
            regions: vec![],
            translated: None,
            problem: Some("文字超过 5000 字，请分段翻译。".into()),
        });
    }
    for block in &mut blocks {
        match local(active, &block.text, i32::from(!zh), |_, _, _| Ok(())) {
            Ok(t) => {
                block.keep = t == block.text;
                block.text = t;
            }
            Err(e) => {
                return Ok(Update::Scan {
                    original,
                    regions: vec![],
                    translated: None,
                    problem: Some(e.into()),
                })
            }
        }
    }
    Ok(Update::Scan {
        original,
        regions: vec![],
        translated: Some(blocks),
        problem: None,
    })
}
#[cfg(test)]
pub(crate) fn scan_fixture(
    pixels: Vec<u8>,
    width: usize,
    height: usize,
) -> Result<(Update, Vec<super::ocr::Line>)> {
    let mut model = None;
    let first = scan(&mut model, pixels, width, height, false)?;
    let Update::Scan {
        ref original,
        ref regions,
        ..
    } = first
    else {
        return Err(FAILED);
    };
    let zh = !super::chinese(original);
    let mut translated = regions.clone();
    for line in &mut translated {
        let out = local(&mut model, &line.text, i32::from(!zh), |_, _, _| Ok(()))?;
        line.keep = out == line.text;
        line.text = out;
    }
    Ok((first, translated))
}
pub fn child() -> Result<()> {
    let mut active: Option<Engine> = None;
    let mut memo = Memo::default();
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    while let Ok(request) = receive::<Request>(&mut input, 64 * 1024) {
        let (target, text) = match request {
            Request::Local(zh, s) => (i32::from(!zh), s),
            Request::LocalTo { target, source } => (target, source),
            Request::Scan {
                width,
                height,
                translate,
            } => {
                if !(2..=32768).contains(&width)
                    || !(2..=32768).contains(&height)
                    || width * height > 64_000_000
                {
                    return Err(FAILED);
                }
                // Release weights before allocating an image or loading OCR.
                drop(active.take());
                let mut pixels = vec![0; 4 * width * height];
                input.read_exact(&mut pixels).map_err(|_| FAILED)?;
                let reply = scan(&mut active, pixels, width, height, translate)
                    .unwrap_or_else(|e| Update::Failure(e.into()));
                send(&mut out, &reply)?;
                continue;
            }
            Request::Online {
                provider,
                lang,
                source,
            } => {
                drop(active.take());
                let answer = super::online::translate(provider, lang, &source, &mut memo, |s| {
                    send(&mut out, &Update::Partial(s.to_owned()))
                })
                .map(|(text, stops)| Update::Ready(text, stops))
                .unwrap_or_else(|e| Update::Failure(e.into()));
                send(&mut out, &answer)?;
                continue;
            }
        };
        let key = Key::new(0, target, &text);
        if let Some((value, stops)) = memo.get(&key) {
            send(&mut out, &Update::Ready(value, stops))?;
            continue;
        }
        let mut last = std::time::Instant::now();
        let mut first = true;
        let mut stops = Vec::new();
        let answer = local(&mut active, &text, target, |end, s, partial| {
            stops.push((end, s.len()));
            if partial && (first || last.elapsed().as_millis() >= 130) {
                send(&mut out, &Update::Partial(s.to_owned()))?;
                first = false;
                last = std::time::Instant::now()
            }
            Ok(())
        });
        let reply = match answer {
            Ok(v) => {
                if let Some(last) = stops.last_mut() {
                    *last = (text.len(), v.len());
                }
                memo.put(key, &v, &stops);
                Update::Ready(v, stops)
            }
            Err(msg) => Update::Failure(msg.into()),
        };
        send(&mut out, &reply)?;
    }
    Ok(())
}
#[derive(Default)]
struct Guard {
    // Only guards the idle-timeout / try_send hand-off. Never held around
    // process startup, inference, network I/O, or waiting for a child.
    handoff: Mutex<()>,
    live: AtomicBool,
    process: Mutex<Option<Child>>,
}
impl Guard {
    fn drain_or_retire(&self, rx: &mpsc::Receiver<Job>) -> Option<Job> {
        let _gate = self.handoff.lock().ok()?;
        if self.live.load(Ordering::Acquire) {
            if let Ok(job) = rx.try_recv() {
                return Some(job);
            }
        }
        self.live.store(false, Ordering::Release);
        None
    }
    fn interrupt(&self) {
        self.live.store(false, Ordering::Release);
        if let Ok(mut child) = self.process.try_lock() {
            if let Some(c) = child.as_mut() {
                let _ = c.kill();
            }
        }
    }
    fn stop(&self) {
        self.live.store(false, Ordering::Release);
        self.reap()
    }
    fn reap(&self) {
        let child = self.process.lock().unwrap().take();
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
struct Job {
    request: Request,
    terminal: bool,
    pixels: Option<Arc<Vec<u8>>>,
    ticket: usize,
    owner: usize,
    tx: mpsc::Sender<Update>,
}
impl Job {
    fn notify(&mut self, u: Update) -> Result<()> {
        self.terminal = !matches!(u, Update::Partial(_));
        self.tx.send(u).map_err(|_| FAILED)?;
        if self.owner != 0 {
            unsafe {
                PostMessageW(self.owner as _, RESULT, self.ticket, 0);
            }
        }
        Ok(())
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        // A transport/process failure still needs to wake the UI. A job
        // already handed to a child is never automatically replayed.
        if !self.terminal {
            let _ = self.notify(Update::Failure(FAILED.into()));
        }
    }
}
struct Worker {
    tx: mpsc::SyncSender<Job>,
    guard: Arc<Guard>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Reaping belongs to the worker. Never wait for model teardown
        // in a mouse, focus-change or Escape handler.
        self.guard.interrupt();
    }
}
struct Pipes {
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
}
impl Pipes {
    fn open(guard: &Guard, exe: &std::path::Path) -> Result<Self> {
        let mut child = Command::new(exe)
            .arg(ARG)
            .env("OMP_NUM_THREADS", "1")
            .env("MKL_NUM_THREADS", "1")
            .env("OPENBLAS_NUM_THREADS", "1")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| FAILED)?;
        let input = child.stdin.take().ok_or(FAILED)?;
        let output = BufReader::new(child.stdout.take().ok_or(FAILED)?);
        {
            let mut slot = guard.process.lock().map_err(|_| FAILED)?;
            if !guard.live.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FAILED);
            }
            *slot = Some(child)
        }
        if !guard.live.load(Ordering::Acquire) {
            return Err(FAILED);
        }

        Ok(Self { input, output })
    }
    fn process(&mut self, job: &mut Job, guard: &Guard) -> Result<()> {
        send(&mut self.input, &job.request)?;
        if let Some(data) = job.pixels.take() {
            self.input
                .write_all(&data)
                .and_then(|_| self.input.flush())
                .map_err(|_| FAILED)?;
        }
        loop {
            let update = receive::<Update>(&mut self.output, 1024 * 1024)?;
            if !matches!(update, Update::Partial(_)) && low_memory() {
                // Retire before notifying, as OCR can immediately enqueue a translation.
                guard.live.store(false, Ordering::Release);
            }
            job.notify(update)?;
            if job.terminal {
                return Ok(());
            }
        }
    }
}
fn low_memory() -> bool {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        GlobalMemoryStatusEx(&mut memory) != 0
            && (memory.dwMemoryLoad >= 85 || memory.ullAvailPhys < 1 << 30)
    }
}
fn run(guard: &Guard, mut job: Job, rx: mpsc::Receiver<Job>, exe: &std::path::Path) -> Result<()> {
    if !guard.live.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut pipes = Pipes::open(guard, exe)?;
    loop {
        // An interrupted task is never submitted to an alternative service.
        pipes.process(&mut job, guard)?;
        if !guard.live.load(Ordering::Acquire) {
            break;
        }
        drop(job);
        job = match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(next) => next,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // A send just before the deadline won the race. Drain that
                // one accepted job, otherwise close admission before exit.
                let Some(next) = guard.drain_or_retire(&rx) else {
                    break;
                };
                next
            }
        };
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn idle_shutdown_keeps_an_accepted_request_or_returns_it_unsent() {
    let guard = Arc::new(Guard::default());
    guard.live.store(true, Ordering::Release);
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = Worker { tx, guard };
    let make = |ticket| Job {
        request: Request::Local(true, "text".into()),
        terminal: false,
        pixels: None,
        owner: 0,
        ticket,
        tx: mpsc::channel().0,
    };
    assert!(worker.offer(make(7)).is_none());
    assert_eq!(worker.guard.drain_or_retire(&rx).unwrap().ticket, 7);
    assert!(worker.guard.drain_or_retire(&rx).is_none());
    assert_eq!(worker.offer(make(8)).unwrap().ticket, 8);
    assert!(rx.try_recv().is_err());
}
#[cfg(test)]
#[test]
fn failed_local_requests_never_resend_online_or_replay_a_cancelled_job() {
    let local = Request::Local(true, "example".into());
    let (tx, rx) = mpsc::channel();
    drop(Job {
        request: local,
        pixels: None,
        terminal: false,
        ticket: 42,
        owner: 0,
        tx,
    });
    assert!(matches!(rx.try_recv(), Ok(Update::Failure(_))));
}
impl Worker {
    fn offer(&self, job: Job) -> Option<Job> {
        let Ok(_gate) = self.guard.handoff.try_lock() else {
            return Some(job);
        };
        if !self.guard.live.load(Ordering::Acquire) {
            return Some(job);
        }
        match self.tx.try_send(job) {
            Ok(()) => None,
            Err(mpsc::TrySendError::Disconnected(j) | mpsc::TrySendError::Full(j)) => Some(j),
        }
    }
    fn start(first: Job) -> Result<Self> {
        Self::start_process(first, std::env::current_exe().map_err(|_| FAILED)?)
    }
    fn start_process(first: Job, exe: std::path::PathBuf) -> Result<Self> {
        let guard = Arc::new(Guard::default());
        guard.live.store(true, Ordering::Release);
        let g = guard.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("mori-local-translation".into())
            .spawn(move || {
                let _ = run(&g, first, rx, &exe);
                g.stop();
            })
            .map_err(|_| FAILED)?;
        Ok(Self { tx, guard })
    }
}
#[cfg(test)]
#[test]
#[ignore = "requires an isolated native executable with installed test packs"]
fn native_translation_worker_reuses_then_releases_the_model() {
    use std::time::Instant;
    let base = std::path::PathBuf::from(std::env::var_os("MORI_VOX_FIXTURE").unwrap());
    let exe = base.join("isolated/windows/Mori.exe");
    let job = |ticket: usize, s: &str| {
        let (tx, rx) = mpsc::channel();
        (
            Job {
                request: Request::Local(true, s.into()),
                pixels: None,
                terminal: false,
                ticket,
                owner: 0,
                tx,
            },
            rx,
        )
    };
    let (first, out) = job(1, "You can request a refund within 14 days of purchase.");
    let timer = Instant::now();
    let worker = Worker::start_process(first, exe).unwrap();
    assert!(
        matches!(out.recv_timeout(Duration::from_secs(8)).unwrap(),Update::Ready(s,_) if s.contains("14"))
    );
    let pid = || {
        worker
            .guard
            .process
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.id())
    };
    let initial = pid().unwrap();
    let cold = timer.elapsed();
    let (second, out) = job(2, "Send to accounts@example.com.");
    let timer = Instant::now();
    assert!(worker.offer(second).is_none());
    assert!(
        matches!(out.recv_timeout(Duration::from_secs(8)).unwrap(),Update::Ready(s,_) if s.contains("accounts@example.com"))
    );
    assert_eq!(pid(), Some(initial));
    println!("managed cold={cold:?}, warm={:?}", timer.elapsed());
    let idle = Instant::now();
    while (worker.guard.live.load(Ordering::Acquire) || pid().is_some())
        && idle.elapsed() < Duration::from_secs(24)
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(pid(), None);
    assert!(!worker.guard.live.load(Ordering::Acquire));
    println!("idle exit={:?}", idle.elapsed());
}
#[derive(Default)]
pub struct Service {
    worker: Option<Worker>,
    ticket: usize,
    rx: Option<mpsc::Receiver<Update>>,
}
impl Service {
    pub fn shutdown(&mut self) {
        self.rx = None;
        self.worker = None;
    }
    pub fn cancel(&mut self) {
        if self.rx.is_some() {
            self.shutdown()
        }
    }
    pub fn pending(&self) -> bool {
        self.rx.is_some()
    }
    pub fn start(&mut self, owner: usize, lang: i32, provider: u8, source: String) -> Result<()> {
        if source.encode_utf16().count() > 5000 {
            return Err("每次最多翻译 5000 个字符。");
        }
        if provider > 1 || Language::target(lang).is_none() {
            return Err("无效的翻译服务或语言。");
        }
        let request = if provider == 0 {
            Request::LocalTo {
                target: lang,
                source,
            }
        } else {
            Request::Online {
                provider,
                lang,
                source,
            }
        };
        self.submit(owner, request, None)
    }
    pub fn scan(
        &mut self,
        owner: usize,
        width: usize,
        height: usize,
        pixels: Arc<Vec<u8>>,
        translate: bool,
    ) -> Result<()> {
        if !(2..=32768).contains(&width)
            || !(2..=32768).contains(&height)
            || width * height > 64_000_000
            || pixels.len() != width * height * 4
        {
            return Err("请缩小选区。");
        }
        self.submit(
            owner,
            Request::Scan {
                width,
                height,
                translate,
            },
            Some(pixels),
        )
    }
    fn submit(
        &mut self,
        owner: usize,
        request: Request,
        pixels: Option<Arc<Vec<u8>>>,
    ) -> Result<()> {
        self.cancel();
        self.ticket = self.ticket.wrapping_add(1).max(1);
        let (tx, rx) = mpsc::channel();
        let job = Job {
            request,
            terminal: false,
            pixels,
            owner,
            tx,
            ticket: self.ticket,
        };
        let pending = match &self.worker {
            Some(w) => w.offer(job),
            None => Some(job),
        };
        if let Some(job) = pending {
            self.worker = Some(Worker::start(job)?)
        }
        self.rx = Some(rx);
        Ok(())
    }
    pub fn poll(&mut self, ticket: usize) -> Option<Update> {
        if self.ticket != ticket {
            return None;
        }
        let update = self.rx.as_ref()?.try_recv().ok()?;
        if !matches!(update, Update::Partial(_)) {
            self.rx = None
        }
        Some(update)
    }
}
