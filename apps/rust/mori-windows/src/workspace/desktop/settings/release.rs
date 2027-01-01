use super::*;
use crate::release_feed::Offer;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::release_feed::LIMITED;
type Outcome = Result<Option<Offer>, &'static str>;

#[derive(Default)]
pub(super) struct Check {
    pending: Option<Receiver<Outcome>>,
    result: Option<Outcome>,
}

impl PageState {
    pub(in crate::workspace::desktop) fn release_label(&self) -> String {
        let (note, action) = self.release.caption();
        format!("软件更新，{note}，{action}")
    }

    pub(in crate::workspace::desktop) fn check_release(&mut self, window: isize) {
        if self.release.pending.is_some() { return; }
        let (tx, rx) = mpsc::channel();
        self.release.pending = Some(rx);
        self.release.result = None;
        // One finite request. No timer, background service or blocking UI wait.
        if std::thread::Builder::new().name("mori-release".into()).spawn(move || {
            if tx.send(crate::translation::check_release()).is_ok() {
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                        window as _, std::ptr::null(), 0,
                    );
                }
            }
        }).is_err() {
            self.release.pending = None;
            self.release.result = Some(Err("暂时无法检查，请重试"));
        }
    }
}

impl Check {
    pub(super) fn clear_result(&mut self) {
        self.result = None;
    }
    pub(super) fn action(&self) -> Option<Intent> {
        if self.pending.is_some() { return None; }
        Some(match &self.result {
            Some(Ok(Some(offer))) => Intent::Open(offer.page.clone(), false),
            Some(Err(message)) if *message == LIMITED => Intent::Open(
                "https://github.com/jinhuiqian/Mori/releases/latest".into(), false),
            _ => Intent::CheckRelease,
        })
    }
    fn caption(&self) -> (String, &'static str) {
        let version = concat!("v",env!("MORI_VERSION_NAME"));
        if self.pending.is_some() { return (version.into(), "检查中…"); }
        match &self.result {
            Some(Ok(Some(offer))) => (offer.caption(), "查看新版"),
            Some(Ok(None)) => (format!("{version} · 已是最新版"), "检查更新"),
            Some(Err(message)) if *message == LIMITED => ((*message).into(), "查看版本页"),
            Some(Err(message)) => ((*message).into(), "重新检查"),
            None => (version.into(), "检查更新"),
        }
    }
    pub(super) fn row(&mut self, ui: &mut Ui, b: R, available: bool, noted: f32) {
        if let Some(rx)=self.pending.as_ref() {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {},
                result => {
                    self.pending=None;
                    self.result=Some(result.unwrap_or(Err("检查中断，请重试")));
                }
            }
        }
        let (note,text)=self.caption();
        let width=(ui.c.measure(text,14.,500)+28.).ceil();
        let height=(20.*ui.c.text_scale()+10.).max(34.);
        let stacked=b.h>noted;
        let btn=if stacked {
            r(b.x+4., b.y+noted, width, height)
        } else {
            r(b.x+b.w-width-10., b.mid().1-height/2., width,height)
        };
        label(ui,r(b.x,b.y,if stacked{b.w}else{b.w-width-20.},noted),"软件更新",&note);
        let enabled=available && self.pending.is_none();
        let action=Action::Setting(Button::Release);
        if enabled {
            ui.hit(action,btn,8.);
            if ui.inputs.hot==Some(action){ ui.c.round_a(btn,8.,ui.p.action,0.08); }
        }
        ui.c.rim(btn,8.,ui.p.line,1.);
        ui.c.center(btn,text,14.,500,if enabled{ui.p.action}else{ui.p.muted});
    }
}
