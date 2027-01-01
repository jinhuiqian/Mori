//! WinRT objects stay on the reader thread, except for the user-initiated
//! permission request. Existing and non-Codex notifications never need text.
use super::*;
use std::collections::HashMap;
use windows::{
    core::{Interface, Result as WinResult, RuntimeType, HSTRING},
    Data::Xml::Dom::{XmlDocument, XmlElement},
    Foundation::{AsyncStatus, IAsyncOperation},
    Win32::System::WinRT::{
        RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED,
    },
    UI::Notifications::{
        Management::{
            UserNotificationListener as Listener, UserNotificationListenerAccessStatus as Status,
        },
        NotificationKinds, ToastNotificationManager, UserNotification,
    },
};
const GENERIC: &str = "Codex 通知";
const QUESTION: &str = "Codex 有提问";
pub(super) type Permission = Result<Option<IAsyncOperation<Status>>, Access>;
type Labels = HashMap<(String, String), &'static str>;
struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
const FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";

// Only this package can produce the AppUserModelIDs accepted by identify().
pub(super) fn installed() -> bool {
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER,
        Storage::Packaging::Appx::GetPackagesByPackageFamily,
    };
    let family: Vec<u16> = FAMILY.encode_utf16().chain([0]).collect();
    let (mut count, mut length) = (0, 0);
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(), &mut count, std::ptr::null_mut(), &mut length, std::ptr::null_mut(),
        )
    };
    result == ERROR_INSUFFICIENT_BUFFER && count != 0
}

pub(super) fn request() -> Permission {
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.map_err(|_| Access::Error)?;
    let _runtime = Runtime;
    let listener = Listener::Current().map_err(|_| Access::Error)?;
    if listener.GetAccessStatus().ok() == Some(Status::Allowed) {
        return Ok(None);
    }
    listener
        .RequestAccessAsync()
        .map(Some)
        .map_err(|_| Access::Error)
}
fn wait<T: RuntimeType + 'static>(
    scope: &Scope,
    op: IAsyncOperation<T>,
    seconds: u64,
) -> Result<T, Access> {
    let start = Instant::now();
    while op.Status().map_err(|_| Access::Error)? == AsyncStatus::Started {
        if !scope.active() || start.elapsed() > Duration::from_secs(seconds) {
            let _ = op.Cancel();
            return Err(Access::Error);
        }
        thread::park_timeout(Duration::from_millis(20));
    }
    op.GetResults().map_err(|_| Access::Error)
}
fn clipped(text: &HSTRING, max: usize) -> String {
    let mut n = max.min(text.len());
    if n > 0 && (0xd800..=0xdbff).contains(&text.as_wide()[n - 1]) {
        n -= 1
    }
    String::from_utf16_lossy(&text.as_wide()[..n])
}
fn pair(count: u32, read: impl Fn(u32) -> WinResult<HSTRING>) -> WinResult<(String, String)> {
    let title = clipped(&read(0)?, 160);
    let mut remaining = 800usize;
    let mut body = String::new();
    for i in 1..count.min(801) {
        if remaining == 0 {
            break;
        }
        if !body.is_empty() {
            body.push('\n');
            remaining -= 1
        }
        let part = clipped(&read(i)?, remaining);
        remaining -= part.encode_utf16().count();
        body.push_str(&part)
    }
    Ok((title, body))
}
fn question(body: &str) -> bool {
    matches!(
        body,
        "Codex has a question"
            | "Codex 有个问题"
            | "Codex 有問題想問你"
            | "Answer a question to proceed."
            | "请先回答问题，然后继续。"
            | "請回答問題以繼續。"
            | "回答問題以繼續。"
    )
}
fn classify(doc: &XmlDocument, body: &str) -> WinResult<&'static str> {
    let root = doc.DocumentElement()?;
    if root.TagName()? != "toast" {
        return Ok(GENERIC);
    }
    let inputs = doc.GetElementsByTagName(&"input".into())?;
    for n in 0..inputs.Length()? {
        let element: XmlElement = inputs.Item(n)?.cast()?;
        if element.GetAttribute(&"id".into())? == "reply"
            && element.GetAttribute(&"type".into())? == "text"
        {
            return Ok("Codex 任务完成");
        }
    }
    let actions = doc.GetElementsByTagName(&"action".into())?.Length()?;
    if inputs.Length()? == 0 {
        if root.GetAttribute(&"scenario".into())? == "reminder" {
            return Ok(if actions == 0 {
                QUESTION
            } else {
                "Codex 需要确认"
            });
        }
        if actions == 0 && question(body) {
            return Ok(QUESTION);
        }
    }
    Ok(GENERIC)
}
fn labels(app: &HSTRING) -> WinResult<Labels> {
    let items = ToastNotificationManager::History()?.GetHistoryWithId(app)?;
    let mut labels = Labels::new();
    for i in 0..items.Size()?.min(200) {
        let Ok(doc) = items.GetAt(i).and_then(|toast| toast.Content()) else {
            continue;
        };
        let Ok(nodes) = doc.GetElementsByTagName(&"text".into()) else {
            continue;
        };
        let Ok(key) = pair(nodes.Length()?, |n| nodes.Item(n)?.InnerText()) else {
            continue;
        };
        let kind = classify(&doc, &key.1).unwrap_or(GENERIC);
        labels
            .entry(key)
            .and_modify(|old| {
                if *old != kind {
                    *old = GENERIC
                }
            })
            .or_insert(kind);
    }
    Ok(labels)
}
fn identify(item: &UserNotification) -> Option<(HSTRING, (u32, i64))> {
    let app = item.AppInfo().ok()?.AppUserModelId().ok()?;
    if !app.to_string_lossy().strip_prefix(FAMILY).is_some_and(|s| s.starts_with('!')) {
        return None;
    }
    Some((
        app,
        (
            item.Id().ok()?,
            item.CreationTime().ok()?.UniversalTime / 10000 - 11644473600000,
        ),
    ))
}
fn snapshot(scope: &Scope) -> Result<Vec<Notice>, Access> {
    let listener = Listener::Current().map_err(|_| Access::Error)?;
    if listener.GetAccessStatus().map_err(|_| Access::Error)? != Status::Allowed {
        return Err(Access::Permission);
    }
    let list = wait(
        scope,
        listener
            .GetNotificationsAsync(NotificationKinds::Toast)
            .map_err(|_| Access::Error)?,
        5,
    )?;
    let mut rows = vec![];
    let mut cache = HashMap::new();
    for n in 0..list.Size().map_err(|_| Access::Error)? {
        if !scope.active() || rows.len() >= 200 {
            break;
        }
        let Ok(item) = list.GetAt(n) else { continue };
        let Some((app, key)) = identify(&item) else {
            continue;
        };
        let read =
            scope.change(|q| q.verified.is_some() && key.1 >= q.started && !q.seen.contains(&key));
        if !read {
            rows.push(Notice {
                key,
                title: GENERIC,
                body: String::new(),
            });
            continue;
        }
        let Ok(lines) = item
            .Notification()
            .and_then(|v| v.Visual())
            .and_then(|v| v.GetBinding(&"ToastGeneric".into()))
            .and_then(|v| v.GetTextElements())
        else {
            continue;
        };
        let Ok(content) = pair(lines.Size().unwrap_or(0), |i| lines.GetAt(i)?.Text()) else {
            continue;
        };
        let types = cache
            .entry(app.to_string_lossy())
            .or_insert_with(|| labels(&app).unwrap_or_default());
        let title = types
            .get(&content)
            .copied()
            .unwrap_or(if question(&content.1) {
                QUESTION
            } else {
                GENERIC
            });
        rows.push(Notice {
            key,
            title,
            body: content.1,
        });
    }
    if listener.GetAccessStatus().ok() != Some(Status::Allowed) {
        return Err(Access::Permission);
    }
    Ok(rows)
}
pub(super) fn run(scope: Arc<Scope>, access: Permission) {
    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
        scope.change(|q| q.update(planner::now(), Err(Access::Error)));
        return;
    }
    let _runtime = Runtime;
    if let Err(e) = access.and_then(|op| op.map(|op| wait(&scope, op, 90)).transpose()) {
        scope.change(|q| q.update(planner::now(), Err(e)));
    }
    while scope.active() {
        let result = snapshot(&scope);
        let delay = if result.is_ok() { 1500 } else { 5000 };
        scope.change(|q| q.update(planner::now(), result));
        if scope.active() {
            thread::park_timeout(Duration::from_millis(delay))
        }
    }
}
#[test]
fn typed_toast_text_does_not_split_surrogates() {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
    let _runtime = Runtime;
    for (xml, expected) in [
        (
            r#"<toast scenario="reminder"><actions><action/></actions></toast>"#,
            "Codex 需要确认",
        ),
        (
            r#"<toast><actions><input type="text" id="reply"/></actions></toast>"#,
            "Codex 任务完成",
        ),
        (r#"<toast scenario="reminder"/>"#, QUESTION),
        ("<toast/>", GENERIC),
    ] {
        let doc = XmlDocument::new().unwrap();
        doc.LoadXml(&xml.into()).unwrap();
        assert_eq!(classify(&doc, "").unwrap(), expected)
    }
    assert_eq!(clipped(&"文🎼".into(), 2), "文");
}
