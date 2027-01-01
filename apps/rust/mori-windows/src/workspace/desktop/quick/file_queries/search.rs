//! Probe an available Everything server. The private reply window
//! belongs to the short-lived query thread and accepts one matching reply.
use super::{scan::{self, FileRef}, Work};
use super::QueryResult as Result;
use crate::data::wide;
use mori_core::file_search::{decode, expression};
use std::{
    cell::RefCell,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
    UI::WindowsAndMessaging::*,
};

const INVALID: &str = "文件索引返回的结果不完整，请重试。";
const NO_INDEX: &str = "未连接 Everything。";
const BUILDING: &str = "Everything 正在建立索引，请稍后重试。";
const SLOW: &str = "Everything 暂时没有响应，请稍后重试。";
pub(super) const PAGE: usize = 50;
#[derive(Default)]
struct Query {
    offset: usize,
    order: usize,
}
pub(super) fn quick_files(term: &str, offset: usize, work: &Work) -> Result<(usize, Vec<FileRef>)> {
    if offset > u32::MAX as usize || term.trim().is_empty() || term.encode_utf16().count() > 512 {
        return Err(INVALID);
    }
    #[cfg(test)]
    let volumes = Vec::<PathBuf>::new();
    #[cfg(not(test))]
    // Only the root prefix is needed. Do not probe every drive's label, free
    // space and file system for each keystroke.
    let volumes = scan::fixed_drives().collect::<Vec<_>>();
    let roots = volumes
        .iter()
        .filter_map(|v| v.to_str()?.chars().next())
        .collect::<String>();
    let expr = expression(&roots, "", "", term, 0, 0, false).ok_or(INVALID)?;
    decode_files(
        &expr,
        &Query { offset, order: 0 },
        work,
        |path| volumes.iter().any(|v| path.starts_with(v)) && scan::plain_path(path),
    )
}
const SORTS: [u32; 4] = [1, 14, 6, 3];

fn same_page(fields: &[i64], q: &Query) -> bool {
    fields.get(1) == Some(&(q.offset as i64))
        && SORTS
            .get(q.order)
            .is_some_and(|&sort| fields.get(2) == Some(&(sort as i64)))
}
fn same_entry(entry: &[i64], dir: bool, size: u64, modified: i64) -> bool {
    entry.len() == 5
        && entry[2] == i64::from(dir)
        && (dir
            || (entry[3] == i64::MIN || u64::try_from(entry[3]) == Ok(size))
                && (entry[4] == i64::MIN || entry[4] == modified / 10000 - 11_644_473_600_000))
}

fn decode_files(
    expr: &str,
    q: &Query,
    work: &Work,
    allowed: impl Fn(&Path) -> bool,
) -> Result<(usize, Vec<FileRef>)> {
    let bytes = unsafe { request(expr, q, work) }?;
    let mut fields = [0i64; 253];
    let count = decode(&bytes, &mut fields).ok_or(INVALID)? as usize;
    if !same_page(&fields, q) {
        return Err("搜索结果已变化，请重新查询。");
    }
    let mut rows = vec![];
    for entry in fields[3..].chunks_exact(5).take(count) {
        if !work.checkpoint() {
            return Err("搜索已取消。");
        }
        let at = entry[0] as usize;
        let chars = bytes[at..at + entry[1] as usize]
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        let path = PathBuf::from(OsString::from_wide(&chars));
        if !allowed(&path) {
            continue;
        }
        if let Some(file) = FileRef::from_path(path, false) {
            if same_entry(entry, file.dir, file.stamp.size, file.stamp.modified) {
                rows.push(file)
            }
        }
    }
    Ok((fields[0] as usize, rows))
}
struct Receiver {
    server: HWND,
    cookie: usize,
    bytes: RefCell<Option<Vec<u8>>>,
}
unsafe extern "system" fn accept(w: HWND, msg: u32, sender: usize, data: isize) -> isize {
    let ctx = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Receiver;
    if msg == WM_COPYDATA && !ctx.is_null() && data != 0 && sender == (*ctx).server as usize {
        let packet = &*(data as *const COPYDATASTRUCT);
        if packet.dwData == (*ctx).cookie
            && !packet.lpData.is_null()
            && (20..=4194304).contains(&packet.cbData)
        {
            let v = std::slice::from_raw_parts(packet.lpData.cast::<u8>(), packet.cbData as usize);
            let mut slot = (*ctx).bytes.borrow_mut();
            if slot.is_some() {
                return 0;
            }
            *slot = Some(v.to_vec());
            return 1;
        }
        return 0;
    }
    DefWindowProcW(w, msg, sender, data)
}
struct Hidden(HWND);
impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
            DestroyWindow(self.0);
        }
    }
}
pub(in crate::workspace::desktop) fn has_file_index() -> bool {
    if cfg!(test) {
        return false;
    }
    unsafe { servers().into_iter().any(|h| !h.is_null()) }
}
unsafe fn servers() -> [HWND; 2] {
    if cfg!(test) {
        return [null_mut(); 2];
    }
    [
        "EVERYTHING_TASKBAR_NOTIFICATION",
        "EVERYTHING_TASKBAR_NOTIFICATION_(Mori.FileSearch)",
    ]
    .map(|name| FindWindowW(wide(name).as_ptr(), null()))
}
fn probe(sort: u32, mut command: impl FnMut(usize, isize) -> Option<usize>) -> Result<()> {
    let major = command(0, 0).ok_or(SLOW)?;
    if major == 0 || major == 1 && command(1, 0).ok_or(SLOW)? < 4 {
        return Err("需要 Everything 1.4 或更高版本。");
    }
    if command(401, 0).ok_or(SLOW)? == 0 {
        return Err(BUILDING);
    }
    if sort != 1 && command(410, sort as isize).ok_or(SLOW)? == 0 {
        return Err("索引尚未开启此字段的快速排序，请使用名称排序。");
    }
    Ok(())
}
unsafe fn select_server(sort: u32, work: &Work) -> Result<HWND> {
    let mut reason = NO_INDEX;
    for server in servers().into_iter().filter(|s| !s.is_null()) {
        let status = probe(sort, |code, value| {
            if !work.checkpoint() {
                return None;
            }
            let mut result = 0;
            (SendMessageTimeoutW(
                server,
                WM_USER,
                code,
                value,
                SMTO_ABORTIFHUNG,
                700,
                &mut result,
            ) != 0)
                .then_some(result)
        });
        if !work.checkpoint() {
            return Err("搜索已取消。");
        }
        match status {
            Ok(()) => return Ok(server),
            Err(message) => reason = message,
        }
    }
    Err(reason)
}
unsafe fn request(expr: &str, q: &Query, work: &Work) -> Result<Vec<u8>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let sort = *SORTS.get(q.order).ok_or(INVALID)?;
    let server = select_server(sort, work)?;
    let mut answer = 0;
    let class = wide("Mori.Native.FileResults");
    let module = GetModuleHandleW(null());
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        hInstance: module,
        lpszClassName: class.as_ptr(),
        lpfnWndProc: Some(accept),
        ..std::mem::zeroed()
    };
    if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(INVALID);
    }
    let receiver = Receiver {
        server,
        cookie: (NEXT.fetch_add(1, Ordering::Relaxed) % 0x7fff_ffff) + 1,
        bytes: RefCell::new(None),
    };
    let window = Hidden(CreateWindowExW(
        0,
        class.as_ptr(),
        null(),
        0,
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        null_mut(),
        module,
        null(),
    ));
    if window.0.is_null() {
        return Err(INVALID);
    }
    SetWindowLongPtrW(window.0, GWLP_USERDATA, &receiver as *const _ as isize);
    let mut bytes = Vec::with_capacity(32 + expr.len() * 2);
    for v in [
        window.0 as u32,
        receiver.cookie as u32,
        0,
        q.offset as u32,
        PAGE as u32,
        0x54,
        sort,
    ] {
        bytes.extend_from_slice(&v.to_le_bytes())
    }
    for ch in expr.encode_utf16().chain([0]) {
        bytes.extend_from_slice(&ch.to_le_bytes())
    }
    let packet = COPYDATASTRUCT {
        dwData: 18,
        cbData: bytes.len() as u32,
        lpData: bytes.as_mut_ptr().cast(),
    };
    if SendMessageTimeoutW(
        server,
        WM_COPYDATA,
        window.0 as usize,
        &packet as *const _ as isize,
        SMTO_ABORTIFHUNG,
        1200,
        &mut answer,
    ) == 0
        || answer == 0
    {
        return Err("索引暂时不可用，请更换排序或扫描当前位置。");
    }
    let until = Instant::now() + Duration::from_secs(8);
    while work.checkpoint() && Instant::now() < until {
        if let Some(data) = receiver.bytes.take() {
            return Ok(data);
        }
        MsgWaitForMultipleObjects(0, null(), 0, 80, QS_SENDMESSAGE | QS_POSTMESSAGE);
        let mut message = std::mem::zeroed();
        while PeekMessageW(&mut message, window.0, 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
    }
    if !work.checkpoint() {
        return Err("搜索已取消。");
    }
    Err("文件搜索超时，请重试。")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_checks_query_version_readiness_and_requested_sort() {
        assert!(probe(1, |code, _| Some(if code == 1 { 3 } else { 1 })).is_err());
        assert!(probe(1, |code, _| Some(if code == 401 { 0 } else { 2 })).is_err());
        assert!(probe(1, |_, _| None).is_err());
        let answer = |cmd, sort| {
            Some(match cmd {
                0 => 1,
                1 => 4,
                401 => 1,
                410 if sort == 6 => 1,
                _ => 0,
            })
        };
        assert!(probe(6, answer).is_ok());
        assert!(probe(14, answer).is_err());
        assert!(probe(1, answer).is_ok());
    }
    #[test]
    fn reply_matches_page_order_and_current_file() {
        let q = Query {
            order: 2,
            offset: 50,
        };
        assert!(same_page(&[100, 50, 6], &q));
        assert!(!same_page(&[100, 50, 1], &q));
        assert!(!same_page(&[100, 0, 6], &q));
        let row = [0, 0, 0, 21, 1200];
        let stamp = 116444736012000000;
        assert!(same_entry(&row, false, 21, stamp));
        assert!(!same_entry(&row, true, 21, stamp));
        assert!(!same_entry(&row, false, 22, stamp));
        assert!(!same_entry(&row, false, 21, stamp + 10000));
        assert!(same_entry(&[0, 0, 0, i64::MIN, i64::MIN], false, 22, stamp));
    }
}
