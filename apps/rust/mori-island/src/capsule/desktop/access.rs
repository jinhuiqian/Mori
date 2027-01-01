//! Accessibility descriptions for visible, discrete actions. The host
//! requests them on demand, leaving the normal animation path allocation-free.
use super::{Hit, Layout, Recording, Track, TransferDetails};

#[derive(Clone, Debug, PartialEq)]
pub struct AccessibleButton {
    pub hit: Hit,
    pub name: String,
    /// Local left, top, width, height. Strip uses device pixels and the
    /// popup uses its existing DIP layout.
    pub bounds: [f32; 4],
}
impl AccessibleButton {
    pub(crate) fn new(hit: Hit, name: impl Into<String>, bounds: [f32; 4]) -> Self {
        Self {
            hit,
            name: name.into(),
            bounds,
        }
    }
}
impl Layout {
    pub fn accessible_buttons(self, t: &Track, r: Option<Recording>) -> Vec<AccessibleButton> {
        let mut out = Vec::new();
        // All strip zones span the entire height. Derive runs from hit()
        // so narrow/recording variants cannot expose an invisible action.
        let mut start = 0;
        while start < self.w {
            let hit = self.hit(start, self.h / 2, t);
            let mut end = start + 1;
            while end < self.w && self.hit(end, self.h / 2, t) == hit {
                end += 1
            }
            let name = match hit {
                Hit::Eyes => "快速启动",
                Hit::Shelf => "收纳盒",
                Hit::Tasks => "今日待办",
                Hit::Music => "音乐面板",
                Hit::Transfer(_) => "传输进度",
                Hit::Mute(id) => {
                    if t.mix
                        .current
                        .as_ref()
                        .is_some_and(|v| v.id == id && v.muted)
                    {
                        "取消静音"
                    } else {
                        "静音"
                    }
                }
                Hit::Play => {
                    if t.playing {
                        "暂停播放"
                    } else {
                        "播放"
                    }
                }
                Hit::Pause => {
                    if r.is_some_and(|v| v.paused) {
                        "继续录制"
                    } else {
                        "暂停录制"
                    }
                }
                Hit::Stop => "结束录制",
                Hit::Cancel => "取消录制",
                Hit::Discard => "放弃录制",
                Hit::Back => "返回录制",
                _ => "",
            };
            if !name.is_empty() {
                out.push(AccessibleButton::new(
                    hit,
                    name,
                    [start as f32, 0., (end - start) as f32, self.h as f32],
                ))
            }
            start = end;
        }
        out
    }
}

impl TransferDetails {
    pub fn accessible_buttons(&self, width: f32) -> Vec<AccessibleButton> {
        let mut out = Vec::new();
        for (expected, name, bounds) in [
            (
                Hit::FileRecords(self.state.ticket),
                "打开传输记录",
                if self.preview {
                    [12., 91., width - 24., 34.]
                } else {
                    [
                        12.,
                        52.,
                        width - if self.cancel || self.retry { 118. } else { 24. },
                        72.,
                    ]
                },
            ),
            (
                Hit::PreviewFile(self.state.ticket),
                "预览收到的文件",
                [12., 47., width - 24., 42.],
            ),
            (Hit::Close, "收起传输面板", [width - 43., 5., 36., 36.]),
            (
                if self.retry {
                    Hit::RetryFile(self.state.ticket)
                } else {
                    Hit::CancelFile(self.state.ticket)
                },
                if self.retry {
                    "重新发送此文件"
                } else if self.state.batch().1 > 1 {
                    "取消当前文件传输"
                } else {
                    "取消传输"
                },
                [width - 102., 91., 88., 34.],
            ),
        ] {
            let [x, y, w, h] = bounds;
            let hit = self.hit(x + w * 0.5, y + h * 0.5, width);
            if w > 0. && hit == expected {
                out.push(AccessibleButton::new(hit, name, bounds));
            }
        }
        out
    }
}
