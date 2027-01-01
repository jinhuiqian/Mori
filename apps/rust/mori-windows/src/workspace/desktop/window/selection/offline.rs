//! The model is shared by both translation surfaces and all language pairs.
use super::*;
use crate::translation::packages::{self, Job, Operation, State};

pub(super) const PACKS: i32 = action::MODEL - 1;
pub(super) struct Menu {
    installed: bool,
    confirm: bool,
    job: Option<Job>,
    problem: Option<&'static str>,
    percent: u8,
}
impl Menu {
    pub fn new(missing: bool) -> Self {
        Self {
            installed: !missing && packages::installed(),
            confirm: false,
            job: None,
            problem: None,
            percent: 0,
        }
    }
    pub(super) fn watch(w: HWND, ticket: u32) -> Option<Self> {
        let (job, percent) = Job::watch(w as usize, PACK_READY, ticket as usize)?;
        Some(Self {
            job: Some(job),
            percent,
            ..Self::new(true)
        })
    }
    pub fn prompt(&self, note: &str) -> String {
        if let Some(reason) = self.problem {
            return format!("VoxNexus  ·  363 MB\n{reason}");
        }
        if self.job.is_some() {
            return format!("VoxNexus  ·  363 MB\n正在下载  {}%", self.percent);
        }
        if note == crate::translation::MISSING {
            format!("{note}\n划词与截图共用，下载即同意模型许可。")
        } else {
            format!("{note} · 363 MB\n下载即表示同意模型许可。")
        }
    }
    pub fn label(&self, inline: bool) -> &'static str {
        if let Some(j) = &self.job {
            return if j.op() == Operation::Download {
                "暂停"
            } else {
                "移除中…"
            };
        }
        if self.installed {
            if self.confirm {
                "确认移除"
            } else {
                "移除"
            }
        } else if self.problem.is_some() {
            "继续下载"
        } else if inline {
            "下载并翻译"
        } else {
            "同意并下载"
        }
    }
    pub fn write(&self, put: impl Fn(i32, i32, &str) -> bool) -> bool {
        let title = if let Some(reason) = self.problem {
            reason.to_owned()
        } else if self.job.is_some() {
            format!("VoxNexus  ·  {}%", self.percent)
        } else if self.installed {
            "VoxNexus  ·  已安装".into()
        } else {
            "VoxNexus  ·  363 MB".into()
        };
        put(field::MODEL, action::MODEL, &title)
            && put(field::OPTION, action::MODEL, self.label(false))
            && put(field::OPTION, action::LICENSE, "许可")
    }
    pub fn click(&mut self, w: HWND, ticket: u32) {
        if let Some(job) = &self.job {
            if job.op() == Operation::Download {
                job.pause();
            }
            return;
        }
        if self.installed && !self.confirm {
            self.confirm = true;
            return;
        }
        self.problem = None;
        self.confirm = false;
        let op = if self.installed {
            Operation::Remove
        } else {
            Operation::Download
        };
        match Job::start(w as usize, PACK_READY, ticket as usize, op) {
            Ok(j) => self.job = Some(j),
            Err(e) => self.problem = Some(e),
        }
    }
    pub fn receive(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        match job.state() {
            State::Progress(p) => self.percent = p,
            State::Done(result) => {
                match result {
                    Ok(()) => self.installed = job.op() == Operation::Download,
                    Err(s) => self.problem = Some(s),
                }
                self.job = None;
                return result.is_ok() && self.installed;
            }
        }
        false
    }
}

impl Selection {
    pub(super) fn packages(&self, w: HWND, start: bool, missing: bool) {
        let mut panel = self.offline.borrow_mut();
        let menu = panel.get_or_insert_with(|| {
            if start {
                Menu::new(missing)
            } else {
                Menu::watch(w, self.serial.get()).unwrap_or_else(|| Menu::new(missing))
            }
        });
        if start {
            self.service.borrow_mut().shutdown();
            menu.click(w, self.serial.get());
        }
        drop(panel);
        self.render(w, false);
    }
}

#[test]
fn one_shared_model_requires_a_separate_remove_confirmation() {
    let mut menu = Menu::new(true);
    let prompt = menu.prompt(crate::translation::MISSING);
    assert!(
        prompt.contains("本地翻译") && prompt.contains("划词与截图共用") && prompt.contains("许可")
    );
    assert!(menu.job.is_none());
    assert_eq!(menu.label(true), "下载并翻译");
    menu.installed = true;
    menu.click(std::ptr::null_mut(), 1);
    assert!(menu.job.is_none() && menu.confirm);
    assert_eq!(menu.label(false), "确认移除");
}

#[test]
#[ignore = "requires a clean isolated MORI_VOX_PUBLIC_FIXTURE and a published model release"]
fn live_public_download_from_selection_menu() {
    use std::time::{Duration, Instant};
    assert!(packages::public_fixture());
    assert!(
        !packages::installed(),
        "use an empty isolated model directory"
    );
    let mut menu = Menu::new(true);
    assert_eq!(menu.label(true), "下载并翻译");
    let start = Instant::now();
    menu.click(std::ptr::null_mut(), 1);
    let mut next = 10;
    while menu.job.is_some() {
        assert!(
            start.elapsed() < Duration::from_secs(1200),
            "download timeout"
        );
        if menu.receive() {
            break;
        }
        if menu.percent >= next {
            println!("progress={}%, elapsed={:?}", menu.percent, start.elapsed());
            next = menu.percent + 10;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(menu.problem.is_none(), "{:?}", menu.problem);
    assert!(menu.installed && packages::installed());
    println!("verified install in {:?}", start.elapsed());
}
