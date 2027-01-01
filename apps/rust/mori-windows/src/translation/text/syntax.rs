//! Context adjustments for the local model. Call only on masked text.
//! Keep names, literals, normal prose and the source displayed in the UI intact.
use super::{conditions, Result};
use std::borrow::Cow;

// A long attributive clause may lose the effect of a fault entirely. Restate
// a complete "解决了 A 导致 B 的问题" clause with an explicit subject and result.
// Leave a negation, an uncertain cause, or a second predicate untouched.
fn causal(s: &str) -> Option<String> {
    let (head, tail) = s.split_once("的问题")?;
    if !tail.is_empty()
        && !["。", "；", "，但", "，不过", "，然而"]
            .iter()
            .any(|p| tail.starts_with(p))
    {
        return None;
    }
    let start = ["解决了", "修复了"]
        .iter()
        .filter_map(|v| head.rfind(v).map(|i| i + v.len()))
        .max()?;
    let body = &head[start..];
    if body.len() > 240
        || body.contains(['，', '。', '；', '、', ',', ';', '：', '“', '”'])
        || [
            "可能",
            "不会",
            "并非",
            "没有",
            "避免",
            "防止",
            "是否",
            "无法确定",
        ]
        .iter()
        .any(|v| body.contains(v))
        || body.starts_with(['由', '因'])
    {
        return None;
    }
    let (cause, effect) = body.split_once("导致")?;
    if cause.chars().count() < 5
        || effect.chars().count() < 2
        || effect.contains("导致")
        || cause.ends_with(['会', '易', '能', '可', '未', '不'])
    {
        return None;
    }
    Some(format!(
        "{}一个问题，即{cause}会导致{effect}{tail}",
        &head[..start]
    ))
}

fn chinese_source(s: &str) -> Cow<'_, str> {
    if let Some(restated) = causal(s) {
        return Cow::Owned(conditions::chinese(&restated).into_owned());
    }
    conditions::chinese(s)
}

fn english_source(s: &str) -> Cow<'_, str> {
    // “N consecutive days” between two comparisons competes with the
    // surrounding limits. Move only the modifier, not the quantity.
    if s.contains(" consecutive ") {
        for unit in ["days", "hours", "months", "weeks", "years"] {
            let pattern = format!(" consecutive {unit}");
            if let Some((left, right)) = s.split_once(&pattern) {
                if left.ends_with(|c: char| c.is_ascii_digit())
                    && !right.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-')
                {
                    return Cow::Owned(format!("{left} {unit} in a row{right}"));
                }
            }
        }
    }
    conditions::english(s)
}

const POLARITY: &str = "未能确认操作的否定含义，请核对原文或切换服务。";

// Only explicit negative instructions about actions qualify. Idioms such as
// "do not hesitate" should freely translate to an affirmative invitation.
fn alternate(s: &str, zh: bool, answer: &str) -> Option<String> {
    if zh {
        if !s.contains("not ") && !s.contains("NOT ") && !s.contains("Not ") {
            return None;
        }
        let lower = s.to_ascii_lowercase();
        for (at, _) in lower.match_indices("do not ") {
            let prefix = lower[..at].trim_end();
            if !prefix.is_empty()
                && !prefix.ends_with([',', ';', ':'])
                && !prefix.ends_with("please")
                && !prefix.ends_with(" and")
                && !prefix.ends_with(" but")
            {
                continue;
            }
            let verb = lower[at + 7..]
                .split(|c: char| !c.is_ascii_alphabetic())
                .next()?;
            let action = match verb {
                "change" => "更改",
                "modify" => "修改",
                "delete" => "删除",
                "overwrite" => "覆盖",
                "remove" => "移除",
                "share" => "分享",
                "send" => "发送",
                "submit" => "提交",
                "forward" => "转发",
                "retry" => "重试",
                "transfer" => "转移",
                "upload" => "上传",
                "publish" => "发布",
                "cancel" => "取消",
                "replace" => "替换",
                _ => continue,
            };
            // A negative in the condition ("if the backup is not ready")
            // says nothing about the polarity of the following action.
            let mut predicates = answer.match_indices(action);
            let scope = match predicates.next() {
                Some((i, _)) if predicates.next().is_none() => answer[..i]
                    .rsplit(['，', ',', '。', '；', ';'])
                    .next()
                    .unwrap_or(""),
                _ => answer,
            };
            if scope.contains([
                '不', '无', '勿', '别', '禁', '未', '免', '莫', '非', '拒', '停', '避',
            ]) {
                continue;
            }
            return Some(format!("{}don't {}", &s[..at], &s[at + 7..]));
        }
    } else if s.contains("请勿") || s.contains("请不要") {
        let lower = answer.to_ascii_lowercase();
        if lower.split(|c: char| !c.is_ascii_alphabetic()).any(|word| {
            matches!(
                word,
                "no" | "not"
                    | "never"
                    | "without"
                    | "avoid"
                    | "refrain"
                    | "cannot"
                    | "prohibited"
                    | "unless"
                    | "forbidden"
                    | "stop"
            )
        }) || lower.contains("n't")
            || lower.contains("n’t")
        {
            return None;
        }
        for phrase in ["请勿", "请不要"] {
            if let Some((left, right)) = s.split_once(phrase) {
                if [
                    "删除", "移除", "覆盖", "发送", "提交", "分享", "转发", "重试", "上传", "取消",
                    "替换",
                ]
                .iter()
                .any(|p| right.starts_with(p))
                {
                    return Some(format!("{left}不要{right}"));
                }
            }
        }
    }
    None
}

// Fix only collocations supported by both sides. Work before unmasking so
// quoted code, filenames and recipient strings cannot be edited here.
pub(super) fn polish(source: &str, zh: bool, answer: &mut String) {
    conditions::polish(source, zh, answer);
    let phrases: &[(&str, &str, &str)] = if zh {
        &[
            ("charge your card", "向您收取卡费用", "从您的卡中扣款"),
            ("before then", "在该前任何时间", "在此之前随时"),
            ("amount is correct", "金额为正确，", "金额无误，"),
        ]
    } else {
        &[
            (
                "生效",
                "to make these changes effective",
                "for these changes to take effect",
            ),
            (
                "旧版本",
                "previously installed an older version",
                "installed an earlier version",
            ),
            (
                "扫描件",
                "the signed and stamped contract scan",
                "a scanned copy of the signed and stamped contract",
            ),
        ]
    };
    for &(context, old, new) in phrases {
        if source.contains(context) {
            if let Some(index) = answer.find(old) {
                answer.replace_range(index..index + old.len(), new);
            }
        }
    }
    if zh {
        if source.contains("lose access to") && answer.contains("访问权限") {
            if let Some(at) = answer.find("丢失对") {
                answer.replace_range(at..at + "丢失".len(), "失去");
            }
        }
        // A parenthetical contrast sometimes gets repeated at the main
        // predicate. Keep an explicit second contrast if the author wrote it.
        if answer.contains("，但由于")
            && source.contains(" as soon as ")
            && source.matches(" but ").count() == 1
            && !source.contains("however")
        {
            if let Some((left, _)) = answer.split_once("，但一旦") {
                if left
                    .rsplit('。')
                    .next()
                    .is_some_and(|v| v.contains("，但由于"))
                {
                    let i = left.len();
                    answer.replace_range(i..i + "，但".len(), "。");
                }
            }
        }
    } else if source.contains("解决了") && source.contains("导致") && source.contains("的问题")
    {
        if let Some(i) = answer.find("solves the problem that ") {
            let end = i + "solves the problem that ".len();
            if let Some((left, _)) = answer[end..].split_once(" will cause ") {
                if !left.contains([',', '.', ';']) && !source.contains("将会") {
                    let start = end + left.len();
                    answer.replace_range(start..start + " will".len(), " would");
                }
            }
            answer.replace_range(i..end, "fixes an issue where ");
        }
    }
}

pub(super) fn infer(
    s: &str,
    zh: bool,
    run: &mut impl FnMut(&str) -> Result<String>,
) -> Result<String> {
    let input = if zh {
        english_source(s)
    } else {
        chinese_source(s)
    };
    let mut answer = if zh && s.contains(" consecutive ") {
        match super::threshold::duration(s, run)? {
            Some(value) => value,
            None => run(&input)?,
        }
    } else {
        run(&input)?
    };
    if let Some(retry) = alternate(&input, zh, &answer) {
        answer = run(&retry)?;
        if alternate(&input, zh, &answer).is_some() {
            return Err(POLARITY);
        }
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rephrase_only_explicit_causes() {
        let clause = "更新修复了上传大文件时切换账户导致程序崩溃的问题，但需要重新启动。";
        assert!(chinese_source(clause).contains("上传大文件时切换账户会导致程序崩溃"));
        for ambiguous in [
            "正在调查什么导致程序崩溃的问题。",
            "修复了后端可能导致连接中断的问题。",
            "解决了上传大文件并不会导致数据丢失的问题。",
        ] {
            assert_eq!(chinese_source(ambiguous), ambiguous);
        }
        assert_eq!(
            english_source("within 7 consecutive days."),
            "within 7 days in a row."
        );
        assert_eq!(
            english_source("They have consecutive days off."),
            "They have consecutive days off."
        );
    }

    #[test]
    fn avoid_duplicate_contrasts_but_preserve_the_authors_two_contrasts() {
        let mut v = "原定于今天发布，但由于材料不全而推迟，但一旦核对完毕就发布。".to_owned();
        let original = v.clone();
        polish(
            "Scheduled but delayed, but ready as soon as possible.",
            true,
            &mut v,
        );
        assert_eq!(v, original);
        polish(
            "Scheduled but delayed, it will appear as soon as we finish.",
            true,
            &mut v,
        );
        assert!(v.contains("推迟。一旦核对"));
        let mut en="It solves the problem that saving will cause a crash, but the app will cause a restart.".to_owned();
        polish("解决了保存导致崩溃的问题，但应用会重启。", false, &mut en);
        assert!(en.contains("where saving would cause a crash, but the app will cause a restart."));
    }
    #[test]
    fn retry_one_unambiguous_lost_prohibition_not_an_idiom() {
        let mut n = 0;
        let value = infer(
            "If the backup failed, do not delete the files.",
            true,
            &mut |s| {
                n += 1;
                if n == 1 {
                    return Ok("如果备份不成功，请删除文件。".into());
                }
                assert!(s.contains("don't delete"));
                Ok("如果备份不成功，请勿删除文件。".into())
            },
        )
        .unwrap();
        assert_eq!(n, 2);
        assert!(value.contains("勿删"));
        let mut n = 0;
        assert_eq!(
            infer("请不要覆盖备份。", false, &mut |_| {
                n += 1;
                Ok("Overwrite the backup.".into())
            }),
            Err(POLARITY)
        );
        assert_eq!(n, 2);
        assert_eq!(
            infer("Do not hesitate to call.", true, &mut |_| Ok(
                "欢迎随时来电。".into()
            ))
            .as_deref(),
            Ok("欢迎随时来电。")
        );
    }
}
