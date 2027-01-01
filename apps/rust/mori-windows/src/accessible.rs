//! Native EDIT keeps its own text provider, selection, value and IME.
//! Annotate the existing HWND, without adding hidden controls or a polling thread.
use windows::{
    core::{BSTR, HSTRING},
    Win32::{
        Foundation::HWND,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::Accessibility::*,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_DESCRIPTIONCHANGE, EVENT_OBJECT_NAMECHANGE, OBJID_CLIENT,
};
type Window = windows_sys::Win32::Foundation::HWND;
const PROPS: [windows::core::GUID; 2] = [PROPID_ACC_NAME, PROPID_ACC_DESCRIPTION];

/// Do not keep copies of query text, draft contents or selected results.
#[derive(Default)]
pub(crate) struct Field {
    props: Option<IAccPropServices>,
    window: Option<HWND>,
    name: &'static str,
    last: Option<u64>,
}
impl Field {
    pub fn clear(&mut self) {
        if let (Some(w), Some(props)) = (self.window.take(), self.props.as_ref()) {
            unsafe {
                let _ = props.ClearHwndProps(w, OBJID_CLIENT as u32, 0, &PROPS);
            }
        }
        self.name = "";
        self.last = None;
    }
    pub fn update(
        &mut self,
        window: Window,
        name: &'static str,
        detail: impl std::hash::Hash,
        describe: impl FnOnce() -> String,
    ) {
        use std::hash::{DefaultHasher, Hasher};
        if window.is_null() || name.is_empty() {
            self.clear();
            return;
        }
        let hwnd = HWND(window);
        if self.window != Some(hwnd) {
            self.clear();
            self.window = Some(hwnd);
            if self.props.is_none() {
                self.props =
                    unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER) }.ok();
            }
        }
        let mut hash = DefaultHasher::new();
        detail.hash(&mut hash);
        let marker = hash.finish();
        let renamed = self.name != name;
        if !renamed && self.last == Some(marker) {
            return;
        }
        self.name = name;
        self.last = Some(marker);
        let text = describe();
        unsafe {
            if let Some(p) = self.props.as_ref() {
                let obj = OBJID_CLIENT as u32;
                if renamed {
                    let _ = p.SetHwndPropStr(hwnd, obj, 0, PROPID_ACC_NAME, &HSTRING::from(name));
                    NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, hwnd, OBJID_CLIENT, 0);
                }
                if text.is_empty() {
                    let _ = p.ClearHwndProps(hwnd, obj, 0, &PROPS[1..]);
                } else {
                    let _ = p.SetHwndPropStr(
                        hwnd,
                        obj,
                        0,
                        PROPID_ACC_DESCRIPTION,
                        &HSTRING::from(text.as_str()),
                    );
                }
                NotifyWinEvent(EVENT_OBJECT_DESCRIPTIONCHANGE, hwnd, OBJID_CLIENT, 0);
            }
        }
        notify(window, &text);
    }
}
pub(crate) fn notify(window: Window, text: &str) {
    if text.is_empty() || cfg!(test) {
        return;
    }
    unsafe {
        if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() != window
            || !UiaClientsAreListening().as_bool()
        {
            return;
        }
        if let Ok(provider) = UiaHostProviderFromHwnd(HWND(window)) {
            let _ = UiaRaiseNotificationEvent(
                &provider,
                NotificationKind_Other,
                NotificationProcessing_MostRecent,
                &BSTR::from(text),
                &BSTR::from("Mori.Selection"),
            );
        }
    }
}
#[cfg(test)]
pub(crate) unsafe fn read(window: Window) -> (String, String) {
    use windows::core::{Interface, VARIANT};
    let mut raw = std::ptr::null_mut();
    AccessibleObjectFromWindow(
        HWND(window),
        OBJID_CLIENT as u32,
        &IAccessible::IID,
        &mut raw,
    )
    .unwrap();
    let acc = IAccessible::from_raw(raw);
    let child = VARIANT::from(0i32);
    (
        acc.get_accName(&child).unwrap_or_default().to_string(),
        acc.get_accDescription(&child)
            .unwrap_or_default()
            .to_string(),
    )
}
