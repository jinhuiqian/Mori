//! UI Automation for painted controls. Created on WM_GETOBJECT only.
//! Providers keep no Host pointer. UIA threads read a published, bounded
//! snapshot and post opaque action tickets back to the UI thread.
#![allow(non_snake_case, non_upper_case_globals)]
use super::{Action, App, Host};
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
};
use windows::{
    core::{implement, Error, IUnknown, Interface, Result, HRESULT, VARIANT},
    Win32::{
        Foundation::{E_OUTOFMEMORY, HWND, LPARAM, WPARAM},
        System::{
            Com::SAFEARRAY,
            Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
            Variant::VT_I4,
        },
        UI::Accessibility::*,
    },
};
use windows_sys::Win32::{
    Foundation::{HWND as Window, POINT},
    Graphics::Gdi::{ClientToScreen, GetUpdateRect},
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus},
        WindowsAndMessaging::*,
    },
};
pub(super) const PERFORM: u32 = WM_APP + 0x7a1;
static NEXT: AtomicU32 = AtomicU32::new(1);
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Workspace(Action),
    Island(mori_island::desktop::Hit, u64),
}
struct Row {
    id: u32,
    action: Target,
    label: String,
    rect: UiaRect,
    focus: bool,
    pointer: bool,
}
#[derive(Default)]
struct Scene {
    rect: UiaRect,
    rows: Vec<Row>,
    active: bool,
    name: Option<String>,
}
struct Shared {
    window: usize,
    scene: Mutex<Scene>,
}
fn expired() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

#[derive(Clone)]
struct Node {
    shared: Arc<Shared>,
    id: u32,
}
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root(Node);
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider
)]
struct Item(Node);
impl Node {
    fn read<T>(&self, f: impl FnOnce(&Scene, Option<usize>) -> Result<T>) -> Result<T> {
        let s = self.shared.scene.lock().map_err(|_| expired())?;
        if !s.active {
            return Err(expired());
        }
        let i = if self.id == 0 {
            None
        } else {
            Some(
                s.rows
                    .iter()
                    .position(|r| r.id == self.id)
                    .ok_or_else(expired)?,
            )
        };
        f(&s, i)
    }
    fn child(&self, id: u32) -> Node {
        Node {
            shared: self.shared.clone(),
            id,
        }
    }
    fn fragment(&self, id: Option<u32>) -> Result<IRawElementProviderFragment> {
        match id {
            Some(0) => Ok(Root(self.child(0)).into()),
            Some(n) => Ok(Item(self.child(n)).into()),
            None => Err(Error::empty()),
        }
    }
    fn post(&self, invoke: bool) -> Result<()> {
        self.read(|_, _| Ok(()))?;
        if unsafe {
            PostMessageW(
                self.shared.window as Window,
                PERFORM,
                self.id as usize,
                invoke as isize,
            )
        } == 0
        {
            return Err(expired());
        }
        Ok(())
    }
    fn navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        self.read(|s, i| {
            self.fragment(match (i, d) {
                (None, NavigateDirection_FirstChild) => s.rows.first().map(|r| r.id),
                (None, NavigateDirection_LastChild) => s.rows.last().map(|r| r.id),
                (Some(_), NavigateDirection_Parent) => Some(0),
                (Some(n), NavigateDirection_NextSibling) => s.rows.get(n + 1).map(|r| r.id),
                (Some(n), NavigateDirection_PreviousSibling) => {
                    n.checked_sub(1).map(|i| s.rows[i].id)
                }
                _ => None,
            })
        })
    }
    fn property(&self, key: UIA_PROPERTY_ID) -> Result<VARIANT> {
        self.read(|s, i| {
            let row = i.map(|n| &s.rows[n]);
            Ok(match key {
                UIA_NamePropertyId => VARIANT::from(
                    row.map_or_else(|| s.name.as_deref().unwrap_or("Mori"), |r| r.label.as_str()),
                ),
                UIA_ControlTypePropertyId if row.is_some() => {
                    VARIANT::from(UIA_ButtonControlTypeId.0)
                }
                UIA_IsEnabledPropertyId
                | UIA_IsKeyboardFocusablePropertyId
                | UIA_IsContentElementPropertyId
                | UIA_IsControlElementPropertyId
                    if row.is_some() =>
                {
                    VARIANT::from(true)
                }
                UIA_HasKeyboardFocusPropertyId if row.is_some() => {
                    VARIANT::from(row.is_some_and(|r| r.focus))
                }
                UIA_IsOffscreenPropertyId if row.is_some() => VARIANT::from(false),
                _ => VARIANT::default(),
            })
        })
    }
    fn runtime(&self) -> Result<*mut SAFEARRAY> {
        if self.id == 0 {
            return Ok(null_mut());
        }
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, 2);
            if array.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            for (i, v) in [UiaAppendRuntimeId as i32, self.id as i32]
                .into_iter()
                .enumerate()
            {
                if let Err(e) = SafeArrayPutElement(array, &(i as i32), (&v as *const i32).cast()) {
                    let _ = SafeArrayDestroy(array);
                    return Err(e);
                }
            }
            Ok(array)
        }
    }
}
macro_rules! fragment {
    ($kind:ty) => {
        impl IRawElementProviderSimple_Impl for $kind {
            fn ProviderOptions(&self) -> Result<ProviderOptions> {
                Ok(ProviderOptions_ServerSideProvider)
            }
            fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
                if self.0.id != 0 && pattern == UIA_InvokePatternId {
                    let item: IInvokeProvider = Item(self.0.clone()).into();
                    item.cast()
                } else {
                    Err(Error::empty())
                }
            }
            fn GetPropertyValue(&self, key: UIA_PROPERTY_ID) -> Result<VARIANT> {
                self.0.property(key)
            }
            fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
                if self.0.id != 0 {
                    return Err(Error::empty());
                }
                self.0.read(|_, _| Ok(()))?;
                unsafe { UiaHostProviderFromHwnd(HWND(self.0.shared.window as _)) }
            }
        }
        impl IRawElementProviderFragment_Impl for $kind {
            fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
                self.0.navigate(d)
            }
            fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
                self.0.runtime()
            }
            fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
                Ok(null_mut())
            }
            fn BoundingRectangle(&self) -> Result<UiaRect> {
                self.0.read(|s, i| Ok(i.map_or(s.rect, |i| s.rows[i].rect)))
            }
            fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
                Ok(Root(self.0.child(0)).into())
            }
            fn SetFocus(&self) -> Result<()> {
                self.0.post(false)
            }
        }
    };
}
fragment!(Root_Impl);
fragment!(Item_Impl);
impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        self.0.post(true)
    }
}
impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        self.0.read(|s, _| {
            let hit = |b: UiaRect| {
                x >= b.left && y >= b.top && x < b.left + b.width && y < b.top + b.height
            };
            self.0.fragment(
                s.rows
                    .iter()
                    .rev()
                    .find(|r| r.pointer && hit(r.rect))
                    .map(|r| r.id)
                    .or_else(|| hit(s.rect).then_some(0)),
            )
        })
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        self.0.read(|s, _| {
            self.0
                .fragment(s.rows.iter().find(|r| r.focus).map(|r| r.id))
        })
    }
}
pub(super) struct Tree {
    shared: Arc<Shared>,
    root: IRawElementProviderSimple,
}
impl Tree {
    #[cfg(test)]
    pub(super) fn provider(&self) -> &IRawElementProviderSimple {
        &self.root
    }
    pub(super) fn new(w: Window) -> Self {
        let shared = Arc::new(Shared {
            window: w as usize,
            scene: Mutex::default(),
        });
        let root = Root(Node {
            shared: shared.clone(),
            id: 0,
        })
        .into();
        Self { shared, root }
    }
    pub(super) fn invalidate(&self) {
        if let Ok(mut s) = self.shared.scene.lock() {
            *s = Scene::default()
        }
    }
    pub(super) fn provider_for_island(&self) -> IRawElementProviderSimple {
        self.root.clone()
    }
    pub(super) fn island_action(&self, id: u32) -> Option<(mori_island::desktop::Hit, u64)> {
        let s = self.shared.scene.lock().ok()?;
        let row = s.rows.iter().find(|r| r.id == id && s.active)?;
        if let Target::Island(hit, version) = row.action {
            Some((hit, version))
        } else {
            None
        }
    }
    pub(super) fn publish_island(
        &self,
        bounds: [i32; 4],
        scale: f32,
        buttons: &[mori_island::desktop::AccessibleButton],
        version: u64,
        focus: mori_island::desktop::Hit,
        name: String,
    ) {
        let [left, top, right, bottom] = bounds;
        let Ok(mut s) = self.shared.scene.lock() else {
            return;
        };
        s.name = Some(name);
        s.rect = UiaRect {
            left: left as f64,
            top: top as f64,
            width: (right - left) as f64,
            height: (bottom - top) as f64,
        };
        let mut n = 0;
        for button in buttons {
            let [x, y, w, h] = button.bounds.map(|v| v * scale);
            let clip_x = x.max(0.);
            let clip_y = y.max(0.);
            let width = (x + w).min((right - left) as f32) - clip_x;
            let height = (y + h).min((bottom - top) as f32) - clip_y;
            if width <= 0. || height <= 0. || button.name.is_empty() {
                continue;
            }
            let action = Target::Island(button.hit, version);
            let rect = UiaRect {
                left: left as f64 + clip_x as f64,
                top: top as f64 + clip_y as f64,
                width: width as f64,
                height: height as f64,
            };
            s.put(n, action, &button.name, rect, button.hit == focus, true);
            n += 1;
        }
        s.rows.truncate(n);
        s.active = true;
    }
    unsafe fn publish(&self, app: &App, edit: Window) {
        let w = self.shared.window as Window;
        let mut origin = POINT { x: 0, y: 0 };
        let mut bounds = std::mem::zeroed();
        if IsWindowVisible(w) == 0
            || IsIconic(w) != 0
            || GetClientRect(w, &mut bounds) == 0
            || ClientToScreen(w, &mut origin) == 0
        {
            self.invalidate();
            return;
        }
        let scale = GetDpiForWindow(w).max(96) as f64 / 96.;
        let focus = GetFocus() == w;
        let native_edit = IsWindowVisible(edit) != 0;
        let Ok(mut s) = self.shared.scene.lock() else {
            return;
        };
        s.rect = UiaRect {
            left: origin.x as f64,
            top: origin.y as f64,
            width: bounds.right as f64,
            height: bounds.bottom as f64,
        };
        let mut count = 0;
        for &(action, r) in &app.controls.areas {
            if action == Action::PanelBody || action == Action::Edit && native_edit {
                continue;
            }
            let x = (r.x as f64 * scale).max(0.);
            let y = (r.y as f64 * scale).max(0.);
            let width = ((r.x + r.w) as f64 * scale).min(s.rect.width) - x;
            let height = ((r.y + r.h) as f64 * scale).min(s.rect.height) - y;
            if width <= 0. || height <= 0. {
                continue;
            }
            let rect = UiaRect {
                left: s.rect.left + x,
                top: s.rect.top + y,
                width,
                height,
            };
            let label = app.spoken(action);
            if label.is_empty() {
                continue;
            }
            let selected = focus && app.controls.focus == Some(action);
            s.put(
                count,
                Target::Workspace(action),
                &label,
                rect,
                selected,
                !app.controls.focus_only.contains(&action),
            );
            count += 1;
        }
        s.rows.truncate(count);
        s.active = true;
    }
}
impl Scene {
    fn put(
        &mut self,
        index: usize,
        action: Target,
        label: &str,
        rect: UiaRect,
        focus: bool,
        pointer: bool,
    ) {
        if let Some(prev) = self
            .rows
            .get_mut(index)
            .filter(|r| r.action == action && r.label == label)
        {
            prev.rect = rect;
            prev.focus = focus;
            prev.pointer = pointer;
            return;
        }
        let row = Row {
            id: NEXT.fetch_add(1, Ordering::Relaxed).max(1),
            action,
            label: label.into(),
            rect,
            focus,
            pointer,
        };
        if index == self.rows.len() {
            self.rows.push(row)
        } else {
            self.rows[index] = row
        }
    }
}
pub(super) fn root_request(lp: isize) -> bool {
    lp as i32 == UiaRootObjectId
}
pub(super) unsafe fn return_island(
    w: Window,
    wp: usize,
    root: &IRawElementProviderSimple,
) -> isize {
    UiaReturnRawElementProvider(HWND(w), WPARAM(wp), LPARAM(UiaRootObjectId as isize), root).0
}
impl Drop for Tree {
    fn drop(&mut self) {
        self.invalidate();
        unsafe {
            let _ = UiaDisconnectProvider(&self.root);
        }
    }
}
impl Host {
    pub(super) fn clear_access(&self) {
        if let Ok(tree) = self.automation.try_borrow() {
            if let Some(t) = tree.as_ref() {
                t.invalidate()
            }
        }
    }
    pub(super) unsafe fn update_access(&self, app: &App) {
        if let Ok(tree) = self.automation.try_borrow() {
            if let Some(t) = tree.as_ref() {
                if self.locked.get() {
                    t.invalidate()
                } else {
                    t.publish(app, self.edit)
                }
            }
        }
    }
    pub(super) unsafe fn object(&self, wp: usize, lp: isize) -> Option<isize> {
        if lp as i32 != UiaRootObjectId
            || self.locked.get()
            || IsWindowVisible(self.hwnd) == 0
            || IsIconic(self.hwnd) != 0
        {
            return None;
        }
        let provider = {
            let app = self.app.try_borrow().ok()?;
            let mut cache = self.automation.try_borrow_mut().ok()?;
            let tree = cache.get_or_insert_with(|| Tree::new(self.hwnd));
            tree.publish(&app, self.edit);
            tree.root.clone()
        };
        Some(UiaReturnRawElementProvider(HWND(self.hwnd), WPARAM(wp), LPARAM(lp), &provider).0)
    }
    pub(super) unsafe fn access_action(&self, id: u32, invoke: bool) {
        if self.locked.get()
            || IsWindowVisible(self.hwnd) == 0
            || IsIconic(self.hwnd) != 0
            || IsWindowEnabled(self.hwnd) == 0
        {
            return;
        }
        if id == 0 {
            SetFocus(self.hwnd);
            return;
        }
        if GetUpdateRect(self.hwnd, null_mut(), 0) != 0 && self.app.try_borrow_mut().is_ok() {
            windows_sys::Win32::Graphics::Gdi::UpdateWindow(self.hwnd);
        }
        let Some(Target::Workspace(action)) = self.automation.try_borrow().ok().and_then(|trees| {
            let s = trees.as_ref()?.shared.scene.lock().ok()?;
            s.rows
                .iter()
                .find(|r| r.id == id && s.active)
                .map(|r| r.action)
        }) else {
            return;
        };
        {
            let Ok(mut app) = self.app.try_borrow_mut() else {
                return;
            };
            if app.switching || !app.controls.areas.iter().any(|(a, _)| *a == action) {
                return;
            }
            app.controls.focus = Some(action);
        }
        if invoke || action == Action::Edit {
            self.select(action)
        } else {
            SetFocus(self.hwnd);
        }
        windows_sys::Win32::Graphics::Gdi::InvalidateRect(self.hwnd, null(), 0);
    }
}
