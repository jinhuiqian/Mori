//! Match standalone labels exactly. Sentence-level sense corrections below
//! require both an explicit source context and a matching mistranslation.
//! No dictionaries are unpacked and no language pack is required on a hit.
const TERMS: &[(&str, &str)] = &[
    ("Sign in", "登录"),
    ("Sign out", "退出登录"),
    ("Sign up", "注册"),
    ("Sign in again", "重新登录"),
    ("Stay signed in", "保持登录状态"),
    ("Forgot password", "忘记密码"),
    ("Reset password", "重置密码"),
    ("Change password", "修改密码"),
    ("Verification code", "验证码"),
    ("Two-factor authentication", "双重身份验证"),
    ("Single sign-on", "单点登录"),
    ("Access denied", "访问被拒绝"),
    ("Request access", "申请访问权限"),
    ("Access token", "访问令牌"),
    ("Read only", "只读"),
    ("View only", "仅可查看"),
    ("Allow access", "允许访问"),
    ("Permission denied", "权限不足"),
    ("Session expired", "会话已过期"),
    ("Try again", "重试"),
    ("Try again later", "稍后重试"),
    ("Connection timed out", "连接超时"),
    ("Network error", "网络错误"),
    ("Page not found", "找不到页面"),
    ("Check for updates", "检查更新"),
    ("Release notes", "更新说明"),
    ("Open file location", "打开文件所在位置"),
    ("Save as", "另存为"),
    ("Save changes", "保存更改"),
    ("Discard changes", "放弃更改"),
    ("Unsaved changes", "未保存的更改"),
    ("Select all", "全选"),
    ("Copy link", "复制链接"),
    ("Copy to clipboard", "复制到剪贴板"),
    ("Download all", "全部下载"),
    ("Upload files", "上传文件"),
    ("File size", "文件大小"),
    ("File name", "文件名"),
    ("Move to trash", "移至回收站"),
    ("Drag and drop", "拖放"),
    ("Sync now", "立即同步"),
    ("Storage space", "存储空间"),
    ("Free trial", "免费试用"),
    ("Manage subscription", "管理订阅"),
    ("Review subscription options", "查看订阅选项"),
    ("Cancel subscription", "取消订阅"),
    ("Automatic renewal", "自动续订"),
    ("Payment method", "付款方式"),
    ("Billing address", "账单地址"),
    ("Billing cycle", "账单周期"),
    ("Invoice number", "发票号码"),
    ("Purchase order", "采购订单"),
    ("Order number", "订单号"),
    ("Amount due", "应付金额"),
    ("Due date", "截止日期"),
    ("Business days", "工作日"),
    ("Terms of service", "服务条款"),
    ("Privacy policy", "隐私政策"),
    ("Retention policy", "保留策略"),
    ("Effective date", "生效日期"),
    ("Expiration date", "到期日期"),
    ("Follow up", "跟进"),
    ("Action items", "待办事项"),
    ("Meeting minutes", "会议纪要"),
    ("Meeting invitation", "会议邀请"),
    ("Join meeting", "加入会议"),
    ("Schedule a meeting", "安排会议"),
    ("Time zone", "时区"),
    ("Out of office", "外出办公"),
    ("Reply all", "全部回复"),
    ("Send later", "稍后发送"),
    ("Unsubscribe", "取消订阅邮件"),
    ("Forward as attachment", "作为附件转发"),
    ("Best regards", "谨致问候"),
    ("Thanks in advance", "提前致谢"),
    ("Finance department", "财务部"),
    ("Pull request", "拉取请求"),
    ("Merge request", "合并请求"),
    ("Code review", "代码审查"),
    ("Source code", "源代码"),
    ("Command line", "命令行"),
    ("Environment variable", "环境变量"),
    ("Working directory", "工作目录"),
    ("Default branch", "默认分支"),
    ("Merge conflict", "合并冲突"),
    ("Breaking changes", "不兼容的变更"),
    ("Build failed", "构建失败"),
    ("Request failed", "请求失败"),
    ("Rate limit", "请求频率限制"),
    ("Too many requests", "请求过于频繁"),
    ("Not applicable", "不适用"),
    ("Learn more", "了解更多"),
    ("Get started", "开始使用"),
    ("Contact support", "联系支持团队"),
];

pub(crate) fn lookup(input: &str, lang: i32) -> Option<&'static str> {
    let key = input.trim();
    if key.is_empty() || key.len() > 96 || key.contains(['\n', '\r']) {
        return None;
    }
    match lang {
        0 if key.is_ascii() => {
            let key = if key.contains("  ") || key.contains('\t') {
                std::borrow::Cow::Owned(key.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
            } else {
                std::borrow::Cow::Borrowed(key)
            };
            TERMS
                .iter()
                .find(|(en, _)| {
                    en.len() == key.len()
                        && en.bytes().zip(key.bytes()).all(|(a, b)| {
                            a.eq_ignore_ascii_case(&b)
                                || matches!((a, b), (b'-', b' ') | (b' ', b'-'))
                        })
                })
                .map(|item| item.1)
        }
        1 => TERMS.iter().find(|(_, zh)| *zh == key).map(|item| item.0),
        _ => None,
    }
}

// Narrow sense corrections, applied before restoring paths and identifiers.
// A "response" to a colleague still means a reply. Only a literal status
// code followed by singular "response" qualifies for the protocol sense.
pub(super) fn technical(source: &str, value: &mut String) {
    if value.contains("回复") {
        let mut previous = "";
        for word in source.split_ascii_whitespace() {
            if word
                .trim_end_matches(['.', ',', ';', ':', '?', '!'])
                .eq_ignore_ascii_case("response")
                && previous.len() == 3
                && previous.bytes().all(|c| c.is_ascii_digit())
                && matches!(previous.as_bytes()[0], b'1'..=b'5')
            {
                let old = format!("{previous}的回复");
                if value.contains(&old) {
                    *value = value.replace(&old, &format!("{previous}响应"));
                }
            }
            previous = word;
        }
    }
    if value.contains("勾选第") {
        // A numbered page in a document is read, unlike a checkbox.
        let lower = source.to_ascii_lowercase();
        if lower.starts_with("open ") && !lower.contains("checkbox") && !lower.contains("print") {
            for tail in lower.split(" check page ").skip(1) {
                let number = tail.bytes().take_while(u8::is_ascii_digit).count();
                if number > 0 {
                    let page = &tail[..number];
                    *value = value.replace(&format!("勾选第{page}页"), &format!("查看第{page}页"));
                }
            }
        }
    }
    if value.contains("每卷") {
        let mut words = source
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|v| !v.is_empty())
            .peekable();
        let mut per_file = false;
        while let Some(word) = words.next() {
            if word.eq_ignore_ascii_case("volume") || word.eq_ignore_ascii_case("volumes") {
                return;
            }
            if word.eq_ignore_ascii_case("per")
                && words.peek().is_some_and(|p| p.eq_ignore_ascii_case("file"))
            {
                per_file = true;
            }
        }
        if per_file {
            *value = value.replace("每卷", "每个文件");
        }
    }
}

#[test]
fn whole_labels_work_in_both_directions_without_matching_sentence_fragments() {
    for &(en, zh) in TERMS {
        assert_eq!(lookup(en, 0), Some(zh));
        assert_eq!(lookup(zh, 1), Some(en));
    }
    assert_eq!(lookup(" SAVE  AS ", 0), Some("另存为"));
    assert_eq!(lookup("read-only", 0), Some("只读"));
    for input in [
        "Sign in to continue",
        "Save\nchanges",
        "sign_in",
        "Sign in?",
        "file",
        "minutes",
    ] {
        assert!(lookup(input, 0).is_none());
    }
    assert!(lookup("Sign in", 1).is_none() && lookup("登录", 2).is_none());
}
#[test]
fn distinguish_protocol_and_storage_terms_from_ordinary_words() {
    for (s, v, expected) in [
        (
            "Do not retry a 404 response.",
            "请勿重试404的回复。",
            "请勿重试404响应。",
        ),
        (
            "I read 403 responses.",
            "我看过403的回复。",
            "我看过403的回复。",
        ),
        ("10 MB per file", "每卷10 MB", "每个文件10 MB"),
        ("Capacity per volume", "每卷容量", "每卷容量"),
        (
            "Open X1 and check page 3.",
            "打开X1并勾选第3页。",
            "打开X1并查看第3页。",
        ),
        ("Print and check page 3.", "勾选第3页。", "勾选第3页。"),
    ] {
        let mut value = v.to_owned();
        technical(s, &mut value);
        assert_eq!(value, expected);
    }
}
