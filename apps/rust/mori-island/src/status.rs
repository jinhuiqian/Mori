//! Status panel. Real device operations stay in the session controller.
//! Only display captions, capabilities, values and existing hit rectangles
//! are borrowed while drawing. Bluetooth addresses never cross this boundary.
use crate::panel_draw::*;
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Device {
    pub(crate) name: Text,
    pub(crate) action: Text,
    pub(crate) kind: i32,
    pub(crate) battery: i32,
    pub(crate) present: bool,
    pub(crate) header: bool,
    pub(crate) connected: bool,
    pub(crate) removable: bool,
    pub(crate) confirm: bool,
    pub(crate) peripheral: bool,
    pub(crate) disconnect: bool,
    pub(crate) actionable: bool,
    pub(crate) pending: bool,
    pub(crate) error: bool,
    pub(crate) nearby: bool,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Endpoint {
    pub(crate) area: R,
    pub(crate) name: Text,
    pub(crate) selected: bool,
    pub(crate) group: bool,
}
#[repr(C)]
pub struct Status {
    // Retain the fixed C layout used by existing consumers.
    pub(crate) reserved: [i32; 6],
    pub(crate) total: i32,
    pub(crate) columns: i32,
    pub(crate) visible: i32,
    pub(crate) row: i32,
    pub(crate) picker: i32,
    pub(crate) first: i32,
    pub(crate) choices: i32,
    pub(crate) endpoint_rows: i32,
    pub(crate) bluetooth_on: bool,
    pub(crate) busy: bool,
    pub(crate) ready: bool,
    pub(crate) expanded: bool,
    pub(crate) discover: bool,
    pub(crate) scanning: bool,
    pub(crate) removing: bool,
    pub(crate) retry: bool,
    pub(crate) bluetooth: Text,
    pub(crate) error: Text,
    pub(crate) note: Text,
    pub(crate) search: Text,
    pub(crate) output: Text,
    pub(crate) input: Text,
    pub(crate) home: R,
    pub(crate) exit: R,
    pub(crate) search_box: R,
    pub(crate) speaker: R,
    pub(crate) microphone: R,
    pub(crate) devices: [Device; 12],
    pub(crate) endpoints: [Endpoint; 6],
}

const _: () = {
    assert!(std::mem::size_of::<Device>() == 56 && std::mem::size_of::<Endpoint>() == 40);
    assert!(std::mem::offset_of!(Status, bluetooth) == 64);
    assert!(std::mem::offset_of!(Status, devices) == 240);
    assert!(std::mem::size_of::<Status>() == 1152);
};

const MINT: u32 = 0xff6de7c2;
const BLUE: u32 = 0xff86c2ff;
const INK: u32 = 0xffe8ebf4;
const MUTED: u32 = 0xffafb8c9;
const SCROLL: u32 = 0x9bc6d0e2;
pub(crate) const PITCH: i32 = 44;
pub(crate) const FIXED: i32 = 170;
pub(crate) const MIN_HEIGHT: i32 = FIXED + PITCH;

/// All coordinates below are logical. The panel grows upwards
/// from the taskbar; its two sound controls stay at the same height.
#[derive(Clone, Copy)]
pub(crate) struct Geometry {
    w: f32,
    h: f32,
    k: f32,
}
impl Geometry {
    pub fn new(w: f32, h: f32) -> Self {
        Self {
            w,
            h,
            k: (h / MIN_HEIGHT as f32).clamp(0.4, 1.),
        }
    }
    pub fn home(self) -> R {
        let left = (self.w * 0.61).round();
        r(
            left,
            self.h - 102. * self.k,
            self.w - left - 14.,
            88. * self.k,
        )
    }
    pub fn exit(self) -> R {
        r(self.w - 78., 5. * self.k, 66., 36. * self.k)
    }
    pub fn search(self) -> R {
        let width = if self.w < 376. { 92. } else { 106. };
        r(self.w - 92. - width, 8. * self.k, width, 30. * self.k)
    }
    pub fn audio(self, input: bool) -> R {
        let home = self.home();
        r(
            14.,
            home.y + if input { 47. * self.k } else { 0. },
            home.x - 23.,
            41. * self.k,
        )
    }
    pub fn row(self, i: usize) -> R {
        r(
            13.,
            (50. + i as f32 * PITCH as f32) * self.k,
            self.w - 26.,
            42. * self.k,
        )
    }
    pub fn menu(self, i: usize) -> R {
        let b = self.row(i);
        r(b.end() - 34., b.y, 34., b.h)
    }
    pub fn link(self, i: usize, remove: bool) -> R {
        let b = self.row(i);
        r(b.x, b.y, b.w - if remove { 38. } else { 0. }, b.h)
    }
    pub fn confirm(self, i: usize) -> R {
        let b = self.row(i);
        let width = if self.w < 366. { 88. } else { 118. };
        r(b.end() - width - 64., b.y, width, b.h)
    }
    pub fn cancel(self, i: usize) -> R {
        let b = self.row(i);
        r(b.end() - 59., b.y, 59., b.h)
    }
    pub fn header(self) -> R {
        r(16., 5. * self.k, self.w - 32., 36. * self.k)
    }
    pub fn scroll_thumb(self, total: usize, shown: usize, offset: usize) -> Option<R> {
        if shown == 0 || total <= shown {
            return None;
        }
        let rows = self.rows(shown.min(6));
        let len = (rows.h * shown as f32 / total as f32).max(16.).min(rows.h);
        let top =
            rows.y + (rows.h - len) * offset.min(total - shown) as f32 / (total - shown) as f32;
        Some(r(self.w - 8., top, 3., len))
    }
    pub fn rows(self, visible: usize) -> R {
        let b = self.row(0);
        r(
            b.x,
            b.y,
            b.w,
            ((visible.max(1) as f32 * PITCH as f32) - 2.) * self.k,
        )
    }
}

fn chevron(g: &Graphics, x: f32, y: f32, up: bool, color: u32) -> Option<()> {
    let s = if up { 1. } else { -1. };
    g.lines(
        &Stroke::pen(color, 1.5)?.caps().joins(),
        [
            (x - 3.5, y + 1.7 * s),
            (x, y - 1.7 * s),
            (x + 3.5, y + 1.7 * s),
        ],
    );
    Some(())
}
fn microphone(g: &Graphics, x: f32, y: f32, ink: u32) -> Option<()> {
    let pen = Stroke::pen(ink, 1.6)?.caps();
    g.outline(&pen, r(x - 2.6, y - 7., 5.2, 9.4), 2.55)?;
    g.arc(&pen, r(x - 5.4, y - 5.4, 10.8, 10.8), 0., 180.);
    g.line(&pen, x, y + 5.4, x, y + 8.);
    Some(())
}
fn battery(g: &Graphics, right: f32, y: f32, level: i32) -> Option<()> {
    let tint = if level <= 20 { 0xffffac73 } else { 0xff85e5c8 };
    g.digits(
        format!("{level}%"),
        11.5,
        r(right - 68., y - 10., 39., 20.),
        tint,
        FAR,
    );
    g.outline(
        &Stroke::pen(alpha(tint, 190), 1.)?,
        r(right - 23., y - 5., 20., 10.),
        2.6,
    )?;
    let fill = Brush::solid(tint)?;
    g.round(&fill, r(right - 1.5, y - 2., 1.5, 4.), 0.7)?;
    if level > 0 {
        let amount = (16. * level as f32 / 100.).max(1.);
        g.round(
            &fill,
            r(right - 21., y - 3., amount, 6.),
            (amount * 0.5).min(1.),
        )?;
    }
    Some(())
}

fn accessory(g: &Graphics, x: f32, y: f32, kind: i32, color: u32) -> Option<()> {
    g.translated(x, y, 1., |g| {
        let pen = Stroke::pen(color, 1.6)?.joins().caps();
        match kind {
            2 => {
                g.outline(&pen, r(-8., -5.5, 16., 11.), 4.)?;
                g.line(&pen, -5.5, 0., -1.5, 0.);
                g.line(&pen, -3.5, -2., -3.5, 2.);
                let fill = Brush::solid(color)?;
                g.disk(&fill, r(2., 0., 2., 2.));
                g.disk(&fill, r(4.3, -2.5, 2., 2.));
            }
            1 => {
                g.arc(&pen, r(-7., -7., 14., 15.), 180., 180.);
                for sign in [-1., 1.] {
                    g.outline(&pen, r(sign * 5.7 - 1.6, -0.4, 3.2, 6.9), 1.45)?;
                }
            }
            5 => {
                g.outline(&pen, r(-7., -4., 12., 8.), 2.)?;
                g.line(&pen, 7., -1.3, 7., 1.3);
                g.line(&pen, -4., 0., 1., 0.);
            }
            4 => {
                g.outline(&pen, r(-8., -5.5, 16., 11.), 2.)?;
                for dx in [-4.5, -1.5, 1.5, 4.5] {
                    g.line(&pen, dx, -2., dx, -1.6);
                }
                g.line(&pen, -3., 2., 3., 2.);
            }
            3 => {
                g.outline(&pen, r(-5.3, -7.5, 10.6, 15.), 5.)?;
                g.line(&pen, 0., -4., 0., -1.5);
            }
            _ => g.lines(
                &pen,
                [
                    (-4.8, -4.7),
                    (4.2, 4.1),
                    (-0.7, 8.3),
                    (-0.7, -8.3),
                    (4.2, -4.1),
                    (-4.8, 4.7),
                ],
            ),
        }
        Some(())
    })
}

impl Status {
    fn bar(&self, g: &Graphics, layout: Geometry) -> Option<()> {
        let exit = layout.exit();
        let (x, mid) = (exit.x + 17., exit.mid().1);
        let line = Stroke::pen(0x1cffffff, 0.9)?;
        if self.picker < 0 && !self.scanning && !self.removing {
            let power = Stroke::pen(MUTED, 1.55)?.caps();
            g.arc(&power, r(x - 5.7, mid - 5., 11.4, 11.4), -54., 288.);
            g.line(&power, x, mid - 6.7, x, mid - 0.6);
            g.text(
                "退出",
                12.5,
                r(exit.x + 30., exit.y, 34., exit.h),
                MUTED,
                NEAR,
            );
            g.line(&line, exit.x - 6., mid - 8., exit.x - 6., mid + 8.);
        }
        g.line(&line, 16., 44. * layout.k, layout.w - 16., 44. * layout.k);

        let home = layout.home();
        let (cx, cy) = home.mid();
        let compact = home.h < 68.;
        let mark_y = if compact { cy } else { cy - 12. };
        let mark_x = if compact { cx - 27. } else { cx };
        g.round(
            &Brush::gradient(
                (home.x, home.y),
                (home.end(), home.bottom()),
                0x253f92b4,
                0x1847dfbe,
            )?,
            home,
            13.,
        )?;
        g.outline(&Stroke::pen(0x3987dfcf, 0.85)?, home, 13.)?;
        let badge = r(mark_x - 15., mark_y - 15., 30., 30.);
        g.round(
            &Brush::gradient(
                (badge.x, badge.y),
                (badge.end(), badge.bottom()),
                0xff363a45,
                0xff070a0d,
            )?,
            badge,
            8.,
        )?;
        g.outline(&Stroke::pen(0x33ebffff, 0.85)?, badge, 8.)?;
        let glow = Brush::solid(0x3148ecd2)?;
        let eye = Brush::solid(0xfff9fcff)?;
        for dx in [-4.5, 4.5] {
            g.pill(&glow, r(mark_x + dx - 2.75, mark_y - 5.3, 5.5, 11.4))?;
            g.pill(&eye, r(mark_x + dx - 1.85, mark_y - 5., 3.7, 9.8))?;
        }
        if !compact {
            let x = home.end() - 17.;
            let y = home.y + 16.;
            let open = Stroke::pen(0xc6a4e8dd, 1.3)?.caps().joins();
            g.line(&open, x - 3., y + 3., x + 3., y - 3.);
            g.lines(
                &open,
                [(x - 2., y - 3.), (x + 3., y - 3.), (x + 3., y + 2.)],
            );
        }
        let label = if compact {
            r(cx - 8., cy - 12., 54., 24.)
        } else {
            r(home.x, cy + 7., home.w, 24.)
        };
        g.strong("主窗口", 13.5, label, INK, CENTER);
        Some(())
    }
    fn title(&self, g: &Graphics, layout: Geometry) -> Option<()> {
        let b = layout.header();
        let y = b.mid().1;
        let action = layout.search();
        let end = if self.discover {
            action.x - 6.
        } else if self.picker >= 0 || self.removing {
            layout.w - 16.
        } else {
            layout.exit().x - 13.
        };
        let notice = if self.note.len > 0 {
            self.note
        } else {
            self.error
        };
        let inline = notice.len > 0 && end - b.x >= 282.;
        let two = notice.len > 0 && !inline && layout.k > 0.85;
        let baseline = if two { y - 9. } else { y };
        let peripherals = self.devices.iter().any(|d| d.present && d.peripheral) && self.picker < 0;
        let label = if self.picker >= 0 {
            let input = self.picker == 1;
            if input {
                microphone(g, b.x + 8., baseline, BLUE)?;
            } else {
                g.speaker(b.x + 8., baseline, false, 1., MINT, 1.12)?;
            }
            if input {
                "选择麦克风"
            } else {
                "选择声音输出"
            }
        } else {
            accessory(
                g,
                b.x + 8.,
                baseline,
                0,
                if self.bluetooth_on { BLUE } else { MUTED },
            )?;
            if self.scanning {
                "查找设备"
            } else if peripherals {
                "蓝牙与外设"
            } else {
                "蓝牙"
            }
        };
        g.strong(
            label,
            if layout.w >= 380. { 15. } else { 14. },
            r(b.x + 27., baseline - 11., (end - b.x - 27.).max(1.), 22.),
            INK,
            NEAR,
        );
        if inline {
            g.panel_label(
                notice,
                12.,
                r(b.x + 135., b.y, end - b.x - 135., b.h),
                if self.note.len == 0 {
                    0xffffba96
                } else {
                    0xffb9cbe5
                },
                FAR,
                false,
            );
        } else if two {
            g.text(
                notice,
                11.5,
                r(b.x + 3., y + 1., end - b.x - 3., 19.),
                if self.note.len == 0 {
                    0xffffba96
                } else {
                    0xffc2ccdb
                },
                NEAR,
            );
        } else if self.picker < 0 {
            let x = b.x + if self.scanning {
                99.
            } else if peripherals {
                114.
            } else {
                67.
            };
            if end - x > 54. {
                g.text(self.bluetooth, 12., r(x, b.y, end - x, b.h), MUTED, NEAR);
            }
        }
        if self.discover {
            let stop = self.scanning && !self.retry;
            let ink = if stop { MINT } else { BLUE };
            g.round(&Brush::solid(alpha(ink, 27))?, action, 10.)?;
            let pen = Stroke::pen(ink, 1.55)?.caps();
            let x = action.x + if action.w > 100. { 21. } else { 16. };
            if stop {
                g.round(&Brush::solid(ink)?, r(x - 4., y - 4., 8., 8.), 2.)?;
            } else {
                g.ellipse(&pen, r(x - 5.5, y - 5.6, 8.9, 8.9));
                g.line(&pen, x + 2.5, y + 2.5, x + 5.6, y + 5.6);
            }
            g.strong(
                self.search,
                12.5,
                r(x + 12., action.y, action.end() - x - 14., action.h),
                ink,
                NEAR,
            );
        }
        Some(())
    }

    fn accessories(&self, g: &Graphics, layout: Geometry) -> Option<()> {
        for (i, d) in self
            .devices
            .iter()
            .take(self.visible.clamp(0, 6) as usize)
            .enumerate()
        {
            if !d.present {
                continue;
            }
            let b = layout.row(i);
            let mid = b.mid().1;
            if d.header {
                g.text(
                    d.name,
                    12.5,
                    layout.rows(self.visible.max(1) as usize),
                    MUTED,
                    CENTER,
                );
                break;
            }
            let tint = if d.connected {
                MINT
            } else if d.nearby {
                BLUE
            } else {
                MUTED
            };
            let radius = (b.h - 6.).min(31.) * 0.5;
            g.disk(
                &Brush::solid(alpha(tint, if d.connected { 30 } else { 19 }))?,
                r(b.x + 20. - radius, mid - radius, radius * 2., radius * 2.),
            );
            accessory(g, b.x + 20., mid, d.kind, tint)?;
            let x = b.x + 45.;
            let mut right = b.end() - 8.;
            if d.confirm {
                let confirm = layout.confirm(i);
                let cancel = layout.cancel(i);
                right = confirm.x - 6.;
                let h = (b.h - 4.).min(28.);
                g.round(
                    &Brush::solid(if d.pending { alpha(MINT, 36) } else { 0x34ff7f83 })?,
                    r(confirm.x, mid - h / 2., confirm.w, h),
                    8.,
                )?;
                g.strong(
                    if d.pending {
                        "配对码一致"
                    } else if confirm.w < 100. {
                        "移除配对"
                    } else {
                        "从 Windows 移除"
                    },
                    12.,
                    confirm,
                    if d.pending { MINT } else { 0xffffa7a4 },
                    CENTER,
                );
                g.text("取消", 13., cancel, INK, CENTER);
            } else {
                if d.removable {
                    let menu = layout.menu(i);
                    let dots = Brush::solid(if self.busy { 0x77acb6c9 } else { MUTED })?;
                    for shift in [-5., 0., 5.] {
                        g.disk(&dots, r(menu.mid().0 + shift - 1.35, mid - 1.35, 2.7, 2.7));
                    }
                    right = menu.x - 5.;
                }
                if d.actionable {
                    let width = if d.error {
                        96.
                    } else if d.pending {
                        69.
                    } else {
                        54.
                    };
                    let chip = if d.error {
                        0xffffb17a
                    } else if self.busy || d.pending {
                        MUTED
                    } else if d.nearby {
                        MINT
                    } else if d.disconnect {
                        0xffc0cad9
                    } else {
                        BLUE
                    };
                    let h = 28f32.min(b.h - 3.);
                    let box_ = r(right - width, mid - h * 0.5, width, h);
                    g.round(
                        &Brush::solid(alpha(chip, if d.disconnect { 18 } else { 30 }))?,
                        box_,
                        9.,
                    )?;
                    g.strong(d.action, 12., box_, chip, CENTER);
                    right = box_.x - 13.;
                }
                if d.connected && (0..=100).contains(&d.battery) {
                    if right - x >= 138. {
                        battery(g, right, mid, d.battery)?;
                        right -= 78.;
                    } else {
                        g.digits(
                            format!("{}%", d.battery),
                            11.5,
                            r(right - 38., b.y, 38., b.h),
                            if d.battery <= 20 { 0xffffac73 } else { MINT },
                            FAR,
                        );
                        right -= 45.;
                    }
                } else if d.peripheral {
                    g.text("电量未知", 12., r(right - 76., b.y, 76., b.h), MUTED, FAR);
                    right -= 82.;
                } else if !d.actionable {
                    g.text(
                        if d.connected {
                            "已连接"
                        } else {
                            "已配对"
                        },
                        12.,
                        r(right - 54., b.y, 54., b.h),
                        MUTED,
                        FAR,
                    );
                    right -= 62.;
                }
            }
            g.device_name(
                d.name,
                13.,
                r(x, b.y, (right - x).max(1.), b.h),
                if d.connected { 0xffeef3fa } else { 0xffd7dfec },
            );
        }
        Some(())
    }
    fn endpoints(&self, g: &Graphics, layout: Geometry) -> Option<()> {
        let tint = if self.picker == 1 { BLUE } else { MINT };
        if self.choices == 0 {
            g.text(
                if self.ready {
                    "没有可用的设备"
                } else {
                    "正在读取…"
                },
                12.5,
                layout.row(0),
                MUTED,
                CENTER,
            );
        }
        for item in self
            .endpoints
            .iter()
            .take(self.endpoint_rows.clamp(0, 6) as usize)
        {
            let b = item.area;
            let y = b.mid().1;
            if item.group {
                chevron(g, b.x + 20., y, self.expanded, MUTED)?;
                g.text(
                    item.name,
                    12.5,
                    r(b.x + 42., b.y, b.w - 50., b.h),
                    MUTED,
                    NEAR,
                );
                continue;
            }
            if item.selected {
                g.round(&Brush::solid(alpha(tint, 25))?, b, 10.)?;
                g.lines(
                    &Stroke::pen(tint, 2.)?.caps().joins(),
                    [(b.x + 14., y), (b.x + 18., y + 4.), (b.x + 26., y - 4.)],
                );
            } else {
                g.ellipse(
                    &Stroke::pen(0x75c2ccda, 1.25)?,
                    r(b.x + 15., y - 5., 10., 10.),
                );
            }
            g.device_name(
                item.name,
                13.,
                r(b.x + 42., b.y, b.w - 53., b.h),
                if item.selected { tint } else { INK },
            );
        }
        Some(())
    }

    fn sound(&self, g: &Graphics, layout: Geometry, enabled: [bool; 2]) -> Option<()> {
        for (input, tint, name) in [(false, MINT, self.output), (true, BLUE, self.input)] {
            let b = layout.audio(input);
            let active = self.picker == i32::from(input);
            let changeable = enabled[input as usize];
            let y = b.mid().1;
            g.round(
                &Brush::solid(if active {
                    alpha(tint, 36)
                } else if changeable {
                    0x12e6eeff
                } else {
                    0x09e6eeff
                })?,
                b,
                11.,
            )?;
            g.outline(
                &Stroke::pen(if active { alpha(tint, 116) } else { 0x12f3f6ff }, 0.9)?,
                b,
                11.,
            )?;
            if input {
                microphone(g, b.x + 19., y, tint)?
            } else {
                g.speaker(b.x + 19., y, false, 1., tint, 1.1)?
            }
            if changeable {
                chevron(
                    g,
                    b.end() - 17.,
                    y,
                    !active,
                    if active { tint } else { MUTED },
                )?;
            }
            let show_kind = b.w >= 220.;
            if show_kind {
                g.text(
                    if input { "输入" } else { "输出" },
                    12.,
                    r(b.x + 35., b.y, 32., b.h),
                    tint,
                    NEAR,
                );
            }
            let x = b.x + if show_kind { 70. } else { 36. };
            let title = r(
                x,
                b.y,
                b.end() - x - if changeable { 30. } else { 12. },
                b.h,
            );
            g.device_name(name, 13., title, INK);
        }
        Some(())
    }
    pub(crate) fn draw_enabled(
        &self,
        g: &Graphics,
        w: f32,
        h: f32,
        enabled: [bool; 2],
    ) -> Option<()> {
        let layout = Geometry::new(w, h);
        self.bar(g, layout)?;
        self.title(g, layout)?;
        if self.picker >= 0 {
            self.endpoints(g, layout)?
        } else {
            self.accessories(g, layout)?
        }
        let (total, shown, offset) = if self.picker >= 0 {
            (self.choices, self.endpoint_rows, self.first)
        } else {
            (self.total, self.visible, self.row)
        };
        if let Some(thumb) = layout.scroll_thumb(
            total.max(0) as usize,
            shown.max(0) as usize,
            offset.max(0) as usize,
        ) {
            g.pill(&Brush::solid(SCROLL)?, thumb)?;
        }
        self.sound(g, layout, enabled)
    }
}

/// # Safety
/// graphics is a live GDI+ graphics handle. The caller keeps all UTF-16
/// strings in status alive until this synchronous draw returns.
#[no_mangle]
pub unsafe extern "C" fn mori_island_status(
    graphics: *mut c_void,
    w: f32,
    h: f32,
    scale: f32,
    status: &Status,
) -> bool {
    let Some(g) = (unsafe { Graphics::borrowed(graphics, scale) }) else {
        return false;
    };
    status.draw_enabled(&g, w, h, [true; 2]).is_some()
}
