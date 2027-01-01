//! Millisecond, zero-content-I/O safety inspection on the in-memory scan tree
//! before presenting a recycle confirmation dialog.
use super::*;
use std::cmp::Reverse;

const RECENT_DAYS: i64 = 7;

pub(super) struct Assessment {
    pub caution: bool,
    pub banner: String,
    pub details: Vec<(String, String)>,
    pub footer: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PersonalKind {
    Document,
    Media,
    Code,
    Secret,
}
impl PersonalKind {
    fn label(self) -> &'static str {
        match self {
            Self::Document => "文档",
            Self::Media => "照片/设计稿",
            Self::Code => "代码/仓库",
            Self::Secret => "密钥/数据库",
        }
    }
}

fn standard_cache_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "node_modules"
            | "target"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".gradle"
            | ".npm"
            | ".pnpm-store"
            | ".yarn"
            | ".cargo"
            | ".nuget"
            | "temp"
            | "tmp"
            | "cache"
            | "caches"
            | "gpucache"
            | "code cache"
            | "crashdumps"
    )
}

fn personal_kind(name: &str, dir: bool) -> Option<PersonalKind> {
    let lower = name.to_ascii_lowercase();
    if dir {
        return matches!(lower.as_str(), ".git" | ".hg" | ".svn").then_some(PersonalKind::Code);
    }
    if lower == ".env" || lower.starts_with(".env.") {
        return Some(PersonalKind::Secret);
    }
    let (_, ext) = lower.rsplit_once('.')?;
    match ext {
        "doc" | "docx" | "xls" | "xlsx" | "xlsm" | "ppt" | "pptx" | "pdf" | "md" | "txt"
        | "rtf" | "csv" | "odt" | "ods" | "odp" | "wps" | "et" | "dps" | "pages" | "numbers"
        | "keynote" | "epub" => Some(PersonalKind::Document),
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "raw" | "cr2" | "nef" | "arw" | "dng"
        | "psd" | "psb" | "ai" | "fig" | "sketch" | "xd" | "blend" | "dwg" => {
            Some(PersonalKind::Media)
        }
        "rs" | "py" | "ts" | "tsx" | "js" | "jsx" | "java" | "kt" | "go" | "c" | "cpp" | "h"
        | "hpp" | "cs" | "swift" | "dart" | "vue" | "svelte" | "sql" => Some(PersonalKind::Code),
        "kdbx" | "pem" | "key" | "pfx" | "p12" | "jks" | "db" | "sqlite" | "sqlite3" => {
            Some(PersonalKind::Secret)
        }
        _ => None,
    }
}

#[derive(Default)]
struct BinConfig {
    nuke_on_delete: bool,
    max_bytes: Option<u64>,
}

#[cfg(not(test))]
fn recycle_bin_config(path: &Path) -> Option<BinConfig> {
    use crate::data::wide;
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        Storage::FileSystem::GetVolumeNameForVolumeMountPointW,
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
    };
    let root = path.ancestors().last()?;
    let mut root_str = root.to_string_lossy().into_owned();
    if !root_str.ends_with('\\') {
        root_str.push('\\');
    }
    let mut vol = [0u16; 64];
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(
            wide(&root_str).as_ptr(),
            vol.as_mut_ptr(),
            vol.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = vol.iter().position(|&c| c == 0).unwrap_or(0);
    let guid_str = String::from_utf16_lossy(&vol[..len]);
    let start = guid_str.find('{')?;
    let end = guid_str[start..].find('}')? + start + 1;
    let subkey = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{}",
        &guid_str[start..end]
    );
    let read_dword = |name: &str| -> Option<u32> {
        let mut val = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(&subkey).as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut val as *mut u32).cast(),
                &mut size,
            )
        };
        (status == ERROR_SUCCESS).then_some(val)
    };
    let nuke_on_delete = read_dword("NukeOnDelete").unwrap_or(0) != 0;
    let max_bytes = read_dword("MaxCapacity")
        .filter(|&mb| mb > 0)
        .map(|mb| u64::from(mb) * MIB);
    Some(BinConfig {
        nuke_on_delete,
        max_bytes,
    })
}

#[cfg(test)]
fn recycle_bin_config(_path: &Path) -> Option<BinConfig> {
    None
}

pub(super) fn assess(tree: &Index, target: &Target, now: i64) -> Assessment {
    assess_with_bin(tree, target, now, recycle_bin_config(&target.file.path))
}

fn assess_with_bin(
    tree: &Index,
    target: &Target,
    now: i64,
    bin: Option<BinConfig>,
) -> Assessment {
    let id = target.node;
    let node = &tree.nodes[id];
    let size_text = view::bytes(target.allocated);
    let mut details = Vec::new();
    let mut warnings = Vec::new();
    let mut assurances = Vec::new();

    if node.dir() {
        let mut total_items = 0usize;
        let mut personal_count = 0usize;
        let mut kinds = [false; 4];
        let mut examples: Vec<String> = Vec::new();
        let mut newest = 0i64;
        let mut top_files: Vec<(u64, usize)> = Vec::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            for child in tree.children(cur) {
                let cn = &tree.nodes[child];
                total_items += 1;
                if !cn.dir() {
                    let t = cn.time();
                    if t > newest {
                        newest = t;
                    }
                }
                let name = tree.label(child);
                if let Some(kind) = personal_kind(&name, cn.dir()) {
                    personal_count += 1;
                    kinds[kind as usize] = true;
                    if examples.len() < 2 {
                        examples.push(name);
                    }
                }
                if cn.dir() {
                    stack.push(child);
                } else if cn.used > 0 {
                    let pos = top_files
                        .partition_point(|&(bytes, idx)| (Reverse(bytes), idx) < (Reverse(cn.used), child));
                    if pos < 3 {
                        top_files.insert(pos, (cn.used, child));
                        top_files.truncate(3);
                    }
                }
            }
        }
        if newest == 0 {
            newest = node.time();
        }
        details.push((
            format!("{} · {}（共 {} 项）", target.file.label(), size_text, total_items),
            target.file.path.to_string_lossy().into_owned(),
        ));
        for (bytes, fid) in top_files {
            let rel = tree
                .path(fid)
                .strip_prefix(&target.file.path)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| tree.label(fid));
            details.push((
                format!("主要文件 · {} · {}", tree.label(fid), view::bytes(bytes)),
                rel,
            ));
        }
        if personal_count > 0 {
            let kind_names = [
                PersonalKind::Document,
                PersonalKind::Media,
                PersonalKind::Code,
                PersonalKind::Secret,
            ]
            .into_iter()
            .filter(|k| kinds[*k as usize])
            .take(2)
            .map(PersonalKind::label)
            .collect::<Vec<_>>()
            .join("/");
            let sample = if examples.is_empty() {
                String::new()
            } else {
                format!("（如 {}）", examples.join("、"))
            };
            warnings.push(format!("内含 {personal_count} 个{kind_names}{sample}"));
        } else if standard_cache_dir(&target.file.label()) {
            assurances.push("通用缓存或构建产物，通常可自动重建".to_owned());
        } else {
            assurances.push("无常见个人文档或照片".to_owned());
        }
        if newest > 0 && now > 0 {
            let days = (now - newest).max(0) / scan::DAY;
            if days < RECENT_DAYS {
                if let Some(age) = view::relative_age(newest, now) {
                    warnings.push(format!("目录内最近修改于 {age}"));
                }
            } else if let Some(age) = view::relative_age(newest, now) {
                assurances.push(format!("已 {age}未修改").replace("前未修改", "未修改"));
            }
        }
    } else {
        details.push((
            format!("{} · {}", target.file.label(), size_text),
            target.file.path.to_string_lossy().into_owned(),
        ));
        if let Some(keep) = &target.keep {
            let age = view::relative_age(keep.changed_at(), now)
                .map(|v| format!(" · {v}"))
                .unwrap_or_default();
            details.push((
                format!("已保留原件（内容完全一致）{age}"),
                keep.path.to_string_lossy().into_owned(),
            ));
            assurances.push("已保留另一份完全一致的原件".to_owned());
        } else if let Some(kind) = personal_kind(&target.file.label(), false) {
            warnings.push(format!("属于{}文件，请确认不再需要", kind.label()));
        }
        let stamp = node.time();
        if stamp > 0 && now > 0 {
            let days = (now - stamp).max(0) / scan::DAY;
            if days < RECENT_DAYS {
                if let Some(age) = view::relative_age(stamp, now) {
                    warnings.push(format!("最近修改于 {age}"));
                }
            } else if let Some(age) = view::relative_age(stamp, now) {
                assurances.push(format!("上次修改：{age}"));
            }
        }
    }

    let mut direct_delete_risk = false;
    let footer = if let Some(cfg) = bin {
        if cfg.nuke_on_delete {
            direct_delete_risk = true;
            warnings.push("该盘已设为跳过回收站直接永久删除".to_owned());
            format!("注意：该盘不会移入回收站，确认后将直接永久删除（释放 {size_text}）")
        } else if let Some(max) = cfg.max_bytes.filter(|&m| target.allocated > m) {
            direct_delete_risk = true;
            warnings.push(format!("超出该盘回收站上限（{}）", view::bytes(max)));
            format!(
                "文件超过该盘回收站上限（{}），系统可能会提示永久删除",
                view::bytes(max)
            )
        } else {
            format!("将移入 Windows 回收站（随时可还原）· 释放 {size_text}")
        }
    } else {
        format!("将移入 Windows 回收站（随时可还原）· 释放 {size_text}")
    };

    let caution = !warnings.is_empty() || direct_delete_risk;
    let banner = if caution {
        format!("⚠ {}", warnings.join(" · "))
    } else if !assurances.is_empty() {
        format!("✓ {}", assurances.join(" · "))
    } else {
        "✓ 非系统文件 · 移入回收站后随时可还原".to_owned()
    };

    Assessment {
        caution,
        banner,
        details,
        footer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::{Duration, SystemTime}};

    #[test]
    fn safety_assessment_flags_personal_files_recent_edits_and_bin_limits() {
        let base = std::env::temp_dir().join(format!("mori-safety-{}", draft::id().unwrap()));
        let folder = base.join("project");
        let cache = base.join("node_modules");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let doc = folder.join("合同终稿.pdf");
        let big = folder.join("dump.bin");
        let old_tmp = cache.join("blob.cache");
        fs::write(&doc, vec![1u8; 4096]).unwrap();
        fs::write(&big, vec![2u8; 128 * 1024]).unwrap();
        fs::write(&old_tmp, vec![3u8; 64 * 1024]).unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(120 * 86400);
        fs::OpenOptions::new().write(true).open(&old_tmp).unwrap().set_modified(old_time).unwrap();

        let vol = Volume::read(base.clone()).unwrap();
        let job = Work::new(0);
        let tree = scan::scan(vol, &job).unwrap();
        let now = planner::now();

        let cache_id = tree.resolve(&cache).unwrap();
        let cache_assess = assess_with_bin(&tree, &Target::new(&tree, cache_id, None), now, None);
        assert!(!cache_assess.caution);
        assert!(cache_assess.banner.contains("自动重建"));

        let folder_id = tree.resolve(&folder).unwrap();
        let folder_target = Target::new(&tree, folder_id, None);
        let risky = assess_with_bin(&tree, &folder_target, now, None);
        assert!(risky.caution);
        assert!(risky.banner.contains("文档"));
        assert!(risky.banner.contains("合同终稿.pdf"));
        assert!(risky.details.iter().any(|(t, _)| t.contains("dump.bin")));

        let tmp_id = tree.resolve(&old_tmp).unwrap();
        let tmp_target = Target::new(&tree, tmp_id, None);
        let safe = assess_with_bin(
            &tree,
            &tmp_target,
            now,
            Some(BinConfig { nuke_on_delete: false, max_bytes: Some(100 * MIB) }),
        );
        assert!(!safe.caution);
        assert!(safe.banner.starts_with("✓"));

        let over_bin = assess_with_bin(
            &tree,
            &tmp_target,
            now,
            Some(BinConfig { nuke_on_delete: false, max_bytes: Some(1024) }),
        );
        assert!(over_bin.caution);
        assert!(over_bin.banner.contains("回收站上限"));

        let kept = Target::new(&tree, tmp_id, Some(tree.file(tree.resolve(&big).unwrap())));
        let dup_safe = assess_with_bin(&tree, &kept, now, None);
        assert!(!dup_safe.caution);
        assert!(dup_safe.banner.contains("原件"));
        assert!(dup_safe.details.iter().any(|(t, _)| t.contains("已保留原件")));

        for f in [doc, big, old_tmp] {
            fs::remove_file(f).unwrap();
        }
        for d in [folder, cache, base] {
            fs::remove_dir(d).unwrap();
        }
    }
}
