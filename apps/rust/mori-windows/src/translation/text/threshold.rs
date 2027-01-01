//! Keep the threshold and the duration of a limit violation distinct.
use super::Result;

// "exceeds the limit for more than N consecutive days" has two different
// comparisons. Bind the time to the *predicate*, not to the limit itself.
// Only project a duration onto one verified, unambiguous target predicate.
struct Duration<'a> {
    start: usize,
    end: usize,
    number: &'a str,
    period: Option<char>,
    unit: &'static str,
    bound: &'static str,
}
impl<'a> Duration<'a> {
    fn parse(s: &'a str) -> Option<Self> {
        if !s.contains(" consecutive ") {
            return None;
        }
        let lower = s.to_ascii_lowercase();
        if !lower
            .split_ascii_whitespace()
            .any(|w| matches!(w, "if" | "unless" | "when"))
        {
            return None;
        }
        let mut verbs = lower.match_indices(" exceed").filter_map(|(i, _)| {
            let tail = &lower[i + 1..];
            let noun = tail
                .strip_prefix("exceeds ")
                .or_else(|| tail.strip_prefix("exceed "))?;
            Some((i, noun))
        });
        let (at, tail) = verbs.next()?;
        if verbs.next().is_some()
            || ["not", "never", "n't"]
                .iter()
                .any(|v| lower[..at].ends_with(v))
        {
            return None;
        }
        let (limit, rest) = tail.split_once(" for ")?;
        let name = limit
            .strip_prefix("the ")
            .or_else(|| limit.strip_prefix("its "))
            .unwrap_or(limit);
        let (period, head) = if let Some((adj, noun)) = name.split_once(' ') {
            let key = match adj {
                "monthly" => '月',
                "daily" => '日',
                "weekly" => '周',
                "annual" => '年',
                _ => return None,
            };
            (Some(key), noun)
        } else {
            (None, name)
        };
        if !matches!(head, "limit" | "quota" | "threshold" | "cap") {
            return None;
        }
        let start = s.len() - rest.len() - 5;
        let (count, bound) = ["more than ", "over ", "at least "]
            .into_iter()
            .find_map(|p| {
                rest.strip_prefix(p)
                    .map(|v| (v, if p == "at least " { "至少" } else { "逾" }))
            })?;
        let (n, time) = count.split_once(" consecutive ")?;
        if n.is_empty()
            || n.len() > 6
            || n.starts_with('0')
            || !n.bytes().all(|v| v.is_ascii_digit())
        {
            return None;
        }
        let (remaining, unit) = [
            ("days", "天"),
            ("weeks", "周"),
            ("months", "个月"),
            ("hours", "小时"),
        ]
        .into_iter()
        .find_map(|(en, cn)| time.strip_prefix(en).map(|tail| (tail, cn)))?;
        if !remaining.is_empty() && !remaining.starts_with([',', '.', ';', '!', '?']) {
            return None;
        }
        Some(Self {
            start,
            period,
            end: s.len() - remaining.len(),
            number: &s[s.len() - count.len()..s.len() - count.len() + n.len()],
            unit,
            bound,
        })
    }
    fn restore(&self, answer: &str) -> Option<String> {
        let mut predicates = answer.match_indices('超').filter_map(|(i, _)| {
            let tail = &answer[i..];
            let noun = tail
                .strip_prefix("超过")
                .or_else(|| tail.strip_prefix("超出"))?;
            let prefix = ["月度", "每月", "每日", "每天", "每周", "每年", "年度"]
                .into_iter()
                .find(|v| noun.starts_with(v))
                .unwrap_or("");
            let noun = &noun[prefix.len()..];
            let name = ["上限", "配额", "限额", "限制", "阈值"]
                .into_iter()
                .find(|v| noun.starts_with(v))?;
            let end = i + "超过".len() + prefix.len() + name.len();
            Some((i, end))
        });
        let (start, end) = predicates.next()?;
        if predicates.next().is_some()
            || answer[..start].ends_with(['没', '不', '未'])
            || !(answer[end..].is_empty()
                || answer[end..].starts_with(['，', '。', ',', '.', '；', '！', '？', '时']))
        {
            return None;
        }
        let head = &answer[start + "超过".len()..end];
        if self
            .period
            .is_some_and(|p| !head.contains(p) && !(p == '日' && head.contains('天')))
        {
            return None;
        }
        let head = if head == "限制" { "上限" } else { head };
        let mut out = answer.to_owned();
        out.replace_range(
            start..end,
            &format!("连续超出{}{}{}{}", head, self.bound, self.number, self.unit),
        );
        Some(out)
    }
}

pub(super) fn duration(
    s: &str,
    run: &mut impl FnMut(&str) -> Result<String>,
) -> Result<Option<String>> {
    let Some(duration) = Duration::parse(s) else {
        return Ok(None);
    };
    let mut core = s.to_owned();
    core.replace_range(duration.start..duration.end, "");
    if core.contains("remains unresolved for another ") {
        core = core.replace(
            "remains unresolved for another ",
            "is still unresolved after another ",
        );
    }
    Ok(duration.restore(&run(&core)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_and_duration_are_different_comparisons() {
        for (bound, expected) in [("more than", "逾"), ("at least", "至少"), ("over", "逾")] {
            let src=format!("If usage exceeds the daily limit for {bound} 4 consecutive days, notify X1 within 24 hours.");
            let mut calls = 0;
            let answer = duration(&src, &mut |s| {
                calls += 1;
                assert_eq!(
                    s,
                    "If usage exceeds the daily limit, notify X1 within 24 hours."
                );
                Ok("如果使用量超过每日限额，请在24小时内通知X1。".into())
            })
            .unwrap()
            .unwrap();
            assert_eq!(
                answer,
                format!("如果使用量连续超出每日限额{expected}4天，请在24小时内通知X1。")
            );
            assert_eq!(calls, 1);
        }
    }
    #[test]
    fn no_guessing_across_thresholds_periods_or_negation() {
        for src in [
            "If usage does not exceed the limit for over 7 consecutive days, continue.",
            "If A exceeds the cap for over 7 consecutive days and B exceeds its cap, stop.",
            "If free space exceeds the limit for less than 2 consecutive days, continue.",
        ] {
            assert!(Duration::parse(src).is_none());
        }
        let rule = Duration::parse(
            "When usage exceeds the daily limit for at least 3 consecutive days, alert the user.",
        )
        .unwrap();
        for reply in [
            "如超出每月限额，则提醒。",
            "若未超过每日限额，请提醒。",
            "超过每日限额，或超过每日上限。",
            "请提醒用户。",
        ] {
            assert!(rule.restore(reply).is_none(), "{reply}");
        }
    }
}
