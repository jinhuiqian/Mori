//! The helper runs only on explicit activation. It never closes windows or
//! replays arbitrary command lines from the desktop.
use super::{desktop::Live, *};
use std::sync::atomic::AtomicBool;
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{SystemInformation::*, Threading::GetSystemTimes},
};
const STOP: &str = "已停止，已打开的窗口保留";
const BUSY: &str = "电脑持续高负载，已停止启动剩余应用。";
const MISSING: &str = "未找到应用窗口";
fn running(stop: &AtomicBool) -> Fallible<()> {
    if stop.load(Ordering::Acquire) {
        Err(STOP)
    } else {
        Ok(())
    }
}
fn pause(stop: &AtomicBool, ms: u64) -> Fallible<()> {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        running(stop)?;
        std::thread::sleep(
            end.saturating_duration_since(Instant::now())
                .min(Duration::from_millis(80)),
        );
    }
    running(stop)
}
fn times() -> (u64, u64) {
    unsafe {
        let (mut idle, mut kernel, mut user): (FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        GetSystemTimes(&mut idle, &mut kernel, &mut user);
        let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        (n(idle), n(kernel).saturating_add(n(user)))
    }
}
pub(super) fn busy(cpu: f64, memory: u32, free: u64) -> bool {
    cpu >= 84. || memory >= 89 || free > 0 && free < 768 * 1024 * 1024
}
struct Pacer {
    last: (u64, u64),
    after: Instant,
}
impl Pacer {
    fn pressure(&mut self) -> bool {
        let (idle, total) = times();
        let delta = total.saturating_sub(self.last.1);
        let cpu = if delta == 0 {
            0.
        } else {
            100. - 100. * idle.saturating_sub(self.last.0) as f64 / delta as f64
        };
        self.last = (idle, total);
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = std::mem::size_of_val(&m) as u32;
            GlobalMemoryStatusEx(&mut m);
            busy(cpu, m.dwMemoryLoad, m.ullAvailPhys)
        }
    }
    fn wait(&mut self, stop: &AtomicBool, label: &str, report: &dyn Fn(String)) -> Fallible<()> {
        pause(
            stop,
            self.after
                .saturating_duration_since(Instant::now())
                .as_millis() as u64,
        )?;
        for i in 0..=30 {
            if !self.pressure() {
                report(format!("正在恢复 {label}"));
                return running(stop);
            }
            if i == 0 {
                report("电脑负载较高，稍后继续".into())
            }
            if i == 30 {
                return Err(BUSY);
            }
            pause(stop, 1000)?;
        }
        Err(BUSY)
    }
    fn launched(&mut self) {
        self.after = Instant::now() + Duration::from_millis(1300)
    }
}
fn same_app(item: &Window, w: &Live) -> bool {
    if !item.app_id.is_empty() {
        w.app_id.eq_ignore_ascii_case(&item.app_id)
    } else {
        w.exe.eq_ignore_ascii_case(&item.exe)
    }
}
fn same_folder(expected: &str, actual: &str) -> bool {
    expected.is_empty()
        || (!actual.is_empty()
            && expected
                .trim_end_matches('\\')
                .eq_ignore_ascii_case(actual.trim_end_matches('\\')))
}
fn rank(item: &Window, w: &Live) -> (bool, bool, u64, bool) {
    let b = &w.bounds;
    let sw = b.work_width.max(1);
    let sh = b.work_height.max(1);
    let (x, y, width, height) = desktop::fit(&item.bounds, sw, sh);
    let dx = u64::from(b.left.abs_diff(x)) * 2 + u64::from(b.width.abs_diff(width));
    let dy = u64::from(b.top.abs_diff(y)) * 2 + u64::from(b.height.abs_diff(height));
    let active = item
        .pages
        .get(item.active)
        .is_some_and(|p| browser::matches(&w.caption, &p.title));
    (
        !active,
        !b.display.eq_ignore_ascii_case(&item.bounds.display),
        dx * 10_000 / sw as u64 + dy * 10_000 / sh as u64,
        b.state != item.bounds.state,
    )
}
pub(super) fn candidate<'a>(
    item: &Window,
    windows: &'a [Live],
    used: &HashSet<usize>,
    before: Option<&HashSet<usize>>,
) -> Option<&'a Live> {
    let candidates = windows.iter().filter(|w| {
        same_app(item, w)
            && !used.contains(&w.hwnd)
            && same_folder(&item.folder, &w.folder)
            && (item.pages.is_empty() || !browser::private(&w.caption))
            && match before {
                Some(known) => !known.contains(&w.hwnd),
                None => {
                    item.pages.is_empty()
                        || item
                            .pages
                            .iter()
                            .any(|p| browser::matches(&w.caption, &p.title))
                }
            }
    });
    if before.is_some() && !item.pages.is_empty() && candidates.clone().nth(1).is_some() {
        // A browser may create several session windows at once. Do not
        // restore sensitive URLs to a window selected only by geometry.
        let mut matching = candidates.filter(|w| {
            item.pages
                .iter()
                .any(|p| browser::matches(&w.caption, &p.title))
        });
        let known = matching.next()?;
        return matching.next().is_none().then_some(known);
    }
    candidates.min_by_key(|w| rank(item, w))
}
fn labels(window: &Live, stop: &AtomicBool) -> Vec<String> {
    let hwnd = window.hwnd;
    let pid = window.pid;
    if cfg!(test) || stop.load(Ordering::Acquire) || browser::private(&window.caption) {
        return Vec::new();
    }
    use windows::{
        core::VARIANT,
        Win32::{System::Com::*, UI::Accessibility::*},
    };
    // UI Automation can return after the restore was cancelled. Don't
    // continue retrieving background labels once the wait has ended.
    let lease = Arc::new(());
    let reader = Arc::downgrade(&lease);
    let (tx, rx) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("mori-tab-labels".into())
        .spawn(move || {
            let _com = link::gallery::Apartment::new();
            let scan = || unsafe {
                if reader.strong_count() == 0 {
                    return None;
                }
                let ui: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
                let root = ui
                    .ElementFromHandle(windows::Win32::Foundation::HWND(hwnd as _))
                    .ok()?;
                if root.CurrentProcessId().ok()? as u32 != pid
                    || browser::private(&root.CurrentName().ok()?.to_string())
                {
                    return None;
                }
                let ty = ui
                    .CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &VARIANT::from(UIA_TabItemControlTypeId.0),
                    )
                    .ok()?;
                if reader.strong_count() == 0 {
                    return None;
                }
                let items = root.FindAll(TreeScope_Descendants, &ty).ok()?;
                Some(
                    (0..items.Length().ok()?.min(250))
                        .take_while(|_| reader.strong_count() > 0)
                        .filter_map(|n| {
                            Some(items.GetElement(n).ok()?.CurrentName().ok()?.to_string())
                        })
                        .collect::<Vec<String>>(),
                )
            };
            let _ = tx.send(scan().unwrap_or_default());
        })
        .is_err()
    {
        return vec![];
    }
    let until = Instant::now() + Duration::from_millis(750);
    while !stop.load(Ordering::Acquire) && Instant::now() < until {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(tabs) => return tabs,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Vec::new()
}
// If an unrelated tab is now at the front, use only an unambiguous
// window in the saved slot. Require exact label matches, never a prefix,
// and do not read addresses, history or another browser's windows.
pub(super) fn background_tabs<'a>(
    item: &Window,
    opened: &'a [Live],
    used: &HashSet<usize>,
    read: impl FnOnce(&Live) -> Vec<String>,
) -> Option<(&'a Live, Vec<String>)> {
    if item.pages.is_empty() || browser::root(&item.exe).is_none() {
        return None;
    }
    let mut candidates = opened.iter().filter(|v| {
        if used.contains(&v.hwnd) || !same_app(item, v) || browser::private(&v.caption) {
            return false;
        }
        let (_, different, distance, _) = rank(item, v);
        !different && distance <= 800
    });
    let current = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let desired = item
        .pages
        .iter()
        .map(|p| p.title.trim().to_lowercase())
        .filter(|s| {
            s.chars().count() >= 2
                && !matches!(
                    s.as_str(),
                    "首页"
                        | "主页"
                        | "登录"
                        | "新标签页"
                        | "新建标签页"
                        | "new tab"
                        | "home"
                        | "sign in"
                        | "login"
                )
        })
        .collect::<HashSet<_>>();
    if desired.is_empty() {
        return None;
    }
    let tabs = read(current);
    let mut matched = HashSet::new();
    for label in &tabs {
        let name = label.trim().to_lowercase();
        if desired.contains(&name) {
            matched.insert(name);
        }
    }
    if matched.len() >= 2
        || (item.pages.len() == 1 && matched.iter().any(|m| m.chars().count() >= 8))
    {
        Some((current, tabs))
    } else {
        None
    }
}
pub(super) fn pending<'a>(item: &'a Window, caption: &str, tabs: &[String]) -> Vec<&'a Tab> {
    let mut pages = item
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| browser::host(&p.url).is_some())
        .collect::<Vec<_>>();
    pages.sort_by_key(|(i, _)| *i == item.active);
    let current = pages
        .iter()
        .filter(|(_, p)| browser::matches(caption, &p.title))
        .max_by_key(|(_, p)| p.title.len())
        .map(|(_, p)| p.title.as_str());
    let mut current_seen = false;
    let mut remove = |name: &str| {
        if let Some(i) = pages
            .iter()
            .enumerate()
            .filter(|(_, (_, p))| browser::matches(name, &p.title))
            .max_by_key(|(i, (_, p))| (p.title.len(), std::cmp::Reverse(*i)))
            .map(|(i, _)| i)
        {
            let (_, page) = pages.remove(i);
            return Some(page.title.as_str());
        }
        None
    };
    for name in tabs {
        if let Some(key) = remove(name) {
            current_seen |= Some(key) == current;
        }
    }
    if !current_seen {
        remove(caption);
    }
    pages.into_iter().map(|(_, p)| p).collect()
}
pub(super) fn arguments(item: &Window, links: &[&Tab], new: bool) -> Fallible<Vec<String>> {
    if !desktop::allowed(&item.exe) {
        return Err("程序路径无效");
    }
    let mut args = vec![];
    if browser::root(&item.exe).is_some() {
        if browser::profile(&item.profile) {
            args.push(format!("--profile-directory={}", item.profile))
        }
        if new {
            args.push("--new-window".to_owned())
        }
        for p in links {
            browser::host(&p.url).ok_or(URL)?;
            args.push(p.url.clone())
        }
    } else if desktop::explorer(&item.exe) && !item.folder.is_empty() {
        let dir = Path::new(&item.folder);
        if !dir.is_absolute() || !dir.is_dir() {
            return Err("文件夹已移动或不存在");
        }
        args.push(item.folder.clone());
    }
    Ok(args)
}
fn start(item: &Window, pages: &[&Tab], new: bool) -> Fallible<()> {
    if cfg!(test) {
        return Err("测试模式禁止启动外部程序");
    }
    let args = arguments(item, pages, new)?;
    if browser::root(&item.exe).is_none()
        && item.app_id.contains('!')
        && item
            .app_id
            .chars()
            .all(|c| c.is_alphanumeric() || "._!-".contains(c))
    {
        use crate::data::wide;
        use std::ptr::{null, null_mut};
        let target = wide(&format!(r"shell:AppsFolder\{}", item.app_id));
        let result = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                1,
            )
        };
        if result as isize > 32 {
            return Ok(());
        }
    }
    let exe = Path::new(&item.exe);
    if !documents::regular(exe) {
        return Err("程序已移动或不存在");
    }
    std::process::Command::new(exe)
        .args(args)
        .current_dir(exe.parent().ok_or(MISSING)?)
        .spawn()
        .map(|_| ())
        .map_err(|_| "无法启动程序")
}
fn wait_window(
    item: &Window,
    used: &HashSet<usize>,
    before: &HashSet<usize>,
    stop: &AtomicBool,
) -> Fallible<Option<Live>> {
    for _ in 0..13 {
        pause(stop, 340)?;
        let folder = !item.folder.is_empty();
        // Shell folder enumeration is expensive. Only query paths once a
        // previously unseen Explorer window could be our target.
        let mut opened = desktop::open(false);
        if folder {
            if !opened
                .iter()
                .any(|w| same_app(item, w) && !used.contains(&w.hwnd) && !before.contains(&w.hwnd))
            {
                continue;
            }
            opened = desktop::open(true);
        }
        if let Some(w) = candidate(item, &opened, used, Some(before)) {
            let (hwnd, pid) = (w.hwnd, w.pid);
            pause(stop, 260)?;
            // Never place a closing splash window or an unrelated folder
            // that appeared during the startup delay.
            let ready = desktop::open(folder);
            if let Some(window) = ready.into_iter().find(|v| {
                v.hwnd == hwnd
                    && v.pid == pid
                    && same_app(item, v)
                    && (item.pages.is_empty() || !browser::private(&v.caption))
                    && same_folder(&item.folder, &v.folder)
            }) {
                return Ok(Some(window));
            }
        }
    }
    Ok(None)
}
const TAB_BATCH: usize = 3;

struct Delayed<'a> {
    before: HashSet<usize>,
    unsent: Vec<&'a Tab>,
}

// A cold browser can also restore its own session. Intersect the original
// unsent list with the still-missing page identities. Never send batch one
// twice, including when titles are still loading or two pages have one name.
pub(super) fn unsent_pages<'a>(
    item: &'a Window,
    unsent: &[&'a Tab],
    caption: &str,
    tabs: &[String],
) -> Vec<&'a Tab> {
    let outstanding: HashSet<*const Tab> = unsent.iter().map(|&p| std::ptr::from_ref(p)).collect();
    pending(item, caption, tabs)
        .into_iter()
        .filter(|p| outstanding.contains(&std::ptr::from_ref(*p)))
        .collect()
}

fn continue_pages<'a>(
    item: &'a Window,
    window: &Live,
    mut pages: Vec<&'a Tab>,
    fresh: bool,
    pace: &mut Pacer,
    stop: &AtomicBool,
    report: &dyn Fn(String),
) -> Fallible<()> {
    if pages.is_empty() {
        return Ok(());
    }
    let mut next = 0;
    while next < pages.len() {
        let end = (next + TAB_BATCH).min(pages.len());
        let offset = item.pages.len().saturating_sub(pages.len());
        pace.wait(
            stop,
            &format!("{} · 网页 {}/{}", item.name, offset + end, item.pages.len()),
            report,
        )?;
        let current = desktop::current_browser(window).ok_or(MISSING)?;
        if fresh && next == 0 {
            let tabs = labels(&current, stop);
            running(stop)?;
            pages = unsent_pages(item, &pages, &current.caption, &tabs);
            if pages.is_empty() {
                return Ok(());
            }
            desktop::current_browser(window).ok_or(MISSING)?;
        }
        let end = (next + TAB_BATCH).min(pages.len());
        running(stop)?;
        start(item, &pages[next..end], false)?;
        pace.launched();
        next = end;
    }
    Ok(())
}

fn restore<'a>(
    item: &'a Window,
    stop: &AtomicBool,
    used: &mut HashSet<usize>,
    pace: &mut Pacer,
    report: &dyn Fn(String),
    late: &mut Option<Delayed<'a>>,
) -> Fallible<()> {
    let opened = desktop::open(!item.folder.is_empty());
    let mut target = candidate(item, &opened, used, None).cloned();
    if browser::root(&item.exe).is_some() && !item.pages.is_empty() {
        let tabs = if let Some(current) = target.as_ref() {
            labels(current, stop)
        } else if let Some((current, tabs)) =
            background_tabs(item, &opened, used, |w| labels(w, stop))
        {
            target = Some(current.clone());
            tabs
        } else {
            Vec::new()
        };
        running(stop)?;
        let mut pages = pending(item, target.as_ref().map_or("", |w| &w.caption), &tabs);
        let fresh = target.is_none();
        if fresh && !pages.is_empty() {
            let end = pages.len().min(TAB_BATCH);
            pace.wait(
                stop,
                &format!("{} · 网页 {end}/{}", item.name, pages.len()),
                report,
            )?;
            let windows = desktop::open(false);
            running(stop)?;
            // The browser may already have appeared during the load check.
            if let Some(existing) = candidate(item, &windows, used, None) {
                target = Some(existing.clone());
            } else {
                let before = windows.iter().map(|w| w.hwnd).collect();
                running(stop)?;
                start(item, &pages[..end], true)?;
                pace.launched();
                pages.drain(..end);
                target = wait_window(item, used, &before, stop)?;
                if target.is_none() {
                    *late = Some(Delayed {
                        before,
                        unsent: pages,
                    });
                    return Err(MISSING);
                }
            }
        }
        if let Some(window) = &target {
            continue_pages(item, window, pages, fresh, pace, stop, report)?;
        }
    } else if target.is_none() {
        pace.wait(stop, &item.name, report)?;
        let windows = desktop::open(!item.folder.is_empty());
        target = candidate(item, &windows, used, None).cloned();
        if target.is_none() {
            let before = windows.iter().map(|w| w.hwnd).collect();
            running(stop)?;
            start(item, &[], false)?;
            pace.launched();
            target = wait_window(item, used, &before, stop)?;
            if target.is_none() {
                *late = Some(Delayed {
                    before,
                    unsent: vec![],
                })
            }
        }
    }
    let w = target.ok_or(MISSING)?;
    running(stop)?;
    used.insert(w.hwnd);
    if desktop::place(&w, &item.bounds) {
        Ok(())
    } else {
        Err("已打开，未能还原位置")
    }
}
pub(super) fn run(
    work: &Work,
    stop: &AtomicBool,
    show: &dyn Fn(usize, String),
) -> Fallible<String> {
    let mut pace = Pacer {
        last: times(),
        after: Instant::now() + Duration::from_millis(300),
    };
    let mut used = HashSet::new();
    let mut errors = vec![];
    let mut deferred = vec![];
    for (i, item) in work.items.iter().enumerate() {
        running(stop)?;
        let msg = |body| show(i + 1, body);
        msg(format!("正在恢复 {}", item.name));
        let mut late = None;
        match restore(item, stop, &mut used, &mut pace, &msg, &mut late) {
            Ok(()) => {}
            Err(e) if e == STOP || e == BUSY => return Err(e),
            Err(e) => {
                if let Some(before) = late {
                    deferred.push((item, before))
                } else {
                    errors.push(format!("{} · {e}", item.name))
                }
            }
        }
    }
    // A slow-starting application may obtain its window after later apps.
    // Only reuse handles that did not exist when that launch was requested.
    // All late windows share one short grace period. No second launch
    // is issued for a missing window, and the UI's progress never regresses.
    for turn in 0..6 {
        if deferred.is_empty() || turn > 0 && deferred.iter().all(|(_, d)| d.unsent.is_empty()) {
            break;
        }
        pause(stop, 600)?;
        let now = desktop::open(deferred.iter().any(|(item, _)| !item.folder.is_empty()));
        let mut waiting = vec![];
        for (item, late) in deferred {
            running(stop)?;
            let Some(w) = candidate(item, &now, &used, Some(&late.before)) else {
                waiting.push((item, late));
                continue;
            };
            if !late.unsent.is_empty() {
                let report = |detail| show(work.items.len(), detail);
                match continue_pages(item, w, late.unsent, true, &mut pace, stop, &report) {
                    Ok(()) => {}
                    Err(e) if e == STOP || e == BUSY => return Err(e),
                    Err(e) => {
                        errors.push(format!("{} · {e}", item.name));
                        continue;
                    }
                }
            }
            running(stop)?;
            used.insert(w.hwnd);
            if !desktop::place(w, &item.bounds) {
                errors.push(format!("{} · 未能还原位置", item.name));
            }
        }
        deferred = waiting;
    }
    for (item, _) in deferred {
        errors.push(format!("{} · {MISSING}", item.name))
    }
    running(stop)?;
    Ok(match errors.len() {
        0 => format!("已恢复 {} 个窗口", work.items.len()),
        1 => errors.remove(0),
        n => format!("{}，另有 {} 项未完整恢复", errors[0], n - 1),
    })
}
