//! Input selection, ordering and the exact service arguments for each tool.
use super::state::{Column, Item, Recipient};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::System::Com::CoCreateGuid;
pub(super) const FILE_LINE: f32 = 37.;
pub(super) const SIZES: [(i32, &str); 5] = [
    (100, "100 KB"),
    (200, "200 KB"),
    (500, "500 KB"),
    (1024, "1 MB"),
    (2048, "2 MB"),
];
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tool {
    Compress,
    Resize,
    Jpg,
    Png,
    Stitch,
    ImagePdf,
    Merge,
    Extract,
    Split,
    Audio,
    Gif,
    Qr,
    Text,
    Phone,
    Zip,
    Rename,
}
use Tool::*;
fn photo(f: &Item) -> bool {
    [".jpg", ".jpeg", ".png", ".bmp"]
        .iter()
        .any(|v| f.ext.eq_ignore_ascii_case(v))
}
fn pdf(f: &Item) -> bool {
    f.ext.eq_ignore_ascii_case(".pdf")
}
fn note(f: &Item) -> bool {
    f.ext.eq_ignore_ascii_case(".txt")
}
fn movie(f: &Item) -> bool {
    matches!(
        f.ext.to_ascii_lowercase().as_str(),
        ".mp4" | ".m4v" | ".mov" | ".wmv" | ".avi" | ".mkv" | ".webm"
    )
}
pub(super) fn tool_label(item: &Item) -> &'static str {
    if photo(item) {
        "处理图片…"
    } else if pdf(item) {
        "处理 PDF…"
    } else if movie(item) {
        "处理视频…"
    } else if note(item) {
        "文字工具…"
    } else {
        "处理文件…"
    }
}
pub(super) fn job_id() -> Option<String> {
    let mut id = windows_sys::core::GUID::from_u128(0);
    if unsafe { CoCreateGuid(&mut id) } < 0 {
        return None;
    }
    let mut s = format!("{:08x}{:04x}{:04x}", id.data1, id.data2, id.data3);
    for part in id.data4 {
        s.push_str(&format!("{part:02x}"))
    }
    Some(s)
}
impl Tool {
    pub fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Compress => ("compress", "压缩图片", "photo_size_select_small_rounded"),
            Resize => ("resize", "调整尺寸", "aspect_ratio_rounded"),
            Jpg => ("jpg", "转为 JPG", "image_outlined"),
            Png => ("png", "转为 PNG", "layers_outlined"),
            Stitch => ("stitch", "拼成长图", "view_day_outlined"),
            ImagePdf => ("imagePdf", "图片转 PDF", "picture_as_pdf_outlined"),
            Merge => ("merge", "合并 PDF", "file_copy_outlined"),
            Extract => ("extract", "提取页面", "copy_rounded"),
            Split => ("split", "逐页拆分", "call_split_rounded"),
            Audio => ("audio", "提取音频", "graphic_eq_rounded"),
            Gif => ("gif", "截取 GIF", "gif_box_outlined"),
            Qr => ("qr", "生成二维码", "qr_code_rounded"),
            Text => ("text", "另存 TXT", "text_snippet_outlined"),
            Phone => ("phone", "手机打开", "send_to_mobile_outlined"),
            Zip => ("zip", "打包 ZIP", "folder_zip_outlined"),
            Rename => ("rename", "重命名副本", "drive_file_rename_outline_rounded"),
        }
    }
    pub fn sortable(self) -> bool {
        matches!(self, Stitch | ImagePdf | Merge | Rename | Zip)
    }
    pub fn initial_field(self) -> Option<usize> {
        match self {
            Extract => Some(3),
            Resize => Some(1),
            Gif => Some(4),
            Rename => Some(0),
            _ => None,
        }
    }
    pub fn named(self) -> bool {
        matches!(self, Text | ImagePdf | Zip | Rename | Merge)
    }
    // Only tools with exactly the same eligible files share selections.
    pub fn inputs(self) -> Self {
        match self {
            Compress | Resize | Stitch | ImagePdf => ImagePdf,
            Merge | Extract | Split => Merge,
            Zip | Rename => Zip,
            Audio | Gif => Audio,
            Qr | Text | Phone => Text,
            Jpg | Png => self,
        }
    }
    fn accepts(self, f: &Item) -> bool {
        match self {
            Compress | Resize | Stitch | ImagePdf => photo(f),
            Jpg => f.ext.eq_ignore_ascii_case(".png") || f.ext.eq_ignore_ascii_case(".bmp"),
            Png => photo(f) && !f.ext.eq_ignore_ascii_case(".png"),
            Merge | Extract | Split => pdf(f),
            Audio | Gif => movie(f),
            Qr | Text | Phone => note(f),
            Zip | Rename => true,
        }
    }
}
pub(super) struct Tools {
    pub col_id: String,
    pub col_name: String,
    pub files: Vec<Item>,
    pub recipient: Recipient,
    pub tool: Tool,
    pub kb: i32,
    pub can_open: bool,
    selections: HashMap<Tool, HashSet<String>>,
    suggested_width: bool,
    pub pages: Result<Vec<usize>, &'static str>,
    pub drafts: HashMap<Tool, String>,
    pub offsets: HashMap<Tool, f32>,
    pub fields: [String; 6],
    pub job: Option<String>,
    pub error: String,
    pub cancelling: bool,
    pub order_drag: Option<String>,
    original_slot: Option<usize>,
}
impl Tools {
    pub fn new(c: &Column, files: Vec<Item>, recipient: Recipient) -> Option<Self> {
        if files.is_empty() || files.iter().any(|f| !f.regular()) {
            return None;
        }
        let mut ui = Self {
            col_id: c.id.clone(),
            col_name: c.name.clone(),
            files,
            recipient,
            tool: Zip,
            kb: 200,
            can_open: false,
            selections: Default::default(),
            suggested_width: true,
            pages: Err("请填写要提取的页码。"),
            drafts: Default::default(),
            offsets: Default::default(),
            fields: [
                "".into(),
                "1280".into(),
                "".into(),
                "".into(),
                "0".into(),
                "5".into(),
            ],
            job: None,
            error: String::new(),
            cancelling: false,
            order_drag: None,
            original_slot: None,
        };
        ui.tool = ui.choices(false)[0];
        if ui
            .files
            .iter()
            .filter(|f| photo(f))
            .all(|f| f.size > 0 && f.size <= 200 * 1024)
        {
            ui.kb = 100;
        }
        ui.set_name();
        Some(ui)
    }
    pub fn batch(&self) -> bool {
        self.files.len() > 1
    }
    pub fn inspect(&self) -> bool {
        !self.batch() && note(&self.files[0]) && self.recipient.ready()
    }
    pub fn choices(&self, allow_phone: bool) -> Vec<Tool> {
        let images = self.files.iter().filter(|f| photo(f)).count();
        let mut list = vec![];
        if images > 1 {
            list.extend([ImagePdf, Stitch]);
        }
        if images > 0 {
            list.extend([Compress, Resize]);
            if self.files.iter().any(|f| Jpg.accepts(f)) {
                list.push(Jpg)
            }
            if self.files.iter().any(|f| Png.accepts(f)) {
                list.push(Png)
            }
            if images == 1 {
                list.push(ImagePdf);
            }
        }
        if self.files.iter().filter(|f| pdf(f)).count() > 1 {
            list.push(Merge)
        }
        let first = &self.files[0];
        if !self.batch() {
            if pdf(first) {
                list.extend([Extract, Split]);
            }
            if movie(first) {
                list.extend([Audio, Gif]);
            }
            if note(first) {
                list.push(Qr);
                if self.can_open && allow_phone {
                    list.push(Phone)
                }
                list.push(Text);
            }
        }
        list.push(Zip);
        if self.batch() || !note(first) {
            list.push(Rename)
        }
        list
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn select(&mut self, t: Tool) {
        if self.busy() || t == self.tool {
            return;
        }
        if self.tool.named() {
            self.drafts.insert(self.tool, self.fields[0].clone());
        }
        self.tool = t;
        self.error.clear();
        self.set_name();
    }
    fn set_name(&mut self) {
        let item = &self.files[0];
        self.fields[0] = self
            .drafts
            .get(&self.tool)
            .cloned()
            .unwrap_or_else(|| match self.tool {
                Merge => "合并文档".into(),
                Text => "文字摘录".into(),
                _ if self.batch() => self.col_name.clone(),
                _ => {
                    if !item.ext.is_empty()
                        && item.name.to_lowercase().ends_with(&item.ext.to_lowercase())
                    {
                        item.name
                            .get(..item.name.len().saturating_sub(item.ext.len()))
                            .unwrap_or(&item.name)
                            .to_owned()
                    } else {
                        item.name.clone()
                    }
                }
            })
    }
    pub fn order(&self) -> impl Iterator<Item = &Item> {
        self.files.iter().filter(|f| self.tool.accepts(f))
    }
    pub fn checked(&self, idx: usize, f: &Item) -> bool {
        self.selections
            .get(&self.tool.inputs())
            .map_or(idx < 50, |set| set.contains(&f.id))
    }
    pub fn included(&self) -> Vec<&Item> {
        self.order()
            .enumerate()
            .filter_map(|(i, f)| self.checked(i, f).then_some(f))
            .collect()
    }
    fn snapshot(&mut self) {
        let scope = self.tool.inputs();
        self.selections.entry(scope).or_insert_with(|| {
            self.files
                .iter()
                .filter(|f| scope.accepts(f))
                .take(50)
                .map(|f| f.id.clone())
                .collect()
        });
    }
    pub fn set_all(&mut self, all: bool) {
        if self.busy() {
            return;
        }
        let scope = self.tool.inputs();
        let current = self.selections.entry(scope).or_default();
        if all {
            for f in self.files.iter().filter(|v| scope.accepts(v)) {
                if current.len() == 50 {
                    break;
                }
                current.insert(f.id.clone());
            }
        } else {
            current.clear();
        }
        self.error.clear();
    }
    pub fn toggle(&mut self, id: String) {
        if self.busy() || !self.order().any(|f| f.id == id) {
            return;
        }
        self.snapshot();
        let selected = self.selections.get_mut(&self.tool.inputs()).unwrap();
        self.error.clear();
        if selected.remove(&id) {
            return;
        }
        if selected.len() >= 50 {
            self.error = "一次最多处理 50 个文件。".into();
            return;
        }
        selected.insert(id);
    }
    pub fn input(&mut self, index: usize, value: String) {
        if self.busy() || index >= self.fields.len() || self.fields[index] == value {
            return;
        }
        if index == 1 {
            self.suggested_width = false;
        }
        if index == 2 && self.suggested_width && !value.is_empty() {
            self.fields[1].clear();
            self.suggested_width = false;
        }
        if index == 3 {
            self.pages = if value.trim().is_empty() {
                Err("请填写要提取的页码。")
            } else {
                super::page_range::pages(&value, usize::MAX)
            };
        }
        self.fields[index] = value;
        self.error.clear();
    }
    pub fn begin_order(&mut self, id: &str) {
        if self.busy() || !self.tool.sortable() {
            return;
        }
        let slot = self.order().position(|f| f.id == id);
        self.original_slot = slot;
        self.order_drag = slot.map(|_| id.to_owned());
    }
    pub fn finish_order(&mut self, cancel: bool) {
        let (Some(id), Some(slot)) = (self.order_drag.take(), self.original_slot.take()) else {
            return;
        };
        if cancel {
            let prior = self.order().nth(slot).map(|f| f.id.clone());
            if let Some(target) = prior {
                self.reorder(&id, &target);
            }
        }
    }
    pub fn reorder(&mut self, from: &str, to: &str) {
        if from == to || self.busy() || !self.tool.sortable() {
            return;
        }
        let slots: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| self.tool.accepts(f).then_some(i))
            .collect();
        let Some(i) = slots.iter().position(|&p| self.files[p].id == from) else {
            return;
        };
        let Some(j) = slots.iter().position(|&p| self.files[p].id == to) else {
            return;
        };
        if slots.len() > 50 {
            self.snapshot()
        }
        if i < j {
            for n in i..j {
                self.files.swap(slots[n], slots[n + 1])
            }
        } else {
            for n in (j..i).rev() {
                self.files.swap(slots[n], slots[n + 1])
            }
        }
    }
}

impl Tools {
    pub fn meets_limit(&self, item: &Item) -> bool {
        self.tool == Compress && item.size > 0 && item.size <= i64::from(self.kb) * 1024
    }
    pub fn description(&self) -> String {
        let included = self.included();
        let ready = included
            .iter()
            .filter(|item| self.meets_limit(item))
            .count();
        match self.tool {
            Compress if ready > 0 && ready == included.len() => {
                if ready == 1 {
                    "原图已在目标大小以内".into()
                } else {
                    "所选图片均已在目标大小以内".into()
                }
            }
            Compress if ready > 0 => format!("跳过已达标的 {ready} 张 · 其余转 JPG，透明区填白"),
            Compress if self.batch() => "输出 JPG，透明区域填为白色".into(),
            Compress
                if included
                    .first()
                    .is_some_and(|v| v.ext.eq_ignore_ascii_case(".png")) =>
            {
                "透明区域将填为白色".into()
            }
            Resize if !self.fields[1].is_empty() && !self.fields[2].is_empty() => {
                "等比缩放，宽高均不超过所填尺寸".into()
            }
            Resize => "填写一边，另一边按比例调整".into(),
            Jpg => "透明区域将填为白色".into(),
            Png => "保留透明背景".into(),
            ImagePdf if included.len() > 1 => "一张一页，按列表顺序合并".into(),
            Stitch => "按列表顺序从上到下拼接".into(),
            Extract => self.pages.as_ref().map_or_else(
                |_| String::new(),
                |p| format!("按输入顺序提取 {} 页", p.len()),
            ),
            Split => "每页生成一个 PDF".into(),
            Audio => "原音轨解码为 WAV".into(),
            Qr => "二维码将保存为 PNG".into(),
            Phone => format!("发送到「{}」，点通知打开", self.recipient.name),
            Rename if included.len() > 1 => {
                format!("{} 01{}  …", self.fields[0].trim(), included[0].ext)
            }
            _ => String::new(),
        }
    }
    pub fn extension<'a>(&self, items: &[&'a Item]) -> &'a str {
        match self.tool {
            ImagePdf | Merge => "pdf",
            Text => "txt",
            Zip => "zip",
            Rename if items.len() == 1 => items[0].ext.trim_start_matches('.'),
            _ => "",
        }
    }
    pub fn output_name(&self, items: &[&Item]) -> Result<&str, &'static str> {
        let raw = self.fields[0].trim();
        let ext = self.extension(items);
        let name = raw
            .rsplit_once('.')
            .filter(|(_, tail)| !ext.is_empty() && tail.eq_ignore_ascii_case(ext))
            .map_or(raw, |(stem, _)| stem.trim_end());
        if !self.tool.named() {
            return Ok("");
        }
        if name.is_empty() {
            return Err("请填写文件名。");
        }
        if !crate::workspace::desktop::valid_shelf_name(name) {
            return Err("文件名无效，请更换名称");
        }
        let extra = if self.tool == Rename && items.len() > 1 {
            3 + items
                .iter()
                .map(|f| f.ext.encode_utf16().count())
                .max()
                .unwrap_or(0)
        } else {
            ext.len().min(1) + ext.encode_utf16().count()
        };
        if name.encode_utf16().count() + extra > 240 {
            return Err("文件名过长，请缩短");
        }
        Ok(name)
    }
    fn number(&self, index: usize) -> i32 {
        let raw = self.fields[index].trim();
        if raw.is_empty() {
            return 0;
        }
        raw.chars()
            .try_fold(0i32, |n, c| {
                let digit = match c {
                    '０'..='９' => c as i32 - '０' as i32,
                    '0'..='9' => c as i32 - '0' as i32,
                    _ => return None,
                };
                n.checked_mul(10)?.checked_add(digit)
            })
            .unwrap_or(-1)
    }
    pub fn incomplete(&self) -> bool {
        match self.tool {
            Extract => {
                self.fields[3].trim().is_empty()
                    || self.fields[3].trim_end().ends_with([
                        ',', '，', '、', ';', '；', '-', '–', '—', '－', '~', '～', '至',
                    ])
            }
            Resize => self.fields[1].is_empty() && self.fields[2].is_empty(),
            Gif => self.fields[5].is_empty(),
            _ => false,
        }
    }
    pub fn invalid_field(&self) -> Option<(usize, &'static str)> {
        match self.tool {
            Extract => self.pages.as_ref().err().map(|message| (3, *message)),
            Resize => {
                for index in [1, 2] {
                    if !self.fields[index].trim().is_empty()
                        && !(1..=16384).contains(&self.number(index))
                    {
                        return Some((index, "尺寸可填 1 至 16384 像素。"));
                    }
                }
                (self.number(1) == 0 && self.number(2) == 0).then_some((1, "请填写宽度或高度。"))
            }
            Gif if !(0..=86400).contains(&self.number(4)) => Some((4, "起点可填 0 至 86400 秒。")),
            Gif if !(1..=30).contains(&self.number(5)) => Some((5, "时长可填 1 至 30 秒。")),
            _ => None,
        }
    }
    pub fn payload(&self, current: &Recipient, job: &str) -> Result<Value, &'static str> {
        let items = self.included();
        let ids = items
            .iter()
            .filter(|e| !self.meets_limit(e))
            .map(|e| &e.id)
            .collect::<Vec<_>>();
        if self.tool == Compress && ids.is_empty() && !items.is_empty() {
            return Err("所选图片已达标");
        }
        if self.busy() {
            return Err("正在处理文件");
        }
        if ids.is_empty() {
            return Err("请选择文件。");
        }
        if ids.len() > 50 {
            return Err("一次最多处理 50 个文件。");
        }
        if ids.len() < 2 && matches!(self.tool, Merge | Stitch) {
            return Err("请至少选择两个文件。");
        }
        if let Some((_, message)) = self.invalid_field() {
            return Err(message);
        }
        let name = self.output_name(&items)?;
        let mut args =
            json!({"columnId":self.col_id,"itemIds":ids,"job":job,"tool":self.tool.info().0});
        if self.tool.named() {
            args["name"] = json!(name);
        }
        match self.tool {
            Compress => args["kilobytes"] = json!(self.kb),
            Extract => args["pages"] = json!(self.fields[3].trim()),
            Resize => {
                args["width"] = json!(self.number(1));
                args["height"] = json!(self.number(2));
            }
            Gif => {
                args["start"] = json!(self.number(4));
                args["seconds"] = json!(self.number(5));
            }
            Phone => {
                if !current.ready() || self.recipient != *current || !self.can_open {
                    return Err("手机已切换或离线。");
                }
                current.add_to(&mut args);
            }
            _ => {}
        }
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(id: &str, ext: &str) -> Item {
        Item {
            id: id.into(),
            ext: ext.into(),
            exists: true,
            ..Item::default()
        }
    }
    #[test]
    fn bad_dimensions_time_and_page_ranges_never_start_a_job() {
        let owner = Recipient::default();
        let mut panel = Tools::new(
            &Column::default(),
            vec![entry("one", ".pdf")],
            owner.clone(),
        )
        .unwrap();
        assert_eq!(panel.tool, Extract);
        assert!(panel.incomplete() && panel.payload(&owner, "test").is_err());
        panel.input(3, "１、３至５".into());
        assert!(panel.description().contains("4 页"));
        assert_eq!(panel.pages.as_deref().unwrap(), [0, 2, 3, 4]);
        assert!(panel.payload(&owner, "test").is_ok());
        for invalid in ["1-", "1,2,2", "1-500000000", "3-2"] {
            panel.input(3, invalid.into());
            assert!(panel.invalid_field().is_some() && panel.payload(&owner, "test").is_err());
        }
        let mut panel = Tools::new(
            &Column::default(),
            vec![entry("two", ".mp4")],
            owner.clone(),
        )
        .unwrap();
        panel.select(Gif);
        panel.input(5, "31".into());
        assert_eq!(panel.invalid_field().unwrap().0, 5);
        panel.input(5, "10".into());
        panel.input(4, "５".into());
        assert_eq!(panel.payload(&owner, "test").unwrap()["start"], 5);
        panel.input(4, "999999".into());
        assert_eq!(panel.invalid_field().unwrap().0, 4);
    }
    #[test]
    fn reordering_filtered_batch_preserves_unrelated_items() {
        let mut panel = Tools::new(
            &Column::default(),
            vec![
                entry("one", ".png"),
                entry("doc", ".txt"),
                entry("two", ".jpg"),
            ],
            Recipient::default(),
        )
        .unwrap();
        assert_eq!(panel.tool, ImagePdf);
        panel.fields[0] = "图片".into();
        panel.reorder("two", "one");
        let args = panel.payload(&Recipient::default(), "test").unwrap();
        assert_eq!(args["itemIds"], json!(["two", "one"]));
        assert!(args.get("paths").is_none());
        panel.select(Zip);
        let order = panel
            .files
            .iter()
            .map(|f| f.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(order, vec!["two", "doc", "one"]);
    }
    #[test]
    fn bulk_choose_keeps_manual_choices_and_rejects_invalid_windows_names() {
        let files = (0..62)
            .map(|id| entry(&id.to_string(), ".png"))
            .collect::<Vec<_>>();
        let mut t = Tools::new(&Column::default(), files, Recipient::default()).unwrap();
        t.set_all(false);
        t.toggle("61".into());
        t.set_all(true);
        let chosen = t.included();
        assert_eq!(chosen.len(), 50);
        assert_eq!(chosen.last().unwrap().id, "61");
        t.select(Zip);
        for value in ["LPT1.zip", "NUL.txt", "不合法/文件名", "文件名.", ""] {
            t.input(0, value.into());
            assert!(t.payload(&Recipient::default(), "job").is_err());
        }
        t.input(0, "资料.定稿.ZIP".into());
        assert_eq!(
            t.payload(&Recipient::default(), "job").unwrap()["name"],
            "资料.定稿"
        );
    }
    #[test]
    fn batch_compression_skips_small_originals_without_touching_other_tools() {
        let mut files = vec![
            entry("small", ".png"),
            entry("photo", ".jpg"),
            entry("unknown", ".jpeg"),
        ];
        files[0].size = 100 * 1024;
        files[1].size = 260 * 1024;
        let mut t = Tools::new(&Column::default(), files, Recipient::default()).unwrap();
        t.select(Compress);
        t.kb = 100;
        assert_eq!(
            t.payload(&t.recipient, "job").unwrap()["itemIds"],
            json!(["photo", "unknown"])
        );
        t.toggle("unknown".into());
        t.kb = 500;
        assert!(t.payload(&t.recipient, "job").is_err());
        t.begin_order("small");
        assert!(t.order_drag.is_none());
        t.select(ImagePdf);
        t.input(0, "清单".into());
        assert_eq!(
            t.payload(&t.recipient, "job").unwrap()["itemIds"],
            json!(["small", "photo"])
        );
    }
    #[test]
    fn mixed_tools_share_only_compatible_selections_and_keep_each_filename() {
        let recipient = Recipient::default();
        let mut t = Tools::new(
            &Column::default(),
            vec![
                entry("a", ".jpg"),
                entry("b", ".png"),
                entry("c", ".pdf"),
                entry("d", ".pdf"),
            ],
            recipient.clone(),
        )
        .unwrap();
        t.input(0, "项目.PDF".into());
        t.toggle("a".into());
        assert_eq!(t.payload(&recipient, "job").unwrap()["name"], "项目");
        t.select(Merge);
        assert_eq!(
            t.payload(&recipient, "job").unwrap()["itemIds"],
            json!(["c", "d"])
        );
        t.select(Zip);
        t.input(0, "v2.定稿.zip".into());
        assert_eq!(t.payload(&recipient, "job").unwrap()["name"], "v2.定稿");
        t.select(Compress);
        assert_eq!(
            t.payload(&recipient, "job").unwrap()["itemIds"],
            json!(["b"])
        );
        t.select(ImagePdf);
        assert_eq!(t.fields[0], "项目.PDF");
        t.select(Zip);
        assert_eq!(t.fields[0], "v2.定稿.zip");
    }
    #[test]
    fn supplying_only_height_replaces_the_suggestion_but_never_an_explicit_width() {
        let recipient = Recipient::default();
        let mut t = Tools::new(
            &Column::default(),
            vec![entry("a", ".jpg")],
            recipient.clone(),
        )
        .unwrap();
        t.select(Resize);
        t.input(2, "1800".into());
        let args = t.payload(&recipient, "job").unwrap();
        assert_eq!(args["height"], 1800);
        assert_eq!(args["width"], 0);
        t.input(1, "1280".into());
        t.input(2, "900".into());
        assert_eq!(t.payload(&recipient, "job").unwrap()["width"], 1280);
        t.input(1, "18000".into());
        assert!(t.payload(&recipient, "job").is_err());
    }
    #[test]
    fn phone_intent_is_revoked_on_change() {
        let mut peer = Recipient {
            id: "device".into(),
            name: "手机".into(),
            generation: 1,
        };
        let mut panel =
            Tools::new(&Column::default(), vec![entry("doc", ".txt")], peer.clone()).unwrap();
        assert!(!panel.choices(true).contains(&Phone));
        panel.can_open = true;
        panel.select(Phone);
        assert!(panel.payload(&peer, "job").is_ok());
        peer.generation += 1;
        assert!(panel.payload(&peer, "job").is_err());
    }
}
