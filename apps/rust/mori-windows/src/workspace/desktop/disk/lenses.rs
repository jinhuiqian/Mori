//! Alternative views share the same immutable scan and file identities.
use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub(super) const LARGE_KINDS: [(&str, &[&str]); 5] = [
    ("全部", &[]),
    ("视频", &["mp4", "mkv", "mov", "avi", "wmv", "flv", "webm", "m4v", "ts"]),
    ("安装包", &["exe", "msi", "msix", "appx", "apk", "dmg", "pkg"]),
    ("压缩包", &["zip", "rar", "7z", "tar", "gz", "bz2", "xz"]),
    ("镜像", &["iso", "img", "vhd", "vhdx", "vmdk", "wim", "esd"]),
];

#[derive(Default)]
pub(super) struct Lens {
    pub lines: Vec<Line>,
    pub height: f32,
    pub count: usize,
    pub amount: u64,
}
pub(super) struct Line {
    pub top: f32,
    pub row: usize,
    pub title: Option<String>,
}
impl Lens {
    pub fn new(rows: &[Row], index: Option<&Index>) -> Self {
        let mut result = Self::default();
        let Some(tree) = index else {
            return result;
        };
        let mut first = 0;
        while first < rows.len() {
            let row = &rows[first];
            let has_group = row.other.is_some();
            let next = if has_group {
                first
                    + rows[first..]
                        .iter()
                        .take_while(|r| r.other == row.other)
                        .count()
            } else {
                rows.len()
            };
            let amount = rows[first..next]
                .iter()
                .filter(|r| Some(r.node) != row.other)
                .map(|r| tree.nodes[r.node].used)
                .sum::<u64>();
            result.amount = result.amount.saturating_add(amount);
            if has_group {
                result.count += 1;
                let title = format!("{} 份相同文件 · 可省 {}", next - first, view::bytes(amount));
                result.lines.push(Line {
                    top: result.height,
                    row: first,
                    title: Some(title),
                });
                result.height += 36.;
            }
            for i in first..next {
                result.lines.push(Line {
                    top: result.height,
                    row: i,
                    title: None,
                });
                result.height += 56.;
            }
            first = next;
        }
        result
    }
}

fn matches_kind(name: &str, kind: usize) -> bool {
    let Some(&(_, exts)) = LARGE_KINDS.get(kind) else {
        return true;
    };
    if exts.is_empty() {
        return true;
    }
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| exts.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

pub(super) fn analyze(
    tree: &Index,
    term: &str,
    kind: usize,
    old_only: bool,
    work: &Work,
) -> Result<Vec<Row>> {
    let filter = term.trim().to_lowercase();
    let now = planner::now();
    let mut largest = BinaryHeap::new();
    let range = 1..tree.nodes.len();
    let mut folder_matches = std::collections::HashMap::new();
    for id in range {
        if id % 2048 == 0 && !work.checkpoint() {
            return Err("分析已停止。");
        }
        let node = &tree.nodes[id];
        if node.dir() || node.used == 0 {
            continue;
        }
        if old_only && (node.time() <= 0 || now - node.time() < scan::DAY * 90) {
            continue;
        }
        let label = if kind > 0 || !filter.is_empty() {
            Some(tree.label(id))
        } else {
            None
        };
        if kind > 0 && !matches_kind(label.as_deref().unwrap_or(""), kind) {
            continue;
        }
        if !filter.is_empty()
            && !label
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&filter)
        {
            let under = *folder_matches.entry(node.parent()).or_insert_with(|| {
                tree.path(node.parent())
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&filter)
            });
            if !under
                && (!filter.contains('\\')
                    || !tree
                        .path(id)
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&filter))
            {
                continue;
            }
        }
        largest.push((Reverse(node.used), id));
        if largest.len() > 1000 {
            largest.pop();
        }
    }
    let mut include = largest.into_iter().map(|p| p.1).collect::<Vec<_>>();
    include.sort_unstable_by_key(|&id| (Reverse(tree.nodes[id].used), id));
    Ok(include.into_iter().map(Row::plain).collect())
}
