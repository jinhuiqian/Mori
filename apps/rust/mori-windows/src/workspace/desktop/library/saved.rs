use super::super::{
    documents::{self, Transaction},
    store::protect_key,
};
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::path::PathBuf;
#[derive(Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub managed: bool,
    pub size: u64,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub color: u32,
}
/// The modal supplies the original revision. Update the entry and its
/// protection in one write so the body never appears on disk in plain text
/// between "save" and "protect".
#[derive(Clone, Default)]
pub struct Form {
    pub id: Option<Text>,
    pub stamp: i64,
    pub title: String,
    pub text: String,
    pub language: String,
    pub category: String,
    pub tags: String,
    pub script: bool,
    pub pinned: bool,
    pub private: bool,
    pub was_private: bool,
    pub file_name: Option<String>,
}
impl Form {
    pub fn from_row(item: &Row) -> Self {
        let name = item.file.as_ref().map(|f| {
            f.path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        let title = if name.as_deref().is_some_and(|file| {
            Path::new(file).file_stem().and_then(|s| s.to_str()) == Some(item.title.as_ref())
        }) {
            String::new()
        } else {
            item.title.to_string()
        };
        Self {
            id: Some(item.id.clone()),
            stamp: item.time,
            title,
            file_name: name,
            text: if item.file.is_some() {
                String::new()
            } else {
                item.body.replace("\r\n", "\n").replace('\n', "\r\n")
            },
            script: item.file.is_none() && item.kind == Kind::Code,
            language: if item.language.is_empty() {
                "bash".into()
            } else {
                item.language.clone()
            },
            category: item.category.clone(),
            tags: item.tags.split_whitespace().collect::<Vec<_>>().join(", "),
            pinned: item.pinned,
            ..Default::default()
        }
    }
    pub fn erase(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.text)
    }
}
pub enum Manage {
    Category(Option<Category>, String, u32),
    RemoveCategory(String),
    Protect(Text, i64, bool),
    RemovePrivate(Text, i64),
    Add(Vec<PathBuf>, bool, String),
    Relink {
        id: Text,
        expected: i64,
        original: PathBuf,
        replacement: PathBuf,
    },
    Import(PathBuf),
    Export(documents::SaveTarget),
    Remove(Vec<(Text, i64)>),
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn stamp(row: &mut Value) {
    row["updatedAt"] = json!(now().max(row["updatedAt"].as_i64().unwrap_or(0).saturating_add(1)));
}
pub(super) fn categories(state: &Value) -> Vec<Category> {
    state["categories"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Category {
            id: text(c, "id").into(),
            name: text(c, "name").into(),
            color: match text(c, "color").to_ascii_lowercase().as_str() {
                "blue" => 0x3b82f6,
                "teal" => 0x10b981,
                "purple" => 0x8b5cf6,
                "amber" => 0xd97757,
                "rose" => 0xec4899,
                "slate" => 0x64748b,
                val => val
                    .strip_prefix('#')
                    .or(Some(val))
                    .filter(|s| s.len() == 6)
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .unwrap_or(0x10b981),
            },
        })
        .collect()
}
pub(super) fn file(root: &Path, row: &Value) -> Option<FileEntry> {
    if row["kind"] != "file" {
        return None;
    }
    let id = text(row, "id");
    let managed = row["fileMode"] == "managed";
    let name = text(row, "fileName");
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || !documents::leaf(name) {
        return None;
    }
    let path = if managed {
        root.join("Favorites/files").join(id).join(name)
    } else {
        PathBuf::from(text(row, "sourcePath"))
    };
    path.is_absolute().then_some(FileEntry {
        path,
        managed,
        size: row["fileSize"].as_u64().unwrap_or_default(),
    })
}
pub(super) fn retire(root: &Path, row: &Value, tx: &mut Transaction) -> Result<()> {
    if row["kind"] == "file" && row["fileMode"] == "managed" {
        let entry = file(root, row).ok_or(INVALID)?;
        let dir = entry.path.parent().ok_or(INVALID)?;
        for p in dir.ancestors().take(3) {
            if p.is_symlink() {
                return Err(INVALID);
            }
        }
        tx.retired.push(entry.path)
    }
    Ok(())
}
pub(super) fn seal(row: &mut Value) -> Result<()> {
    let mut body = text(row, "content").as_bytes().to_vec();
    let encrypted = protect_key(&mut body, true, text(row, "id").as_bytes());
    body.fill(0);
    let first = text(row, "content")
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    let title = text(row, "title");
    if title.is_empty() || first.starts_with(title) {
        row["title"] = json!(if row["kind"] == "script" {
            "敏感脚本"
        } else {
            "敏感文字"
        })
    }
    row["content"] = json!("");
    row["protectedBody"] = json!(STANDARD.encode(encrypted.map_err(|_| SAVE)?));
    row["sensitive"] = json!(true);
    Ok(())
}
pub(super) fn unseal(row: &Value) -> Result<String> {
    let data = text(row, "protectedBody");
    if data.is_empty() || data.len() > 2200000 {
        return Err(INVALID);
    }
    let mut bytes = STANDARD.decode(data).map_err(|_| INVALID)?;
    let clear = protect_key(&mut bytes, false, text(row, "id").as_bytes())
        .map_err(|_| "请用保存这条收藏时的 Windows 账户查看。")?;
    String::from_utf8(clear).map_err(|_| INVALID)
}
pub(super) fn reveal(state: &Value, id: &str, expected: i64) -> Result<String> {
    let row = state["items"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .find(|v| {
            v["sensitive"] == true
                && v["id"] == id
                && v["updatedAt"] == expected
                && v["kind"] != "file"
        })
        .ok_or(STALE)?;
    unseal(row)
}
pub(super) fn edit_private(state: &Value, id: Text, expected: i64) -> Result<Form> {
    let body = reveal(state, &id, expected)?;
    let item = state["items"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .find(|v| v["id"] == id.as_ref())
        .ok_or(STALE)?;
    Ok(Form {
        id: Some(id),
        stamp: expected,
        title: text(item, "title").into(),
        text: body.replace("\r\n", "\n").replace('\n', "\r\n"),
        language: text(item, "language").into(),
        category: text(item, "categoryId").into(),
        tags: item["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        script: item["kind"] == "script",
        pinned: item["pinned"] == true,
        private: true,
        was_private: true,
        file_name: None,
    })
}
fn tags(input: &str) -> Result<Value> {
    let mut result = vec![];
    for tag in input
        .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
        .filter(|t| !t.is_empty())
    {
        if !result.contains(&tag) {
            result.push(tag)
        }
        if tag.chars().any(char::is_control) || tag.encode_utf16().count() > 24 || result.len() > 12
        {
            return Err("最多 12 个标签，每个标签最多 24 个字符。");
        }
    }
    Ok(json!(result))
}
pub(super) fn store_form(
    root: &Path,
    state: &mut Value,
    form: &Form,
    file: Option<PathBuf>,
    tx: &mut Transaction,
) -> Result<()> {
    let title = form.title.trim();
    if title.encode_utf16().count() > 120 || title.chars().any(char::is_control) {
        return Err("标题最多 120 个字符。");
    }
    let labels = tags(&form.tags)?;
    category(state, &form.category)?;
    if let Some(name) = &form.file_name {
        let id = form.id.as_deref().ok_or(INVALID)?;
        let item = row(state, id)?;
        if file.is_some()
            || !form.text.is_empty()
            || form.private
            || form.was_private
            || form.script
            || item["kind"] != "file"
            || item["sensitive"] != false
            || !item["protectedBody"].is_null()
            || item["updatedAt"] != form.stamp
            || text(item, "fileName") != name
        {
            return Err(STALE);
        }
        let fallback = Path::new(name)
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or(name);
        item["title"] = json!(if title.is_empty() { fallback } else { title });
        item["tags"] = labels;
        item["categoryId"] = json!(form.category);
        stamp(item);
        return Ok(());
    }
    if let Some(path) = file {
        if form.id.is_some() || form.private || form.was_private {
            return Err(INVALID);
        }
        manage(
            root,
            state,
            Manage::Add(vec![path], true, form.category.clone()),
            tx,
        )?;
        let item = state["items"]
            .as_array_mut()
            .and_then(|r| r.last_mut())
            .ok_or(INVALID)?;
        if !title.is_empty() {
            item["title"] = json!(title)
        }
        item["tags"] = labels;
        item["pinned"] = json!(form.pinned);
        return Ok(());
    }
    if form.text.trim().is_empty()
        || form.text.contains('\0')
        || form.text.encode_utf16().count() > 512 * 1024
    {
        return Err("请填写有效的收藏内容。");
    }
    if form.language.len() > 64 || form.language.chars().any(char::is_control) {
        return Err("脚本语言无效。");
    }
    let item = if let Some(id) = &form.id {
        let v = row(state, id)?;
        let private = v["sensitive"] != false || !v["protectedBody"].is_null();
        if private != form.was_private
            || v["updatedAt"].as_i64().unwrap_or(0) != form.stamp
            || v["kind"] == "file"
        {
            return Err(STALE);
        }
        v
    } else {
        if form.was_private {
            return Err(STALE);
        }
        let items = state["items"].as_array_mut().ok_or(INVALID)?;
        if items.len() >= 2000 {
            return Err("收藏夹已达到 2000 项上限。");
        }
        items.insert(0,json!({"id":draft::id().ok_or(SAVE)?,"createdAt":now(),"fileName":"","fileSize":0,"fileMode":"","sourcePath":"","storedPath":"","useCount":0,"lastUsedAt":0}));
        &mut items[0]
    };
    let mut count = 0;
    let body = form.text.replace("\r\n", "\n");
    let title = if title.is_empty() && !form.private {
        body.trim()
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take_while(|c| {
                count += c.len_utf16();
                count <= 48
            })
            .collect::<String>()
    } else {
        title.to_owned()
    };
    item["title"] = Value::String(title);
    item["content"] = Value::String(body);
    item["kind"] = json!(if form.script { "script" } else { "text" });
    item["language"] = json!(if form.script {
        form.language.trim().to_lowercase()
    } else {
        String::new()
    });
    item["pinned"] = json!(form.pinned);
    item["tags"] = labels;
    item["categoryId"] = json!(form.category);
    if form.private {
        seal(item)?
    } else {
        item["sensitive"] = json!(false);
        item.as_object_mut().ok_or(INVALID)?.remove("protectedBody");
    }
    stamp(item);
    Ok(())
}
fn category(state: &Value, id: &str) -> Result<()> {
    if id.is_empty() || categories(state).iter().any(|c| c.id == id) {
        Ok(())
    } else {
        Err(STALE)
    }
}
fn row<'a>(state: &'a mut Value, id: &str) -> Result<&'a mut Value> {
    state["items"]
        .as_array_mut()
        .ok_or(INVALID)?
        .iter_mut()
        .find(|v| v["id"] == id)
        .ok_or(STALE)
}
pub(super) fn manage(
    root: &Path,
    state: &mut Value,
    cmd: Manage,
    tx: &mut Transaction,
) -> Result<()> {
    match cmd {
        Manage::Category(existing, name, color) => {
            if color > 0xffffff {
                return Err("分类颜色无效。");
            }
            if let Some(previous) = &existing {
                if !categories(state).contains(previous) {
                    return Err("分类已变化，请重新打开。");
                }
            }
            let id = existing.as_ref().map(|c| c.id.clone());
            let color = format!("#{color:06X}");
            let name = name.trim();
            if name.is_empty()
                || name.encode_utf16().count() > 40
                || name.chars().any(char::is_control)
            {
                return Err("分类名称需为 1 至 40 个字符。");
            }
            let cats = state["categories"].as_array_mut().ok_or(INVALID)?;
            if cats.iter().any(|c| {
                text(c, "name").eq_ignore_ascii_case(name) && c["id"].as_str() != id.as_deref()
            }) {
                return Err("分类名称已存在。");
            }
            if let Some(key) = id {
                let category = cats.iter_mut().find(|v| v["id"] == key).ok_or(STALE)?;
                category["name"] = json!(name);
                category["color"] = json!(color);
            } else {
                if cats.len() >= 40 {
                    return Err("最多创建 40 个分类。");
                }
                cats.push(json!({"id":&draft::id().ok_or(SAVE)?[..12],"name":name,"color":color,"icon":"folder","order":cats.len()}));
            }
        }
        Manage::RemoveCategory(id) => {
            state["categories"]
                .as_array_mut()
                .ok_or(INVALID)?
                .retain(|c| c["id"] != id);
            for item in state["items"].as_array_mut().ok_or(INVALID)? {
                if item["categoryId"] == id {
                    item["categoryId"] = json!("");
                    stamp(item)
                }
            }
        }
        Manage::Protect(id, expected, on) => {
            let r = row(state, &id)?;
            if r["updatedAt"] != expected || r["kind"] == "file" || r["sensitive"] == on {
                return Err(STALE);
            }
            if on {
                seal(r)?
            } else {
                let plain = unseal(r)?;
                r["content"] = json!(plain);
                r["sensitive"] = json!(false);
                r.as_object_mut().ok_or(INVALID)?.remove("protectedBody");
            }
            stamp(r)
        }
        Manage::RemovePrivate(id, expected) => {
            let r = row(state, &id)?;
            if r["sensitive"] != true || r["updatedAt"] != expected {
                return Err(STALE);
            }
            retire(root, r, tx)?;
            state["items"]
                .as_array_mut()
                .ok_or(INVALID)?
                .retain(|r| r["id"] != id.as_ref());
        }
        Manage::Add(files, managed, cat) => {
            category(state, &cat)?;
            let items = state["items"].as_array_mut().ok_or(INVALID)?;
            if files.is_empty() || files.len() > 30 || items.len() + files.len() > 2000 {
                return Err("每次最多添加 30 个文件，收藏上限为 2000 项。");
            }
            for path in files {
                if !path.is_absolute() || !documents::regular(&path) {
                    return Err("请选择可用的本机文件。");
                }
                let name = path
                    .file_name()
                    .and_then(|v| v.to_str())
                    .filter(|v| documents::leaf(v))
                    .ok_or(INVALID)?;
                let id = draft::id().ok_or(SAVE)?;
                let mut dst = String::new();
                let len = if managed {
                    let dir = root.join("Favorites/files");
                    documents::safe_dir(&root.join("Favorites"))?;
                    documents::safe_dir(&dir)?;
                    let folder = dir.join(&id);
                    documents::safe_dir(&folder)?;
                    let file = folder.join(name);
                    dst = file.to_str().ok_or(INVALID)?.into();
                    documents::copy(&path, &file, 200 << 20, tx)?.0
                } else {
                    fs::metadata(&path).map_err(|_| INVALID)?.len()
                };
                let t = now();
                items.push(json!({"id":id,"kind":"file","title":path.file_stem().and_then(|s|s.to_str()).unwrap_or(name),
                    "categoryId":cat,"fileName":name,"fileMode":if managed{"managed"}else{"reference"},"fileSize":len,"sourcePath":path.to_str().ok_or(INVALID)?,
                    "storedPath":dst,"pinned":false,"sensitive":false,"content":"","language":path.extension().and_then(|v|v.to_str()).unwrap_or(""),
                    "tags":[],"useCount":0,"createdAt":t,"updatedAt":t,"lastUsedAt":0}));
            }
        }
        Manage::Relink {
            id,
            expected,
            original,
            replacement,
        } => {
            let item = row(state, &id)?;
            let old = file(root, item).ok_or(STALE)?;
            if old.managed
                || item["fileMode"] != "reference"
                || old.path != original
                || item["updatedAt"] != expected
                || item["sensitive"] != false
                || !item["protectedBody"].is_null()
            {
                return Err(STALE);
            }
            let source = original.as_os_str();
            if !source.eq_ignore_ascii_case(replacement.as_os_str())
                && !matches!(original.try_exists(), Ok(false))
            {
                return Err("原文件已恢复或暂时无法访问，已保留原引用。");
            }
            if !replacement.is_absolute()
                || !documents::regular(&replacement)
                || !super::super::disk::scan::plain_path(&replacement)
            {
                return Err("请选择可用的本机文件。");
            }
            if !original
                .extension()
                .unwrap_or_default()
                .eq_ignore_ascii_case(replacement.extension().unwrap_or_default())
            {
                return Err("文件类型不同，请选择原文件。");
            }
            let name = replacement
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|v| documents::leaf(v))
                .ok_or(INVALID)?;
            let len = fs::metadata(&replacement).map_err(|_| INVALID)?.len();
            // A generated title follows a renamed file. Never discard a
            // user alias, its category, tags, pins or usage history.
            if original.file_stem().and_then(|s| s.to_str()) == Some(text(item, "title")) {
                item["title"] = json!(replacement
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .unwrap_or(name));
            }
            item["fileName"] = json!(name);
            item["sourcePath"] = json!(replacement.to_str().ok_or(INVALID)?);
            item["fileSize"] = json!(len);
            stamp(item);
        }
        Manage::Remove(ids) => {
            let ids = ids.into_iter().collect::<std::collections::HashMap<_, _>>();
            let items = state["items"].as_array_mut().ok_or(INVALID)?;
            let chosen = |v: &Value| {
                v["sensitive"] == false
                    && ids
                        .get(text(v, "id"))
                        .is_some_and(|stamp| v["updatedAt"].as_i64() == Some(*stamp))
            };
            if items.iter().filter(|v| chosen(v)).count() != ids.len() {
                return Err("收藏已变化，请重新确认。");
            }
            for v in items.iter().filter(|v| chosen(v)) {
                retire(root, v, tx)?
            }
            items.retain(|v| !chosen(v))
        }
        Manage::Export(path) => {
            let items: Vec<_> = state["items"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .filter(|v| v["kind"] != "file")
                .collect();
            let data = json!({"version":2,"exportedAt":now(),"categories":state["categories"],"items":items});
            let data = serde_json::to_vec_pretty(&data).map_err(|_| SAVE)?;
            path.private().write(&data, || true)?;
        }
        Manage::Import(path) => {
            let bytes = bounded(&path, 64 << 20).map_err(|_| INVALID)?;
            let mut parsed: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            if !matches!(parsed["version"].as_u64(), Some(1 | 2)) {
                return Err(INVALID);
            }
            let cats = state["categories"].as_array_mut().ok_or(INVALID)?;
            for cat in parsed["categories"].as_array().into_iter().flatten() {
                if cats.len() >= 40 || cats.iter().any(|c| c["id"] == cat["id"]) {
                    continue;
                }
                if text(cat, "id").is_empty() || text(cat, "name").trim().is_empty() {
                    return Err(INVALID);
                }
                cats.push(cat.clone())
            }
            let cats = categories(state);
            let items = state["items"].as_array_mut().ok_or(INVALID)?;
            let mut seen: HashSet<_> = items.iter().map(|r| text(r, "id").to_owned()).collect();
            for v in parsed["items"].as_array_mut().ok_or(INVALID)? {
                if !matches!(v["kind"].as_str(), Some("text" | "script"))
                    || !seen.insert(text(v, "id").into())
                {
                    continue;
                }
                if items.len() >= 2000 {
                    return Err("收藏夹已达到 2000 项上限。");
                }
                if !v["sensitive"].is_boolean()
                    || !v["content"].is_string()
                    || text(v, "content").encode_utf16().count() > 524288
                    || !v["title"].is_string()
                    || !v["tags"].is_array()
                {
                    return Err(INVALID);
                }
                if v["sensitive"] == true {
                    if v["protectedBody"].is_null() {
                        seal(v)?
                    } else {
                        unseal(v)?;
                        v["content"] = json!("")
                    }
                } else if !v["protectedBody"].is_null() {
                    return Err(INVALID);
                }
                if !cats.iter().any(|c| v["categoryId"] == c.id) {
                    v["categoryId"] = json!("")
                }
                for key in ["sourcePath", "storedPath", "fileName", "fileMode"] {
                    v[key] = json!("")
                }
                items.push(v.take());
            }
        }
    }
    Ok(())
}
