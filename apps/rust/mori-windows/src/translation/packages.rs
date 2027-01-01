//! One language pack for selection and screen translations. The public
//! download never contains account information, source text or cookies.
use super::{executable, online::Handle, verify, Result, MISSING};
use crate::data::wide;
use ring::digest::{Context, SHA256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
};
use windows_sys::Win32::{
    Networking::WinHttp::*,
    Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT,
    },
    UI::WindowsAndMessaging::PostMessageW,
};

const READ: &str = "无法读取离线翻译目录";
const WRITE: &str = "请检查磁盘空间和写入权限";
const FAIL: &str = "下载中断，可继续下载";
const INVALID: &str = "模型校验失败，请重新下载";
const CANCEL: &str = "下载已暂停";
pub(crate) const FILE: &str = "VoxNexus-MT-0.6B-Q4_0.gguf";
const SIZE: u64 = 362_850_848;
const SHA: &str = "8E5BB02399D158D5D4DDF0F9A705115B60D8C2AF4F301DE43D2BCEA7E2B9CD97";
const RESOURCE: &str =
    "/jinhuiqian/Mori-models/releases/download/vox-0.6b-q4_0-v1/VoxNexus-MT-0.6B-Q4_0-v1.zip";
// scripts/prepare-vox-model.py writes a fixed ZIP_STORED stream. The prefix
// includes the exact three upstream notices and the GGUF local header.
// Only that file's bytes go to disk. No ZIP paths or extraction scratch.
const PREFIX: u64 = 36_555;
const TOTAL: u64 = 362_887_659;
const PREFIX_SHA: &str = "5D3FE22ED1FA5058F971359C68BB3CEDF34060E254996452ADDC41A848452999";
fn directory() -> Result<PathBuf> {
    Ok(executable()?
        .parent()
        .ok_or(READ)?
        .join("MoriData/Translation/vox-0.6b-q4_0-v1"))
}
pub(super) fn model() -> Result<(PathBuf, File)> {
    let path = directory()?.join(FILE);
    let file =
        verify(&path, Some(SIZE), SHA).map_err(|e| if e == super::MODEL { INVALID } else { e })?;
    Ok((path, file))
}
pub(crate) fn needs_model(s: &str) -> bool {
    matches!(s, MISSING | INVALID)
}
pub(crate) fn installed() -> bool {
    directory().is_ok_and(|dir| {
        fs::symlink_metadata(dir.join(FILE)).is_ok_and(|m| {
            m.is_file()
                && m.len() == SIZE
                && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        })
    })
}
pub(crate) fn license() -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let Ok(root) = executable() else {
        return false;
    };
    let path = root.join("Translation/Licenses/VoxNexus-Model.txt");
    if !path.is_file() || plain(&path).is_err() {
        return false;
    }
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(&path.to_string_lossy()).as_ptr(),
            null(),
            null(),
            1,
        ) as isize
            > 32
    }
}
/// Do not follow a redirected package or one of its parent directories.
pub(super) fn plain(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(READ);
    }
    for entry in path.ancestors() {
        match fs::symlink_metadata(entry) {
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(READ),
        }
    }
    Ok(())
}

struct Response {
    http: Handle,
    _server: Handle,
    _agent: Handle,
}
impl Response {
    fn open(skip: u64, #[cfg(test)] port: u16) -> Result<(Self, bool)> {
        let resource = RESOURCE;
        let (domain, tls, https) = ("github.com", WINHTTP_FLAG_SECURE, 443);
        #[cfg(test)]
        let (domain, tls, https) = if port > 0 {
            ("127.0.0.1", 0, port)
        } else if public_fixture() {
            (domain, tls, https)
        } else {
            return Err(FAIL);
        };
        unsafe {
            let agent = Handle::new(WinHttpOpen(
                wide("Mori").as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ))?;
            if WinHttpSetTimeouts(agent.0, 6000, 10000, 10000, 25000) == 0 {
                return Err(FAIL);
            }
            let server = Handle::new(WinHttpConnect(agent.0, wide(domain).as_ptr(), https, 0))?;
            let http = Handle::new(WinHttpOpenRequest(
                server.0,
                wide("GET").as_ptr(),
                wide(resource).as_ptr(),
                null(),
                null(),
                null(),
                tls,
            ))?;
            for (key, value) in [
                (
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
                ),
                (WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS, 6),
                (
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION,
                ),
            ] {
                if WinHttpSetOption(http.0, key, (&value as *const u32).cast(), 4) == 0 {
                    return Err(FAIL);
                }
            }
            let range = wide(&if skip > 0 {
                format!("Range: bytes={}-\r\n", PREFIX + skip)
            } else {
                String::new()
            });
            if WinHttpSendRequest(
                http.0,
                range.as_ptr(),
                (range.len() - 1) as u32,
                null(),
                0,
                0,
                0,
            ) == 0
                || WinHttpReceiveResponse(http.0, null_mut()) == 0
            {
                return Err(FAIL);
            }
            let mut status = 0u32;
            let mut size = 4;
            if WinHttpQueryHeaders(
                http.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            ) == 0
            {
                return Err(FAIL);
            }
            let resumed = match status {
                200 => false,
                206 if skip > 0 => {
                    let mut content = [0u16; 96];
                    let mut n = std::mem::size_of_val(&content) as u32;
                    if WinHttpQueryHeaders(
                        http.0,
                        WINHTTP_QUERY_CONTENT_RANGE,
                        null(),
                        content.as_mut_ptr().cast(),
                        &mut n,
                        null_mut(),
                    ) == 0
                        || String::from_utf16_lossy(&content[..n as usize / 2])
                            != format!("bytes {}-{}/{}", PREFIX + skip, TOTAL - 1, TOTAL)
                    {
                        return Err(FAIL);
                    }
                    true
                }
                404 => return Err("模型包暂未上架，请稍后重试"),
                _ => return Err(FAIL),
            };
            Ok((
                Self {
                    http,
                    _server: server,
                    _agent: agent,
                },
                resumed,
            ))
        }
    }
}
impl Read for Response {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        if unsafe {
            WinHttpReadData(
                self.http.0,
                data.as_mut_ptr().cast(),
                data.len() as u32,
                &mut n,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    }
}

fn check(live: &AtomicBool) -> Result<()> {
    live.load(Ordering::Acquire).then_some(()).ok_or(CANCEL)
}
fn digest(hash: Context) -> String {
    hash.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}
fn install(
    dir: &Path,
    live: &AtomicBool,
    mut progress: impl FnMut(u8),
    open: impl FnOnce(u64) -> Result<(Box<dyn Read>, bool)>,
) -> Result<()> {
    check(live)?;
    plain(dir)?;
    fs::create_dir_all(dir).map_err(|_| WRITE)?;
    let model = dir.join(FILE);
    let part = dir.join("weights.partial");
    plain(&model)?;
    plain(&part)?;
    if verify(&model, Some(SIZE), SHA).is_ok() {
        return Ok(());
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&part)
        .map_err(|_| WRITE)?;
    let meta = file.metadata().map_err(|_| READ)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(READ);
    }
    // A partial download must not modify another file through an NTFS hard link.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.nNumberOfLinks != 1
    {
        return Err(WRITE);
    }
    let mut done = meta.len();
    if done > SIZE {
        file.set_len(0).map_err(|_| WRITE)?;
        done = 0;
    }
    let mut buf = vec![0; 256 * 1024];
    let mut hash = Context::new(&SHA256);
    let mut last = 0;
    let mut input = if done < SIZE {
        check(live)?;
        let (mut input, resumed) = open(done)?;
        if !resumed {
            let mut head = vec![0; PREFIX as usize];
            input.read_exact(&mut head).map_err(|_| FAIL)?;
            let mut h = Context::new(&SHA256);
            h.update(&head);
            if digest(h) != PREFIX_SHA {
                return Err(INVALID);
            }
            file.set_len(0).map_err(|_| WRITE)?;
            done = 0;
        }
        Some(input)
    } else {
        None
    };
    // A server may ignore Range. Re-hash only the prefix we actually kept.
    let mut remaining = done;
    while remaining > 0 {
        check(live)?;
        let n = buf.len().min(remaining as usize);
        file.read_exact(&mut buf[..n]).map_err(|_| READ)?;
        hash.update(&buf[..n]);
        remaining -= n as u64;
    }
    if let Some(ref mut input) = input {
        while done < SIZE {
            check(live)?;
            let amount = buf.len().min((SIZE - done) as usize);
            let n = input.read(&mut buf[..amount]).map_err(|_| FAIL)?;
            if n == 0 {
                return Err(FAIL);
            }
            check(live)?;
            file.write_all(&buf[..n]).map_err(|_| WRITE)?;
            hash.update(&buf[..n]);
            done += n as u64;
            let pct = ((done * 100 / SIZE).min(99)) as u8;
            if pct != last {
                progress(pct);
                last = pct;
            }
        }
    }
    if digest(hash) != SHA {
        file.set_len(0).map_err(|_| WRITE)?;
        return Err(INVALID);
    }
    check(live)?;
    file.sync_all().map_err(|_| WRITE)?;
    drop(file);
    check(live)?;
    plain(&model)?;
    fs::rename(&part, &model).map_err(|_| WRITE)?;
    progress(100);
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Download,
    Remove,
}
#[derive(Clone, Copy)]
pub enum State {
    Progress(u8),
    Done(Result<()>),
}
struct Listener(usize, u32, usize);
struct Transfer {
    live: AtomicBool,
    op: Operation,
    view: Mutex<(State, Vec<Weak<Listener>>)>,
}
impl Transfer {
    fn update(&self, next: State) {
        let mut v = self.view.lock().unwrap();
        v.0 = next;
        v.1.retain(|l| {
            let Some(listener) = l.upgrade() else {
                return false;
            };
            if listener.0 != 0 {
                unsafe {
                    PostMessageW(listener.0 as _, listener.1, listener.2, 0);
                }
            }
            true
        });
    }
    fn run(&self) -> Result<()> {
        let dir = directory()?;
        match self.op {
            Operation::Download => install(
                &dir,
                &self.live,
                |n| self.update(State::Progress(n)),
                |pos| {
                    let (r, resume) = Response::open(
                        pos,
                        #[cfg(test)]
                        0,
                    )?;
                    Ok((Box::new(r), resume))
                },
            ),
            Operation::Remove => {
                for filename in ["weights.partial", FILE] {
                    let path = dir.join(filename);
                    plain(&path)?;
                    match fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                        Err(_) => return Err("模型使用中，请稍后重试"),
                    }
                }
                Ok(())
            }
        }
    }
}
// One process-wide transfer, even if the user dismisses the transient
// selection window. Keep only weak window subscriptions, never the text.
static CURRENT: Mutex<Option<Weak<Transfer>>> = Mutex::new(None);
pub struct Job {
    task: Arc<Transfer>,
    _listener: Arc<Listener>,
}
impl Job {
    // Reopening a view can follow a prior user-initiated download, but
    // must never initiate one or subscribe to a deletion.
    pub fn watch(owner: usize, message: u32, ticket: usize) -> Option<(Self, u8)> {
        let task = CURRENT.lock().unwrap().as_ref()?.upgrade()?;
        if task.op != Operation::Download {
            return None;
        }
        let listener = Arc::new(Listener(owner, message, ticket));
        let mut view = task.view.lock().unwrap();
        let State::Progress(percent) = view.0 else {
            return None;
        };
        view.1.retain(|subscriber| subscriber.strong_count() != 0);
        view.1.push(Arc::downgrade(&listener));
        drop(view);
        Some((
            Self {
                task,
                _listener: listener,
            },
            percent,
        ))
    }
    pub fn start(owner: usize, message: u32, ticket: usize, op: Operation) -> Result<Self> {
        let mut active = CURRENT.lock().unwrap();
        let listener = Arc::new(Listener(owner, message, ticket));
        if let Some(task) = active.as_ref().and_then(Weak::upgrade) {
            let mut v = task.view.lock().unwrap();
            if matches!(v.0, State::Progress(_)) {
                if task.op != op {
                    return Err("请等待当前操作完成");
                }
                v.1.push(Arc::downgrade(&listener));
                drop(v);
                return Ok(Self {
                    task,
                    _listener: listener,
                });
            }
        }
        let task = Arc::new(Transfer {
            live: AtomicBool::new(true),
            op,
            view: Mutex::new((State::Progress(0), vec![Arc::downgrade(&listener)])),
        });
        let work = task.clone();
        std::thread::Builder::new()
            .name("mori-model".into())
            .spawn(move || {
                let result = work.run();
                work.update(State::Done(result));
            })
            .map_err(|_| "无法启动下载")?;
        *active = Some(Arc::downgrade(&task));
        Ok(Self {
            task,
            _listener: listener,
        })
    }
    pub fn state(&self) -> State {
        self.task.view.lock().unwrap().0
    }
    pub fn op(&self) -> Operation {
        self.task.op
    }
    pub fn pause(&self) {
        self.task.live.store(false, Ordering::Release);
    }
}

/// Only the explicitly opted-in integration test, staged outside the
/// application, may use the real endpoint. Other tests stay offline.
#[cfg(test)]
pub(crate) fn public_fixture() -> bool {
    let Some(base) = std::env::var_os("MORI_VOX_PUBLIC_FIXTURE") else {
        return false;
    };
    let dir = PathBuf::from(base).join("isolated/windows");
    dir.is_absolute() && executable().is_ok_and(|path| path == dir) && plain(&dir).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Seek, SeekFrom};

    #[test]
    fn reopen_follows_only_the_running_download() {
        let task = Arc::new(Transfer {
            live: AtomicBool::new(true),
            op: Operation::Download,
            view: Mutex::new((State::Progress(36), Vec::new())),
        });
        *CURRENT.lock().unwrap() = Some(Arc::downgrade(&task));
        let (old, p) = Job::watch(0, 0, 2).unwrap();
        assert_eq!(p, 36);
        drop(old);
        let (new, _) = Job::watch(0, 0, 3).unwrap();
        assert_eq!(task.view.lock().unwrap().1.len(), 1);
        task.update(State::Done(Ok(())));
        assert!(matches!(new.state(), State::Done(Ok(()))));
        assert!(Job::watch(0, 0, 4).is_none());
    }

    #[test]
    fn rejects_bad_headers_and_keeps_the_previous_file() {
        let dir = std::env::temp_dir().join(format!(
            "mori-vox-test-{}",
            crate::todo::draft::id().unwrap()
        ));
        fs::create_dir_all(&dir).unwrap();
        let before = dir.join(FILE);
        fs::write(&before, b"old").unwrap();
        let live = AtomicBool::new(true);
        assert_eq!(
            install(
                &dir,
                &live,
                |_| {},
                |_| Ok((Box::new(io::repeat(0)), false))
            ),
            Err(INVALID)
        );
        assert_eq!(fs::read(&before).unwrap(), b"old");
        live.store(false, Ordering::Release);
        assert_eq!(install(&dir, &live, |_| {}, |_| panic!()), Err(CANCEL));
        let part = dir.join("weights.partial");
        fs::remove_file(&part).unwrap();
        if fs::hard_link(&before, &part).is_ok() {
            live.store(true, Ordering::Release);
            assert_eq!(install(&dir, &live, |_| {}, |_| panic!()), Err(WRITE));
            assert_eq!(fs::read(&before).unwrap(), b"old");
            fs::remove_file(part).unwrap();
        }
        fs::remove_file(before).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires the isolated, licensed VoxNexus ZIP fixture"]
    fn anonymous_model_download_resumes_and_validates() {
        let root = PathBuf::from(std::env::var_os("MORI_VOX_FIXTURE").unwrap());
        let archive = root
            .join("distribution")
            .join(RESOURCE.rsplit('/').next().unwrap());
        assert_eq!(fs::metadata(&archive).unwrap().len(), TOTAL);
        let dir = root.join("isolated/MoriData/Translation/vox-0.6b-q4_0-v1");
        assert!(!dir.join(FILE).exists() && !dir.join("weights.partial").exists());
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let endpoint = std::thread::spawn(move || {
            for resumed in [false, true] {
                let (mut conn, _) = server.accept().unwrap();
                conn.set_read_timeout(Some(std::time::Duration::from_secs(8)))
                    .unwrap();
                let mut header = String::new();
                for line in BufReader::new(&conn).lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    header += &line;
                    header.push('\n');
                }
                assert!(header.starts_with(&format!("GET {RESOURCE} ")));
                let header = header.to_ascii_lowercase();
                assert!(!header.contains("authorization:") && !header.contains("cookie:"));
                let range = header
                    .lines()
                    .find_map(|v| v.strip_prefix("range: bytes="))
                    .map(|v| v.trim_end_matches('-').parse::<u64>().unwrap());
                let start = range.unwrap_or(0);
                assert_eq!(range.is_some(), resumed);
                if resumed {
                    assert!(start > PREFIX);
                    write!(
                        conn,
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\n",
                        start,
                        TOTAL - 1,
                        TOTAL
                    )
                    .unwrap();
                } else {
                    write!(conn, "HTTP/1.1 200 OK\r\n").unwrap();
                }
                write!(
                    conn,
                    "Content-Length: {}\r\nConnection: close\r\n\r\n",
                    TOTAL - start
                )
                .unwrap();
                let mut f = File::open(&archive).unwrap();
                f.seek(SeekFrom::Start(start)).unwrap();
                let _ = io::copy(&mut f, &mut conn);
            }
        });
        let live = AtomicBool::new(true);
        let fetch = |skip| -> Result<(Box<dyn Read>, bool)> {
            let (r, partial) = Response::open(skip, port)?;
            Ok((Box::new(r), partial))
        };
        let result = install(
            &dir,
            &live,
            |p| {
                if p >= 1 {
                    live.store(false, Ordering::Release)
                }
            },
            fetch,
        );
        assert_eq!(result, Err(CANCEL));
        assert!(!dir.join(FILE).exists());
        live.store(true, Ordering::Release);
        let mut last = 0;
        install(
            &dir,
            &live,
            |n| {
                assert!(n >= last);
                last = n;
            },
            fetch,
        )
        .unwrap();
        endpoint.join().unwrap();
        assert_eq!(last, 100);
        assert!(!dir.join("weights.partial").exists());
        assert!(verify(&dir.join(FILE), Some(SIZE), SHA).is_ok());
    }
}
