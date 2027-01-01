//! Protect a gesture through a clipboard refresh without locking the list.
//! Never retain the text, including when a protected entry is being removed.
use super::{Action, Arc, Button, Records, View};

#[derive(Clone)]
pub(in super::super) struct ClipTarget {
    id: Arc<str>,
    stamp: i64,
    pinned: bool,
    private: bool,
    version: Option<[i64; 2]>,
}
impl ClipTarget {
    pub(super) fn read(view: &View, index: usize, private: bool) -> Option<Self> {
        let (id, stamp, pinned) = if private {
            let (id, _, stamp) = view.hidden.get(index)?;
            (id, *stamp, false)
        } else {
            let r = view.rows.get(index)?;
            (&r.id, r.time, r.pinned)
        };
        Some(Self {
            id: id.clone(),
            stamp,
            private,
            pinned,
            version: view.versions.get(id).copied(),
        })
    }
    pub(super) fn locate(&self, view: &View) -> Option<usize> {
        if self.version != view.versions.get(&self.id).copied() {
            return None;
        }
        if self.private {
            view.hidden
                .iter()
                .position(|(id, _, stamp)| *id == self.id && *stamp == self.stamp)
        } else {
            view.rows
                .iter()
                .position(|r| r.id == self.id && r.time == self.stamp && r.pinned == self.pinned)
        }
    }
}
impl Records {
    pub(super) fn retain_action(&self, next: &View, action: Option<Action>) -> Option<Action> {
        let remap = |i, private| ClipTarget::read(&self.view, i, private)?.locate(next);
        use Button::*;
        let a = action?;
        let b = match a {
            Action::Record(b) => b,
            _ => return Some(a),
        };
        Some(Action::Record(match b {
            Copy(i) => Copy(remap(i, false)?),
            More(i) => More(remap(i, false)?),
            Preview(i) => Preview(remap(i, false)?),
            Locate(i) => Locate(remap(i, false)?),
            Edit(i) => Edit(remap(i, false)?),
            Send(i, token) => Send(remap(i, false)?, token),
            Collect(i) => Collect(remap(i, false)?),
            Delete(i) => Delete(remap(i, false)?),
            Select(i) => Select(remap(i, false)?),
            Pin(i) => Pin(remap(i, false)?),
            Detail(i) => Detail(remap(i, false)?),
            Expand(i) => Expand(remap(i, false)?),
            Open(i) => Open(remap(i, false)?),
            Reveal(i) => Reveal(remap(i, true)?),
            PrivateCopy(i) => PrivateCopy(remap(i, true)?),
            SecretMenu(i) => SecretMenu(remap(i, true)?),
            Recording if next.recording != self.view.recording => return None,
            Sensitive if next.sensitive != self.view.sensitive => return None,
            All | Merge(_) | BatchFiles | BatchDelete => return None,
            _ => b,
        }))
    }
}
