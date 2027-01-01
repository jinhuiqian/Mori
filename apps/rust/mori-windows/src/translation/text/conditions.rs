//! Disambiguate conditional handoffs and omitted objects within the current
//! masked source. Never carry names or roles across separate selections.
use std::borrow::Cow;

// Resolve an omitted object only when an explicit counted pair is present.
// A recipient, team, or a choice between different object types is not a pair.
fn pair(prefix: &str, classifier: Option<&str>) -> Option<&'static str> {
    let mut selected = None;
    // A second counted group is competing evidence, even when its noun
    // is not in our vocabulary.
    if ["两个", "两份", "两张", "两段", "两项", "两条", "两套"]
        .iter()
        .map(|k| prefix.matches(k).count())
        .sum::<usize>()
        != 1
    {
        return None;
    }
    for item in [
        "两个版本",
        "两份文件",
        "两个文件",
        "两份合同",
        "两份协议",
        "两份报告",
        "两份文档",
        "两个文档",
        "两份报价单",
        "两张发票",
        "两张图片",
        "两段文字",
        "两份表格",
    ] {
        if prefix.contains(item) && classifier.is_none_or(|c| item.starts_with(c)) {
            if selected.is_some() {
                return None;
            }
            selected = Some(item);
        }
    }
    selected
}

fn merge_object(s: &str) -> Option<String> {
    let (at, verb) = ["是否需要合并", "是否应该合并", "是否合并"]
        .into_iter()
        .find_map(|key| s.find(key).map(|i| (i, key)))?;
    let prefix = &s[..at];
    let rest = &s[at + verb.len()..];
    let rest = rest.strip_prefix("它们").unwrap_or(rest);
    if !rest.is_empty() && !rest.starts_with(['。', '，', '；', '？']) {
        return None;
    }
    let clause = prefix.rsplit(['。', '！', '？', '；']).next()?;
    let object = pair(clause, None)?;
    let prefix = prefix
        .strip_suffix("以便确认")
        .map_or(Cow::Borrowed(prefix), |p| Cow::Owned(format!("{p}以确定")));
    if let Some(other) = rest.strip_prefix("，或者是否应该") {
        return Some(format!("{prefix}是合并这{object}还是{other}"));
    }
    Some(format!("{prefix}{verb}这{object}{rest}"))
}
fn counted_reference(s: &str) -> Option<String> {
    if !s.contains("的那") {
        return None;
    }
    for classifier in ["份", "张", "个"] {
        let Some((left, right)) = s.split_once(&format!("的那{classifier}")) else {
            continue;
        };
        if !left.ends_with("修改后")
            && !left.ends_with("更新后")
            && !left.ends_with("较新")
            && !left.ends_with("修订后")
        {
            continue;
        }
        let start = left
            .rmatch_indices(['。', '！', '？', '；'])
            .nth(1)
            .map_or(0, |(i, c)| i + c.len());
        let item = pair(&left[start..], Some(&format!("两{classifier}")))?;
        let name = item.strip_prefix('两')?.strip_prefix(classifier)?;
        return Some(format!("{left}的{name}{right}"));
    }
    None
}

// A parallel if/else can drop the subject in Chinese. Only carry the system
// across a semicolon when the same workflow object continues in that branch.
fn carry_subject(s: &str) -> Option<String> {
    let (first, second) = s.split_once('；')?;
    if !first.starts_with("如果") || !first.contains("，系统会") || !second.starts_with("如果")
    {
        return None;
    }
    let (test, rest) = second.split_once("，则会将其")?;
    if !rest.starts_with("退回") || test.contains('，') {
        return None;
    }
    let mut nouns = ["申请", "订单", "报告", "工单", "表格"]
        .into_iter()
        .filter(|noun| first.contains(&format!("将{noun}")));
    let noun = nouns.next()?;
    if nouns.next().is_some() {
        return None;
    }
    let rest = rest.replace("，并告知具体原因", "并说明具体原因");
    Some(format!("{first}；{test}，系统会将{noun}{rest}"))
}
pub(super) fn chinese(s: &str) -> Cow<'_, str> {
    let mut value = (if s.contains("合并") {
        merge_object(s)
    } else {
        None
    })
    .or_else(|| counted_reference(s))
    .or_else(|| carry_subject(s))
    .map_or(Cow::Borrowed(s), Cow::Owned);
    if (s.contains("发送给") || s.contains("转交给")) && value.contains("，由其确认是否")
    {
        value = Cow::Owned(value.replace("，由其确认是否", "，请对方确认是否"));
    }
    if s.starts_with("请") && s.contains("如果") && value.contains("，就把") {
        value = Cow::Owned(value.replace("，就把", "，请将"));
    }
    for (old, new) in [
        ("，由他决定是", "，让他决定是"),
        ("，由她决定是", "，让她决定是"),
        ("仓库负责人", "仓库主管"),
        ("邮件主题中", "邮件主题行中"),
        ("签字盖章后的", "已签字盖章的"),
        ("以便确认是否需要", "以确定是否需要"),
    ] {
        if value.contains(old) {
            value = Cow::Owned(value.replace(old, new));
        }
    }
    value
}

fn handoff(s: &str) -> Option<String> {
    let (main, tail) = s.split_once(", which will review it and ")?;
    let (_, recipient) = main.rsplit_once(" to ")?;
    if !recipient.starts_with("the ")
        || recipient.len() > 48
        || !recipient.ends_with(" team")
            && !recipient.ends_with(" department")
            && !recipient.ends_with(" committee")
        || !recipient
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b == b' ')
    {
        return None;
    }
    let (action, condition) = tail.strip_suffix('.')?.split_once(" if ")?;
    if !action.starts_with("notify ")
        || condition.contains([',', '.', ';', '?'])
        || condition.contains(" unless ")
    {
        return None;
    }
    if !main.contains("forward ") && !main.contains("send ") {
        return None;
    }
    if main
        .split_ascii_whitespace()
        .any(|word| matches!(word, "not" | "never" | "cannot") || word.ends_with("n't"))
    {
        return None;
    }
    Some(format!(
        "{main} for review. If {condition}, {recipient} will {action}."
    ))
}

pub(super) fn english(s: &str) -> Cow<'_, str> {
    let mut input = handoff(s).map_or(Cow::Borrowed(s), Cow::Owned);
    if let Some((left, right)) = input.split_once("ask them to explain why") {
        if right.is_empty() || right.starts_with(['.', ',', ';']) || right.starts_with(" before ") {
            input = Cow::Owned(format!("{left}ask them for an explanation{right}"));
        }
    }
    // Negate only an imperative, never "do not leave them as they are".
    for (phrase, action) in [
        (
            "leave them as they are",
            if s.contains("the two files") {
                "do not change either file"
            } else {
                "do not modify them"
            },
        ),
        ("leave it as it is", "do not modify it"),
    ] {
        if let Some(i) = input.find(phrase) {
            let prior = input[..i].trim_end();
            if prior.is_empty() || prior.ends_with([',', ';']) || prior.ends_with(", please") {
                input.to_mut().replace_range(i..i + phrase.len(), action);
            }
        }
    }
    for (old, new) in [
        (
            "at the rate shown when you signed up",
            "at the rate displayed at registration",
        ),
        (
            "at the price shown when you signed up",
            "at the price displayed at registration",
        ),
        (
            "ask them to explain the reason",
            "ask them for an explanation",
        ),
    ] {
        if input.contains(old) {
            input = Cow::Owned(input.replace(old, new));
        }
    }
    input
}
// Coalesce grammatical repetitions, not arbitrary equal strings. Identical
// amounts, people or objects on opposite sides of a condition are meaningful.
fn replace_once(text: &mut String, from: &str, to: &str) {
    if let Some(i) = text.find(from) {
        text.replace_range(i..i + from.len(), to);
    }
}
fn chinese_result(s: &str, v: &mut String) {
    for object in ["其", "该", "此", "这", "它", "文件", "申请"] {
        if !v.contains("将将") {
            break;
        }
        replace_once(v, &format!("将将{object}"), &format!("会将{object}"));
    }
    if s.contains("both of them") && s.contains("two ") {
        for pair in ["两个版本", "两份文件", "两个文件", "两份合同", "两张图片"]
        {
            if v.matches(pair).count() == 2 {
                let second = v.rfind(pair).unwrap();
                if v[..second].ends_with("请将") || v[..second].ends_with("请把") {
                    v.replace_range(second..second + pair.len(), "两者都");
                }
            }
        }
    }
    if s.contains(" so that they can decide") && s.contains(" to the ") {
        replace_once(v, "以便他们决定", "由对方决定");
        if s.contains("keep them separate") {
            replace_once(v, "是否合并或将其分开", "是合并还是分别保留");
        }
    }
    if s.contains("ask them to explain") && s.contains("If they ") && v.contains("向他们寻求说明")
    {
        replace_once(v, "如果他们", "如果对方");
        replace_once(v, "进行进一步", "进一步");
        replace_once(v, "向他们寻求说明", "向其询问原因");
    }
    if s.contains("file with the same name") && s.contains("replace it") {
        replace_once(
            v,
            "是否要更换它、重命名或保留两个副本",
            "是要替换、重命名还是保留两个文件",
        );
        replace_once(v, "删除原件", "删除原文件");
    }
    if s.contains(" unless ") && v.contains("连续超出") {
        simplify_exception(s, v);
    }
    if s.contains(" in which case ") {
        if s.contains("before any charges are applied") && v.contains("才需支付") {
            replace_once(
                v,
                "，在这种情况下，我们会在收取任何费用前至少",
                "。如需扣费，我们会至少提前",
            );
        }
        replace_once(v, "，在这种情况下，", "。在这种情况下，");
    }
}
// Normalize a *single* negative exception without reordering either
// clause. A second exception or a negative inside the condition is ambiguous.
fn simplify_exception(s: &str, v: &mut String) {
    if s.matches(" unless ").count() != 1 {
        return;
    }
    let Some((left, body)) = v.split_once("除非") else {
        return;
    };
    let Some((condition, action)) = body.split_once("，否则") else {
        return;
    };
    if condition.contains(['，', '。', '；', '不'])
        || condition.contains('未') && !condition.ends_with("仍未解决")
    {
        return;
    }
    if left.is_empty() && s.starts_with("You will not be charged for ") {
        if let Some((fee, rest)) = action
            .strip_prefix("您不会因")
            .and_then(|a| a.split_once("被扣费"))
        {
            if fee.ends_with("费用") && !fee.contains('，') {
                *v = format!("只有{condition}，您才需支付{fee}{rest}");
            }
        }
    } else if s.contains("but we won't ") || s.contains("but we will not ") {
        if let Some(verb) = action.strip_prefix("我们不会") {
            if let Some(first) = left.strip_suffix("，但") {
                if s.contains("for another ") {
                    if let Some((subject, days)) = condition
                        .strip_suffix("天后仍未解决")
                        .and_then(|c| c.rsplit_once('在'))
                    {
                        if !subject.is_empty()
                            && !days.is_empty()
                            && days.bytes().all(|c| c.is_ascii_digit())
                        {
                            *v = format!(
                                "{first}。再过{days}天，如果{subject}仍未解决，我们才会{verb}"
                            );
                            return;
                        }
                    }
                }
                *v = format!("{first}。只有{condition}，我们才会{verb}");
            }
        }
    }
}

fn english_result(s: &str, v: &mut String) {
    if s.contains("法务部")
        && !s.contains("司法部")
        && (s.contains("合同") || s.contains("客户") || s.contains("公司"))
    {
        replace_once(v, "the Ministry of Justice", "the legal department");
    }
    // In an explicit alternative, start a new instruction instead of
    // joining two independent imperatives with a comma.
    if s.contains("否则请") {
        replace_once(v, ", otherwise please ", ". Otherwise, please ");
    }
    if s.contains("请先让") && s.contains("确认") {
        replace_once(
            v,
            "please let the legal department confirm it first",
            "please check with the legal department first",
        );
    }
    if s.contains("是否需要重新安排发货") {
        replace_once(
            v,
            "whether the rescheduling of the shipment is needed",
            "whether the shipment needs to be rescheduled",
        );
    }
    if s.contains("不需要再次") && s.contains('请') {
        replace_once(v, " and do not need to ", ". You do not need to ");
    }
    if s.contains("两个版本") && s.contains("先保留") {
        replace_once(
            v,
            "keep the two versions first",
            "keep both versions for now",
        );
    }
    if s.contains("如果审核通过") && s.contains("如果审核未通过") && s.contains("将申请转交")
    {
        replace_once(
            v,
            "If the audit is passed,",
            "If the application is approved,",
        );
        replace_once(v, "; if the audit is not passed,", ". If not,");
        if v.starts_with("If the application is approved, the system will ") {
            replace_once(
                v,
                "notify the applicant and transfer the application to",
                "notify the applicant and forward it to",
            );
            replace_once(
                v,
                "If not, the system will return the application to",
                "If not, the system will return it to",
            );
            replace_once(v, "and explain the specific reasons.", "and explain why.");
        }
    }
    if !s.contains("合并") || !s.contains("是否") {
        return;
    }
    // Only collapse the second mention of the exact counted object in
    // the decision clause. Keep distinct nouns and the first mention.
    for name in [
        "versions",
        "files",
        "documents",
        "contracts",
        "reports",
        "images",
    ] {
        if !v.contains(name) {
            continue;
        }
        let object = format!("the two {name}");
        let Some(i) = v.rfind(&object) else {
            continue;
        };
        let prefix = &v[..i];
        if prefix
            .rsplit(['.', '!', '?', ';'])
            .next()
            .is_none_or(|part| !part.contains(name))
        {
            continue;
        }
        if prefix.ends_with("whether ") {
            let after = &v[i + object.len()..];
            if let Some(tail) = [" should be merged", " need to be merged"]
                .iter()
                .find(|&&p| after.starts_with(p))
            {
                let phrase = if tail.starts_with(" need") {
                    "a merge is needed"
                } else {
                    "to merge them"
                };
                v.replace_range(i..i + object.len() + tail.len(), phrase);
            }
        } else if prefix.ends_with("whether they need to merge ") {
            v.replace_range(
                i - "they need to merge ".len()..i + object.len(),
                "to merge them",
            );
        } else if prefix.ends_with("whether to merge ") || prefix.ends_with("decide to merge ") {
            v.replace_range(i..i + object.len(), "them");
        }
    }
}
pub(super) fn polish(source: &str, zh: bool, value: &mut String) {
    if zh {
        chinese_result(source, value)
    } else {
        english_result(source, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_a_unique_in_scope_object() {
        assert!(
            chinese("把两个文件发送给审核人，以便确认是否需要合并。").contains("合并这两个文件")
        );
        assert!(
            chinese("请对比两份报告。如果没有变化，就把修改后的那份发给客户。")
                .contains("修改后的报告")
        );
        for s in [
            "两个部门正在讨论是否需要合并。",
            "比较两份合同和两份报告，看看是否需要合并。",
            "请打开两份报告。接下来讨论两个部门是否应该合并。",
            "查看两个文件中的两段文字，判断是否需要合并。",
            "查看两个文件，决定是否合并订单。",
            "两份报告已归档。再约时间开会。请将修改后的那份发给我。",
        ] {
            assert!(
                merge_object(s).is_none() && counted_reference(s).is_none(),
                "{s}"
            );
        }
        let mut text="Send the two documents to the manager to decide whether the two documents should be merged.".to_string();
        english_result("把两份文档发给经理，确认是否合并。", &mut text);
        assert_eq!(
            text,
            "Send the two documents to the manager to decide whether to merge them."
        );
    }

    #[test]
    fn bind_review_to_the_receiver_and_preserve_ambiguous_people() {
        let s="If approved, send it to the legal team, which will review it and notify the owner if changes are required.";
        assert_eq!(english(s),"If approved, send it to the legal team for review. If changes are required, the legal team will notify the owner.");
        let ambiguous = "If the customer calls the supplier, they can cancel.";
        assert_eq!(english(ambiguous), ambiguous);
        let mut v = "如果客户联系了供应商，他们可以取消。".to_owned();
        chinese_result(ambiguous, &mut v);
        assert!(v.contains("他们"));
        assert_eq!(
            english("Do not leave it as it is."),
            "Do not leave it as it is."
        );
        assert_eq!(
            english("If ready, leave them as they are."),
            "If ready, do not modify them."
        );
        let mut result = "经理将将申请交给同事。若同事不同意，经理将重新审核。".to_owned();
        chinese_result("The manager will forward the application.", &mut result);
        assert_eq!(
            result,
            "经理会将申请交给同事。若同事不同意，经理将重新审核。"
        );
    }

    #[test]
    fn keep_lower_bound_and_negative_exceptions_separate() {
        let mut answer =
            "除非您的账户连续超出上限至少3天，否则您不会因额外存储费用被扣费。".to_owned();
        simplify_exception("You will not be charged for storage unless your account exceeds the limit for at least 3 consecutive days.",&mut answer);
        assert_eq!(
            answer,
            "只有您的账户连续超出上限至少3天，您才需支付额外存储费用。"
        );
        let mut negative = "除非资料不全，否则我们不会拒绝。".to_owned();
        simplify_exception(
            "We will not reject unless the data is incomplete.",
            &mut negative,
        );
        assert_eq!(negative, "除非资料不全，否则我们不会拒绝。");
    }
}
