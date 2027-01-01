//! Search projections for the launcher's desktop-owned collections. Only
//! explicitly requested private scopes may produce task or clipboard rows.
use super::super::{
    draft::Day,
    planner::{self, Plan},
};
use super::*;
use std::cmp::Reverse;

fn preview<'a>(s: &'a str, budget: &mut usize) -> &'a str {
    // Reserve a first-line preview for every record, even near the end
    // of the 2,000-item library. Spend the rest on short searchable bodies.
    let cap = 384 + (*budget).min(4096 - 384);
    let mut end = s.len().min(cap);
    while !s.is_char_boundary(end) {
        end -= 1
    }
    *budget -= end.saturating_sub(384);
    &s[..end]
}
fn ordered(mut view: library::View) -> library::View {
    view.rows
        .sort_by_key(|r| Reverse((r.pinned, r.uses, r.last_used, r.time)));
    view
}
fn favorite_words(row: &library::Row, cat: &str, filename: &str) -> String {
    [
        &*row.title,
        &words::initials(&row.title),
        cat,
        &words::initials(cat),
        &row.tags,
        filename,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}
pub(super) fn favorites(view: library::View) -> Value {
    let view = ordered(view);
    let categories = view
        .categories
        .iter()
        .map(|cat| (cat.id.as_str(), cat.name.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut remaining = 1024 * 1024;
    let mut deferred = false;
    let items=view.rows.into_iter().map(|row|{
        let cat=categories.get(row.category.as_str()).copied().unwrap_or_default();
        let path=row.file.as_ref().map(|f|&f.path);
        let filename=path.and_then(|p|p.file_name()?.to_str()).unwrap_or_default();
        let body=preview(&row.body,&mut remaining);
        deferred |= body.len()!=row.body.len() && path.is_none();
        let keywords=favorite_words(&row,cat,filename);
        json!({"id":&*row.id,"kind":if path.is_some(){"file"}else if row.kind==mori_workspace::history::Kind::Code{"script"}else{"text"},
            "title":&*row.title,"content":body,"keywords":keywords,"pinned":row.pinned,
            "fileName":filename,"filePath":path,"managed":row.file.as_ref().is_some_and(|f|f.managed),"fileSize":row.file.as_ref().map_or(0,|f|f.size),
            "categoryName":cat,"categoryId":row.category,"language":row.language,
            "updatedAt":row.time,"useCount":row.uses,"lastUsedAt":row.last_used,
            "revealOnly":path.is_some()&&!documents::viewable(filename)})
    }).collect::<Vec<_>>();
    json!({"items":items,"deferred":deferred})
}

// Long entries stay on the owner thread. A late response carries no body
// and can match only the same favorite ID and revision in the same query.
pub(super) fn matches(view: library::View, query: &str, c: &Call) -> Value {
    let lower = query.to_lowercase();
    let terms: Vec<_> = lower.split_whitespace().collect();
    let mut hits = Vec::new();
    if !terms.is_empty() {
        for row in view.rows {
            if !c.live() {
                break;
            }
            if row.file.is_some() || row.body.len() <= 384 {
                continue;
            }
            // The usual single term needs no category or acronym work.
            let labels = if terms.len() > 1 {
                let cat = view
                    .categories
                    .iter()
                    .find(|v| v.id == row.category)
                    .map_or("", |c| c.name.as_str());
                favorite_words(&row, cat, "").to_lowercase()
            } else {
                String::new()
            };
            if crate::model::covers(&terms, &[&labels], &row.body) {
                hits.push(json!({"id":&*row.id,"updatedAt":row.time}));
            }
        }
    }
    json!({"matches":hits})
}

use crate::model::{content_match, excerpt, excerpt_window, match_window};
fn hit(value: &str, term: &str) -> Option<usize> {
    content_match(&[term], &[], value)
}
fn term(query: &str) -> Result<String, &'static str> {
    let query = query.trim();
    if query.encode_utf16().count() > 512 {
        return Err("关键词请控制在 512 个字符内。");
    }
    Ok(query.to_lowercase())
}
pub(super) fn clipboard(view: library::View, query: &str) -> Output {
    let term = term(query)?;
    let terms = term.split_whitespace().collect::<Vec<_>>();
    let rows = view
        .rows
        .iter()
        .filter_map(|row| {
            let (first, last) = match_window(&terms, &[], &row.body)?;
            Some(json!({"id":&*row.id,"title":excerpt_window(&row.body,first,last),"at":row.time}))
        })
        .take(60)
        .collect::<Vec<_>>();
    ok(json!({"rows":rows}))
}

// A result points at a real occurrence. The date visible in the workspace
// is unrelated to the first applicable version of a repeat rule.
fn next_occurrence(plan: &Plan, id: &str, rules: &[planner::Rule], today: Day) -> Option<Item> {
    let mut until = Day::new(2099, 12, 31)?;
    let mut first = None;
    for rule in rules {
        let begin = Day::parse(&rule.effective)?;
        if begin > until {
            continue;
        }
        let mut day = begin.max(today);
        if rule.enabled && rule.days != 0 {
            while day <= until {
                if rule.occurs(day) && !plan.record(id, day).is_some_and(|s| s.action == "skip") {
                    first = Some(plan.routine_item(rule, day));
                    break;
                }
                day = day.add(1);
            }
        }
        if begin <= today {
            break;
        }
        until = begin.add(-1);
    }
    first
}
pub(super) fn tasks(a: &Value, mut items: Vec<Item>, plan: &Plan, today: Day, rev: u64) -> Output {
    let action = text(a, "action");
    let query = action == "query";
    let term = if query {
        term(text(a, "query"))?
    } else {
        if a["revision"].as_u64() != Some(rev) {
            return Err(STALE);
        }
        String::new()
    };
    items.extend(
        plan.rules
            .iter()
            .filter_map(|(id, rules)| next_occurrence(plan, id, rules, today)),
    );
    for (base, mask) in &plan.legacy {
        if let Some(day) = (0..7)
            .map(|n| base.day.max(today).add(n))
            .take_while(|d| d.year <= 2099)
            .find(|d| mask & (1 << (d.weekday() - 1)) != 0)
        {
            let mut item = base.clone();
            item.day = day;
            item.done = plan.legacy_done(&item.id, day);
            items.push(item);
        }
    }
    if query {
        items.sort_by_key(|r| Reverse(r.created));
    }
    let terms = term.split_whitespace().collect::<Vec<_>>();
    let mut rows = vec![];
    for item in items {
        if !query && item.id != text(a, "id") {
            continue;
        }
        let files = if item.routine {
            plan.files.get(&planner::attachment_key(&item.id, item.day))
        } else {
            plan.files.get(&item.id)
        };
        let plain = mori_workspace::markup::parse(&item.text).plain();
        let plain = plain.trim();
        let title = plain
            .lines()
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| files?.first().map(|f| f.name.as_str()))
            .unwrap_or("待办");
        let mut title_at: Option<(usize, usize)> = None;
        let mut details: Vec<(&str, usize, usize)> = Vec::new();
        if !terms.iter().all(|part| {
            if let Some(pos) = hit(title, part) {
                let span = title_at.get_or_insert((pos, pos));
                span.0 = span.0.min(pos);
                span.1 = span.1.max(pos);
                return true;
            }
            let found = files
                .into_iter()
                .flatten()
                .find_map(|f| hit(&f.name, part).map(|p| (f.name.as_str(), p)))
                .or_else(|| hit(plain, part).map(|p| (plain, p)))
                .or_else(|| hit(&item.details, part).map(|p| (item.details.as_str(), p)));
            if let Some((value, pos)) = found {
                if let Some((_, a, b)) = details
                    .iter_mut()
                    .find(|(text, _, _)| std::ptr::eq(*text, value))
                {
                    *a = (*a).min(pos);
                    *b = (*b).max(pos);
                } else if details.len() < 2 {
                    details.push((value, pos, pos));
                }
                return true;
            }
            hit(&item.text, part).is_some()
        }) {
            continue;
        }
        if !query {
            if !text(a, "day").is_empty() && text(a, "day") != item.day.iso() {
                return Err(STALE);
            }
            return match action {
                "copyTitle" => do_it(Effect::Copy(title.into())),
                "locate" => do_it(Effect::Visit(Page::Todo, Arrival::Todo(item.id, item.day))),
                _ => Err(UNKNOWN),
            };
        }
        let detail = details
            .into_iter()
            .map(|(body, a, b)| excerpt_window(body, a, b))
            .collect::<Vec<_>>()
            .join(" · ");
        let display =
            title_at.map_or_else(|| excerpt(title, 0), |(a, b)| excerpt_window(title, a, b));
        rows.push(json!({"id":item.id,"title":display,"day":item.day.iso(),"detail":detail,"revision":rev}));
        if rows.len() == 60 {
            break;
        }
    }
    if query {
        ok(json!({"rows":rows}))
    } else {
        Err(STALE)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_excerpts_keep_the_match_and_never_split_a_surrogate() {
        let input = format!("{}账单\n😀{}", "很长的标题😀".repeat(48), "😀".repeat(60));
        let preview = excerpt(&input, hit(&input, "账单").unwrap());
        assert!(preview.starts_with('…') && preview.ends_with('…') && preview.contains("账单 😀"));
        assert!(preview.encode_utf16().count() <= 123);
        assert!(term(&"😀".repeat(257)).is_err());
    }
    #[test]
    fn multi_term_previews_work_across_scripts_and_line_breaks() {
        let body = format!(
            "{}\r\n协同 PROJECTS 2026🔍{}",
            "摘要😀".repeat(50),
            "附录".repeat(60)
        );
        let pos = content_match(&["projects", "协同", "审核"], &["审核"], &body).unwrap();
        let preview = excerpt(&body, pos);
        assert!(preview.contains("协同 PROJECTS 2026🔍"));
        assert!(!preview.contains(['\r', '\n']));
        assert!(preview.starts_with('…') && preview.ends_with('…'));
        assert_eq!(content_match(&["复核", "已归档"], &[], &body), None);
        let far = format!("关于合同👨‍👩‍👧{}", "材料".repeat(200)) + "已提交复核。";
        let (first, last) = match_window(&["复核", "合同"], &[], &far).unwrap();
        let display = excerpt_window(&far, first, last);
        assert!(display.contains("合同👨‍👩‍👧") && display.contains("复核") && display.contains(" … "));
        assert!(display.encode_utf16().count() <= 125);
        let tricky = "İstanbul 完成 ABC";
        let i = content_match(&["abc"], &[], tricky).unwrap();
        assert_eq!(&tricky[i..], "ABC");
    }
    #[test]
    fn launcher_tasks_choose_a_real_day_and_copy_only_the_plain_title() {
        let today = Day::new(2026, 12, 23).unwrap();
        let mut plan = Plan::default();
        let rule = |begin: Day, word: &str| planner::Rule {
            id: "meeting".into(),
            effective: begin.iso(),
            version: "1-1".into(),
            content: word.into(),
            days: 127,
            minute: 720,
            enabled: true,
            zone: "UTC".into(),
            checks: vec![],
        };
        plan.rules.insert(
            "meeting".into(),
            vec![
                rule(today.add(3), "下次内容"),
                rule(today.add(-10), "## **季度回顾**\n会后发纪要"),
            ],
        );
        plan.dates.insert(
            planner::attachment_key("meeting", today),
            planner::DayRecord {
                action: "skip".into(),
                ..Default::default()
            },
        );
        plan.files.insert(
            planner::attachment_key("meeting", today.add(1)),
            vec![planner::Attachment {
                created: 0,
                id: "1".into(),
                name: "年终报告.xlsx".into(),
                size: 1,
                sha: String::new(),
            }],
        );
        let mut weekly = plan.project(today.add(4)).remove(0);
        weekly.id = "weekly".into();
        weekly.routine = false;
        weekly.repeated = true;
        weekly.day = today.add(-20);
        weekly.text = "周报汇总".into();
        let mask = 1 << (weekly.day.weekday() - 1);
        plan.legacy.push((weekly, mask));
        let search = |a: Value| tasks(&a, vec![], &plan, today, 18);
        let weekly = search(json!({"action":"query","query":"周报"})).unwrap().0;
        assert_eq!(weekly["rows"][0]["day"], today.add(1).iso());
        let body = search(json!({"action":"query","query":"回顾 纪要"}))
            .unwrap()
            .0;
        assert!(body["rows"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("会后发纪要"));
        let files = search(json!({"action":"query","query":"年终 回顾"}))
            .unwrap()
            .0;
        assert_eq!(files["rows"][0]["detail"], "年终报告.xlsx");
        let found = search(json!({"action":"query","query":"年终"})).unwrap().0;
        let row = &found["rows"][0];
        assert_eq!(row["title"], "季度回顾");
        assert_eq!(row["detail"], "年终报告.xlsx");
        assert_eq!(row["day"], today.add(1).iso());
        let mut a = row.clone();
        a["action"] = json!("copyTitle");
        assert!(matches!(search(a.clone()).unwrap().1,Some(Effect::Copy(ref s)) if s=="季度回顾"));
        a["action"] = json!("locate");
        assert!(
            matches!(search(a.clone()).unwrap().1,Some(Effect::Visit(Page::Todo, Arrival::Todo(_,d))) if d==today.add(1))
        );
        a["revision"] = json!(17);
        assert!(search(a).is_err());
    }
}
