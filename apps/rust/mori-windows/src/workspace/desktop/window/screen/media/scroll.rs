//! A long capture is tied to one window, one child and fixed screen
//! coordinates. The first questionable match ends the sequence.
use super::*;
use crate::capture::stitch::*;
const ROW: usize = 120;
fn sample(bytes: &[u8], size: Size) -> Option<Vec<u8>> {
    let mut out = vec![0; size.h as usize * ROW];
    for i in (0..size.h).step_by(512) {
        if unsafe {
            mori_scroll_sample_v1(
                bytes.as_ptr(),
                bytes.len(),
                size.w,
                i,
                512.min(size.h - i),
                out.as_mut_ptr(),
                out.len(),
            )
        } != 0
        {
            return None;
        }
    }
    Some(out)
}
fn make_opaque(bytes: &mut [u8]) {
    for px in bytes.chunks_exact_mut(4) {
        px[3] = 255;
    }
}
fn align(old: &[u8], new: &[u8], fixed: Option<(usize, usize)>) -> Option<(usize, usize, usize)> {
    if old.len() != new.len() || old.len() % ROW != 0 {
        return None;
    }
    let h = old.len() / ROW;
    if h < 120 {
        return None;
    }
    let difference = |i: usize| {
        old[i * ROW..(i + 1) * ROW]
            .iter()
            .zip(&new[i * ROW..])
            .map(|(a, b)| a.abs_diff(*b) as usize)
            .sum::<usize>()
    };
    let (head, foot) = fixed.unwrap_or_else(|| {
        let edge = |from_top| {
            let n = (0..h / 4)
                .take_while(|&i| difference(if from_top { i } else { h - 1 - i }) < ROW / 2)
                .count();
            if n >= 3 {
                n
            } else {
                0
            }
        };
        (edge(true), edge(false))
    });
    if foot > 0 && (h - foot..h).map(difference).sum::<usize>() > foot * 2 * ROW {
        return None;
    }
    let maximum = (h - head - foot) * 7 / 10;
    let mut results = vec![];
    for first in (1..=maximum).step_by(32) {
        let count = (maximum + 1 - first).min(32);
        let mut scores = [0.; 32];
        if unsafe {
            mori_scroll_scores_v1(
                old.as_ptr(),
                new.as_ptr(),
                old.len(),
                head as i32,
                foot as i32,
                first as i32,
                count as i32,
                scores.as_mut_ptr(),
                32,
            )
        } != 0
        {
            return None;
        }
        results.extend(
            scores[..count]
                .iter()
                .enumerate()
                .filter(|(_, v)| **v >= 0.)
                .map(|(k, &s)| (first + k, s)),
        );
    }
    let &(shift, best) = results.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
    if best > 3.
        || results
            .iter()
            .any(|(i, v)| i.abs_diff(shift) > 2 && *v < best + 0.8)
    {
        return None;
    }
    Some((shift, head, foot))
}
struct Join {
    image: Image,
    prev: StabilitySample,
    rows: Vec<u8>,
    fixed: Option<(usize, usize)>,
    size: Size,
}
impl Join {
    fn new(at: Point, size: Size, mut first: Vec<u8>) -> Option<Self> {
        if size.w < 1
            || size.h < 120
            || size.h > 16000
            || size.w > 32768
            || first.len() != size.w as usize * size.h as usize * 4
        {
            return None;
        }
        if first.len() > 64_000_000 * 4 {
            return None;
        }
        let rows = sample(&first, size)?;
        let mut prev = StabilitySample::default();
        prev.update(&first);
        make_opaque(&mut first);
        Some(Self {
            image: Image {
                at,
                size,
                bits: first,
            },
            prev,
            rows,
            fixed: None,
            size,
        })
    }
    fn append(&mut self, next: &[u8]) -> Option<bool> {
        if next.len() != self.size.w as usize * self.size.h as usize * 4 {
            return None;
        }
        if self.prev.matches(next) {
            return Some(false);
        }
        let rows = sample(next, self.size)?;
        let (shift, head, foot) = align(&self.rows, &rows, self.fixed)?;
        let height = self.image.size.h as usize + shift;
        if height > 16000 || height * self.size.w as usize > 64_000_000 {
            return None;
        }
        let stride = self.size.w as usize * 4;
        let bits = &mut self.image.bits;
        let keep = bits.len() - foot * stride;
        let total = height * stride;
        if total > bits.capacity() {
            // Bound unused capacity on tall images without reallocating each step.
            let spare = (stride * shift).max(bits.len() / 4).min(12 * 1024 * 1024);
            let goal = (total + spare).min(64_000_000 * 4);
            bits.try_reserve_exact(goal - bits.len()).ok()?;
        }
        bits.truncate(keep);
        bits.extend_from_slice(&next[(self.size.h as usize - foot - shift) * stride..]);
        make_opaque(&mut bits[keep..]);
        self.image.size.h = height as i32;
        self.prev.update(next);
        self.rows = rows;
        self.fixed = Some((head, foot));
        Some(true)
    }
}
struct Source {
    root: HWND,
    child: HWND,
    pid: u32,
    tid: u32,
    bounds: RECT,
    at: Point,
    size: Size,
}
impl Source {
    unsafe fn open(at: Point, size: Size) -> Option<Self> {
        let pt = POINT {
            x: at.x + size.w / 2,
            y: at.y + size.h / 2,
        };
        let child = WindowFromPoint(pt);
        let root = GetAncestor(child, GA_ROOT);
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(root, &mut pid);
        let mut b: RECT = zeroed();
        let mut class = [0; 64];
        let len = GetClassNameW(root, class.as_mut_ptr(), 64);
        if tid == 0
            || len == 0
            || GetWindowRect(root, &mut b) == 0
            || at.x < b.left
            || at.y < b.top
            || at.x + size.w > b.right
            || at.y + size.h > b.bottom
            || matches!(
                String::from_utf16_lossy(&class[..len as usize]).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd"
            )
        {
            return None;
        }
        let src = Self {
            root,
            child,
            pid,
            tid,
            bounds: b,
            at,
            size,
        };
        src.valid().then_some(src)
    }
    unsafe fn valid(&self) -> bool {
        let mut pid = 0;
        let mut b = zeroed();
        if GetForegroundWindow() != self.root
            || IsIconic(self.root) != 0
            || GetAncestor(self.child, GA_ROOT) != self.root
            || GetWindowThreadProcessId(self.root, &mut pid) != self.tid
            || pid != self.pid
            || GetWindowRect(self.root, &mut b) == 0
            || EqualRect(&self.bounds, &b) == 0
        {
            return false;
        }
        for i in 1..=3 {
            for j in 1..=3 {
                let pt = POINT {
                    x: self.at.x + self.size.w * i / 4,
                    y: self.at.y + self.size.h * j / 4,
                };
                if GetAncestor(WindowFromPoint(pt), GA_ROOT) != self.root {
                    return false;
                }
            }
        }
        true
    }
    unsafe fn wheel(&self) -> bool {
        if !self.valid()
            || [VK_CONTROL, VK_SHIFT, VK_MENU]
                .iter()
                .any(|v| GetAsyncKeyState(*v as i32) < 0)
        {
            return false;
        }
        let xy = (self.at.x + self.size.w / 2) as u16 as usize
            | ((self.at.y + self.size.h / 2) as u16 as usize) << 16;
        SendMessageTimeoutW(
            self.child,
            WM_MOUSEWHEEL,
            (-120i16 as u16 as usize) << 16,
            xy as isize,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            200,
            null_mut(),
        ) != 0
    }
}
unsafe fn read_frame<'a>(src: &Source, shared: &Shared, grab: &'a mut Grab) -> Option<&'a [u8]> {
    if shared.end() || !src.valid() {
        return None;
    }
    let bits = grab.read(false, false)?;
    (!shared.end() && src.valid()).then_some(bits)
}
pub(super) unsafe fn run(
    at: Point,
    size: Size,
    shared: &Shared,
    handle: HWND,
) -> Result<Completed, &'static str> {
    let src = Source::open(at, size).ok_or("请在同一个可滚动窗口内框选。")?;
    let mut grab = Grab::new(at, size)?;
    let first = read_frame(&src, shared, &mut grab).ok_or(FAILED)?;
    let mut join = Join::new(at, size, first.to_vec()).ok_or(FAILED)?;
    let mut previous = StabilitySample::default();
    let publish = |join: &Join, keep: i32| {
        if !shared.end()
            && shared
                .preview
                .lock()
                .is_ok_and(|mut thumb| thumb.extend(&join.image, keep))
        {
            PostMessageW(handle, preview::UPDATED, 0, 0);
        }
    };
    publish(&join, 0);
    let start = Instant::now();
    let mut still = 0;
    let mut reason = None;
    'capture: while !shared.end() && start.elapsed() < Duration::from_secs(90) {
        if !src.wheel() {
            reason = Some("原窗口或选区已变化，已保留长图。");
            break;
        }
        shared.wait(250);
        let Some(probe) = read_frame(&src, shared, &mut grab) else {
            if !shared.end() {
                reason = Some("原窗口或选区已变化，已保留长图。");
            }
            break;
        };
        previous.update(probe);
        for _ in 0..12 {
            shared.wait(100);
            let Some(frame) = read_frame(&src, shared, &mut grab) else {
                if !shared.end() {
                    reason = Some("原窗口或选区已变化，已保留长图。");
                }
                break 'capture;
            };
            if !previous.matches(frame) {
                previous.update(frame);
                continue;
            }
            let previous_height = join.image.size.h;
            match join.append(frame) {
                Some(true) => {
                    still = 0;
                    let footer = join.fixed.map_or(0, |(_, foot)| foot as i32);
                    publish(&join, previous_height - footer)
                }
                Some(false) => {
                    still += 1;
                    if still == 3 {
                        if join.image.size.h == size.h {
                            reason = Some("页面没有滚动，已保留当前画面。");
                        }
                        break 'capture;
                    }
                    shared.wait(500)
                }
                None => {
                    reason = Some("下一屏无法可靠拼接，已保留长图。");
                    break 'capture;
                }
            }
            continue 'capture;
        }
        reason = Some("画面持续变化，已保留长图。");
        break;
    }
    if shared.state() == CANCEL {
        return Ok(Completed::Cancelled);
    }
    if reason.is_none() && start.elapsed() >= Duration::from_secs(90) {
        reason = Some("已达到本次时长上限，已保留长图。");
    }
    Ok(Completed::Long(join.image, reason))
}
#[test]
fn stitch_keeps_fixed_edges_once_and_rejects_changes() {
    let size = Size { w: 160, h: 240 };
    let frame = |shift: usize| {
        let mut v = vec![];
        for y in 0..240 {
            let index = if (14..225).contains(&y) {
                y + shift
            } else {
                600 + y
            };
            for x in 0..160 {
                let a = (((index * 277 + x * 139) ^ ((x + index) * 677)) % 251) as u8;
                v.extend([a, a.wrapping_mul(37), a.wrapping_mul(11), 255])
            }
        }
        v
    };
    let mut first = frame(0);
    for px in first.chunks_exact_mut(4) {
        px[3] = 0;
    }
    let mut j = Join::new(Point::default(), size, first).unwrap();
    assert_eq!(j.append(&frame(0)), Some(false));
    assert_eq!(j.append(&frame(67)), Some(true));
    let mut last = frame(134);
    for pixel in last.chunks_exact_mut(4) {
        pixel[3] = 0;
    }
    assert_eq!(j.append(&last), Some(true));
    assert!(j.image.bits.chunks_exact(4).all(|p| p[3] == 255));
    assert_eq!(j.fixed, Some((14, 15)));
    assert_eq!(j.image.size.h, 374);
    assert_eq!(j.append(&vec![128; 160 * 240 * 4]), None);
    assert_eq!(j.image.bits.len(), 160 * 374 * 4);
    assert_eq!(&j.image.bits[359 * 640..], &frame(0)[225 * 640..]);
}
