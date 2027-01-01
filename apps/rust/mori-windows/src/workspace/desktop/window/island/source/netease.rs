//! NetEase fallback for media sessions that expose no queue or repeat API.
//! Resolve a unique player and a unique accessible row. Never activate the
//! top-level window, move the pointer or type into the foreground application.
use super::*;
use mori_island::desktop::Song;
use windows::core::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows_sys::Win32::System::Threading::*;
type Element = IUIAutomationElement;
fn same(label: &str, title: &str, artist: &str) -> bool {
    let name = label
        .strip_prefix("pause ")
        .or_else(|| label.strip_prefix("play "))
        .unwrap_or(label);
    let Some(tail) = name.strip_prefix(title) else {
        return false;
    };
    if !tail.starts_with([' ', '(', '（']) || artist.trim().is_empty() {
        return false;
    }
    let clean = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    clean(tail).contains(&clean(artist))
}
fn mode(name: &str) -> u8 {
    match name {
        "loop" | "列表循环" => 1,
        "singleloop" | "单曲循环" => 2,
        "shuffle" | "随机播放" => 3,
        "order" | "顺序播放" => 4,
        "heartbeat" | "心动模式" => 5,
        _ => 0,
    }
}
unsafe fn owner(w: HWND) -> u32 {
    let mut pid = 0;
    GetWindowThreadProcessId(w, &mut pid);
    pid
}
struct Child<'a> {
    class: &'a str,
    pid: u32,
    point: Option<POINT>,
    found: HWND,
}
unsafe extern "system" fn locate(w: HWND, lp: isize) -> i32 {
    let search = &mut *(lp as *mut Child);
    let mut name = [0; 128];
    let n = GetClassNameW(w, name.as_mut_ptr(), 128);
    if n > 0
        && name[..n as usize]
            .iter()
            .copied()
            .eq(search.class.encode_utf16())
        && owner(w) == search.pid
    {
        if let Some(pt) = search.point {
            let mut r = zeroed();
            if GetWindowRect(w, &mut r) == 0 || PtInRect(&r, pt) == 0 {
                return 1;
            }
        }
        search.found = w;
        return 0;
    }
    1
}
unsafe fn child(root: HWND, class: &str, point: Option<POINT>) -> HWND {
    let mut search = Child {
        class,
        pid: owner(root),
        point,
        found: null_mut(),
    };
    EnumChildWindows(root, Some(locate), (&mut search as *mut Child) as isize);
    search.found
}
const LAYOUT: u32 =
    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSENDCHANGING;
struct Window {
    main: HWND,
    view: HWND,
    pid: u32,
    restore: Option<(i32, i32, i32, i32)>,
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if let Some((w, h, old_w, old_h)) = self.restore {
                let mut r: RECT = zeroed();
                if IsChild(self.main, self.view) != 0
                    && owner(self.view) == self.pid
                    && (IsIconic(self.main) != 0 || IsWindowVisible(self.main) == 0)
                    && GetWindowRect(self.view, &mut r) != 0
                    && r.right - r.left == w
                    && r.bottom - r.top == h
                {
                    SetWindowPos(self.view, null_mut(), 0, 0, old_w, old_h, LAYOUT);
                }
            }
        }
    }
}
// Playback sampling and queue commands must agree on the owner. Sampling
// never shows, resizes or activates the player.
unsafe fn verified_player() -> Option<(HWND, u32)> {
    let main = FindWindowW(windows_sys::core::w!("OrpheusBrowserHost"), null());
    if main.is_null() {
        return None;
    }
    let pid = owner(main);
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process.is_null() {
        return None;
    }
    let mut buf = [0; 1024];
    let mut count = buf.len() as u32;
    let valid = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut count);
    CloseHandle(process);
    if valid == 0
        || !String::from_utf16_lossy(&buf[..count as usize])
            .to_ascii_lowercase()
            .ends_with("\\cloudmusic.exe")
        || owner(main) != pid
    {
        return None;
    }
    Some((main, pid))
}
pub(super) fn player_pid() -> u32 {
    unsafe { verified_player().map_or(0, |(_, pid)| pid) }
}
impl Window {
    unsafe fn find() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let (main, pid) = verified_player()?;
        if IsWindowEnabled(main) == 0 || IsHungAppWindow(main) != 0 {
            return None;
        }
        let mut this = Self {
            main,
            view: main,
            pid,
            restore: None,
        };
        if IsIconic(main) != 0 || IsWindowVisible(main) == 0 {
            let view = child(main, "Chrome_WidgetWin_0", None);
            if !view.is_null() {
                this.view = view;
                let mut rect: RECT = zeroed();
                if GetWindowRect(view, &mut rect) == 0 {
                    return None;
                }
                if IsRectEmpty(&rect) != 0 {
                    let mut place: WINDOWPLACEMENT = zeroed();
                    place.length = size_of::<WINDOWPLACEMENT>() as u32;
                    if GetWindowPlacement(main, &mut place) == 0 {
                        return None;
                    }
                    let bounds = place.rcNormalPosition;
                    let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
                    if !(360..=8192).contains(&w)
                        || !(200..=8192).contains(&h)
                        || IsChild(main, view) == 0
                        || IsIconic(main) == 0 && IsWindowVisible(main) != 0
                        || SetWindowPos(view, null_mut(), 0, 0, w, h, LAYOUT) == 0
                    {
                        return None;
                    }
                    this.restore = Some((w, h, rect.right - rect.left, rect.bottom - rect.top));
                }
            }
        }
        Some(this)
    }
    unsafe fn press(&self, el: &Element, double: bool) -> bool {
        if owner(self.main) != self.pid
            || owner(self.view) != self.pid
            || el.CurrentProcessId().ok() != Some(self.pid as i32)
        {
            return false;
        }
        let Ok(b) = el.CurrentBoundingRectangle() else {
            return false;
        };
        if b.right <= b.left || b.bottom <= b.top {
            return false;
        }
        let mut pt = POINT {
            x: b.left + ((b.right - b.left) / 2).min(80),
            y: b.top + (b.bottom - b.top) / 2,
        };
        let render = child(self.main, "Chrome_RenderWidgetHostHWND", Some(pt));
        if render.is_null() || ScreenToClient(render, &mut pt) == 0 || pt.x < 0 || pt.y < 0 {
            return false;
        }
        let lp = pt.x as isize | (pt.y as isize) << 16;
        let post = |msg| PostMessageW(render, msg, usize::from(msg != WM_LBUTTONUP), lp) != 0;
        post(WM_LBUTTONDOWN)
            && post(WM_LBUTTONUP)
            && (!double || post(WM_LBUTTONDBLCLK) && post(WM_LBUTTONUP))
    }
}
unsafe fn find(
    ui: &IUIAutomation,
    root: &Element,
    label: &str,
    kind: UIA_CONTROLTYPE_ID,
) -> Option<Element> {
    let text = ui
        .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(label))
        .ok()?;
    let ty = ui
        .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
        .ok()?;
    let both = ui.CreateAndCondition(&text, &ty).ok()?;
    root.FindFirst(TreeScope_Descendants, &both).ok()
}
unsafe fn button(ui: &IUIAutomation, root: &Element) -> Option<(Element, u8)> {
    let ty = ui
        .CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_ButtonControlTypeId.0),
        )
        .ok()?;
    let buttons = root.FindAll(TreeScope_Descendants, &ty).ok()?;
    for i in 0..buttons.Length().ok()?.min(256) {
        let v = buttons.GetElement(i).ok()?;
        let n = mode(&v.CurrentName().unwrap_or_default().to_string());
        if n != 0 {
            return Some((v, n));
        }
    }
    None
}
unsafe fn grid(ui: &IUIAutomation, root: &Element) -> Option<Element> {
    let heading = find(ui, root, "播放列表", UIA_TextControlTypeId)?;
    let p = ui
        .ControlViewWalker()
        .ok()?
        .GetParentElement(&heading)
        .ok()?;
    find(ui, &p, "grid", UIA_TableControlTypeId)
}
unsafe fn row(ui: &IUIAutomation, table: &Element, target: &Song) -> Option<Element> {
    let title = String::from_utf16_lossy(&target.title);
    let artist = String::from_utf16_lossy(&target.artist);
    let children = table
        .FindAll(TreeScope_Children, &ui.CreateTrueCondition().ok()?)
        .ok()?;
    let mut matched = None;
    for i in 0..children.Length().ok()?.min(400) {
        let v = children.GetElement(i).ok()?;
        if same(
            &v.CurrentName().unwrap_or_default().to_string(),
            &title,
            &artist,
        ) {
            if matched.is_some() {
                return None;
            }
            matched = Some(v);
        }
    }
    matched
}
fn queue_percent(index: i32, count: i32) -> Option<f64> {
    (count > 1 && (0..count).contains(&index)).then(|| 100. * index as f64 / (count - 1) as f64)
}
fn inside_grid(grid: (i32, i32, i32, i32), item: (i32, i32, i32, i32)) -> bool {
    let (l, t, r, b) = item;
    r > l && b > t && l >= grid.0 && r <= grid.2 && t >= grid.1 && b <= grid.3
}
unsafe fn visible(table: &Element, item: &Element) -> bool {
    let (Ok(g), Ok(v)) = (
        table.CurrentBoundingRectangle(),
        item.CurrentBoundingRectangle(),
    ) else {
        return false;
    };
    item.CurrentIsOffscreen().is_ok_and(|v| !v.as_bool())
        && inside_grid(
            (g.left, g.top, g.right, g.bottom),
            (v.left, v.top, v.right, v.bottom),
        )
}

unsafe fn scroll_owner(
    ui: &IUIAutomation,
    table: &Element,
) -> Option<(IUIAutomationScrollPattern, f64)> {
    let walker = ui.ControlViewWalker().ok()?;
    let mut el = table.clone();
    for _ in 0..5 {
        if let Ok(scroll) =
            el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
        {
            if scroll
                .CurrentVerticallyScrollable()
                .is_ok_and(|v| v.as_bool())
            {
                let original = scroll.CurrentVerticalScrollPercent().ok()?;
                if (0.0..=100.0).contains(&original) {
                    return Some((scroll, original));
                }
            }
        }
        el = walker.GetParentElement(&el).ok()?;
    }
    None
}

// Chromium recycles grid nodes as it scrolls. Indices are only hints for
// materialization. Never click an old node or a calculated row coordinate.
unsafe fn choose(
    ui: &IUIAutomation,
    window: &Window,
    root: &Element,
    song: &Song,
    valid: &impl Fn() -> bool,
) -> Option<u8> {
    let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
    let mut table = grid(ui, root)?;
    let mut target = row(ui, &table, song);
    for _ in 0..3 {
        if target.is_some() || !valid() {
            break;
        }
        pause(45);
        table = grid(ui, root)?;
        target = row(ui, &table, song);
    }
    let scroll = scroll_owner(ui, &table);
    let result = (|| {
        if target.is_none() && valid() {
            let pct = queue_percent(song.index, song.queue_count)?;
            if let Ok(pattern) =
                table.GetCurrentPatternAs::<IUIAutomationGridPattern>(UIA_GridPatternId)
            {
                if pattern.CurrentRowCount().ok() == Some(song.queue_count) {
                    if let Ok(cell) = pattern.GetItem(song.index, 0) {
                        if same(
                            &cell.CurrentName().unwrap_or_default().to_string(),
                            &String::from_utf16_lossy(&song.title),
                            &String::from_utf16_lossy(&song.artist),
                        ) {
                            target = Some(cell)
                        }
                    }
                }
            }
            if target.is_none() {
                let (container, _) = scroll.as_ref()?;
                for step in 0..4 {
                    if !valid() {
                        return None;
                    }
                    match step {
                        0 => container.SetScrollPercent(-1., pct),
                        1 => container.Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeIncrement),
                        _ => container.Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeDecrement),
                    }
                    .ok()?;
                    pause(if step == 0 { 85 } else { 55 });
                    table = grid(ui, root)?;
                    target = row(ui, &table, song);
                    if target.is_some() {
                        break;
                    }
                }
            }
        }
        let found = target?;
        if !valid() {
            return None;
        }
        if !visible(&table, &found) {
            found
                .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                .ok()?
                .ScrollIntoView()
                .ok()?;
            pause(65);
        }
        let latest = grid(ui, root)?;
        let actual = row(ui, &latest, song)?;
        if !visible(&latest, &actual) || !valid() || !window.press(&actual, true) {
            return None;
        }
        pause(110);
        Some(0)
    })();
    if result.is_none() {
        if let Some((scroll, old)) = scroll {
            let _ = scroll.SetScrollPercent(-1., old);
        }
    }
    result
}

pub(super) fn command(track: Option<&Song>, valid: impl Fn() -> bool) -> Option<u8> {
    unsafe {
        if !valid() {
            return None;
        }
        let window = Window::find()?;
        let ui: IUIAutomation = windows::Win32::System::Com::CoCreateInstance(
            &CUIAutomation,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )
        .ok()?;
        if let Ok(v) = ui.cast::<IUIAutomation2>() {
            let _ = v.SetConnectionTimeout(180);
            let _ = v.SetTransactionTimeout(240);
        }
        let root = ui
            .ElementFromHandle(windows::Win32::Foundation::HWND(window.view))
            .ok()?;
        let pause = || std::thread::sleep(Duration::from_millis(65));
        if window.restore.is_some() {
            pause()
        }
        let Some(song) = track else {
            let (el, old) = button(&ui, &root)?;
            if !valid() || !window.press(&el, false) {
                return None;
            }
            for _ in 0..12 {
                pause();
                if let Some((_, n)) = button(&ui, &root) {
                    if n != old {
                        return Some(n);
                    }
                }
            }
            return None;
        };
        let mut table = grid(&ui, &root);
        let opened = table.is_none();
        let toggle = || {
            find(&ui, &root, "playlist", UIA_MenuItemControlTypeId)
                .is_some_and(|b| window.press(&b, false))
        };
        if opened {
            if !valid() || !toggle() {
                return None;
            }
            for _ in 0..10 {
                pause();
                table = grid(&ui, &root);
                if table.is_some() {
                    break;
                }
            }
        }
        let played = table.and_then(|_| choose(&ui, &window, &root, song, &valid));
        if opened && grid(&ui, &root).is_some() {
            toggle();
            pause()
        }
        played
    }
}
#[test]
fn player_rows_match_artist_and_exact_title() {
    assert!(same("play 归途  林音 / 杨柳", "归途", "林音/杨柳"));
    assert!(!same("归途2 林音", "归途", "林音"));
    assert!(!same("归途 王平", "归途", "林音"));
    assert_eq!(mode("singleloop"), 2);
}
#[test]
fn virtual_queue_seeks_only_valid_rows_and_rechecks_visibility() {
    assert_eq!(queue_percent(0, 300), Some(0.));
    assert_eq!(queue_percent(299, 300), Some(100.));
    assert_eq!(queue_percent(50, 101), Some(50.));
    assert_eq!(queue_percent(-1, 300), None);
    assert_eq!(queue_percent(300, 300), None);
    assert_eq!(queue_percent(0, 1), None);
    let bounds = (-800, -700, -300, -250);
    assert!(inside_grid(bounds, (-796, -600, -308, -566)));
    assert!(!inside_grid(bounds, (-796, -257, -308, -224)));
    assert!(!inside_grid(bounds, (-796, -800, -308, -759)));
}
