//! A disclosure describes the destination and timing of a deletion.
//! It never grants access to a peer or asserts a transfer was acknowledged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Local,
    Shared,
    Offline,
    Paused,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Task,
    TaskWithFiles,
    Attachment,
    Clips,
    AllClips,
    Occurrence,
}

impl Scope {
    pub fn describe(self, peer: &str, subject: Subject, desktop: bool) -> String {
        self.describe_targets(peer, subject, desktop, false)
    }
    pub fn describe_phones(self, subject: Subject) -> String {
        self.describe_targets("", subject, true, true)
    }
    fn describe_targets(
        self,
        peer: &str,
        subject: Subject,
        desktop: bool,
        multiple: bool,
    ) -> String {
        let object = match subject {
            Subject::Task => "这条待办",
            Subject::TaskWithFiles => "待办和附件副本",
            Subject::Attachment => "附件副本",
            Subject::Clips => "所选剪贴板记录",
            Subject::AllClips => "全部剪贴板历史",
            Subject::Occurrence => "当天的待办",
        };
        let peer = peer
            .trim_matches(char::is_whitespace)
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(48)
            .collect::<String>();
        let name = if !peer.is_empty() {
            peer.as_str()
        } else if desktop {
            "手机"
        } else {
            "电脑"
        };
        let here = if desktop { "本机" } else { "手机" };
        let mut result = match self {
            _ if subject == Subject::AllClips && multiple => {
                "清空电脑历史。已授权手机将在同步时删除对应的普通记录。".to_owned()
            }
            Self::Shared if subject == Subject::AllClips => {
                format!("清空{here}历史。「{name}」也会删除对应的普通记录。")
            }
            Self::Offline if subject == Subject::AllClips => {
                format!("清空{here}历史。重连后「{name}」也会删除对应的普通记录。")
            }
            Self::Paused if subject == Subject::AllClips => {
                format!("清空{here}历史。恢复同步后「{name}」也会删除对应的普通记录。")
            }
            _ if multiple => {
                format!("从电脑删除{object}。已授权的手机会在各自同步时删除相应内容。")
            }
            Self::Local => format!("仅从这台电脑删除{object}。"),
            Self::Shared => format!("从{here}和「{name}」删除{object}。"),
            Self::Offline => format!("先从{here}删除{object}，重连后「{name}」也会删除。"),
            Self::Paused => format!("先从{here}删除{object}，恢复同步后「{name}」也会删除。"),
        };
        match subject {
            Subject::TaskWithFiles => result.push_str("原始文件保留。"),
            Subject::Attachment => result.push_str("待办和原始文件保留。"),
            Subject::Occurrence => result.push_str("其他日期仍按固定规则安排。"),
            Subject::AllClips => {
                if desktop {
                    result.push_str("保留本机固定项。")
                }
                result.push_str("此操作无法撤销。")
            }
            _ => {}
        }
        result
    }
}
#[cfg(test)]
#[test]
fn scope_describes_deferred_deletion_without_claiming_local_files_will_be_removed() {
    use Subject::*;
    let name = "工作手机";
    assert_eq!(
        Scope::Local.describe(name, Task, true),
        "仅从这台电脑删除这条待办。"
    );
    assert_eq!(
        Scope::Offline.describe(name, TaskWithFiles, true),
        "先从本机删除待办和附件副本，重连后「工作手机」也会删除。原始文件保留。"
    );
    assert_eq!(
        Scope::Paused.describe("工作电脑", Attachment, false),
        "先从手机删除附件副本，恢复同步后「工作电脑」也会删除。待办和原始文件保留。"
    );
    assert!(Scope::Shared
        .describe(name, AllClips, true)
        .contains("保留本机固定项"));
    for scope in [Scope::Shared, Scope::Offline, Scope::Paused] {
        assert!(scope.describe_phones(AllClips).contains("对应的普通记录"));
        assert!(scope
            .describe(name, AllClips, false)
            .contains("对应的普通记录"));
    }
}
