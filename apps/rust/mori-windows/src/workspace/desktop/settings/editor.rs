//! The capture toolbar and the original Windows preferences use different
//! orders for number, mosaic and blur. Match persisted tools by name.
use super::running::{preferences, save_preferences};
use serde_json::Value;
use std::path::Path;

const TOOLS: [&str; 11] = [
    "rectangle",
    "ellipse",
    "line",
    "arrow",
    "dashedLine",
    "pencil",
    "marker",
    "text",
    "number",
    "mosaic",
    "blur",
];
const GROUPS: [(&str, usize, usize); 3] =
    [("ShapeTool", 0, 1), ("LineTool", 2, 4), ("BrushTool", 5, 6)];
const INVALID: &str = "截图工具配置已更改或无法读取，已保留原配置。";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolStyle {
    pub ink: u32,
    pub width: u8,
    pub font: u8,
}
impl Default for ToolStyle {
    fn default() -> Self {
        Self {
            ink: 0xef4444,
            width: 3,
            font: 29,
        }
    }
}
impl ToolStyle {
    fn read(v: &Value, base: Self) -> Option<Self> {
        if !v.is_object() {
            return None;
        }
        let size = |key: &str, default: u8, min: f64, max: f64| {
            let n = match v.get(key) {
                None => default as f64,
                Some(raw) => raw.as_f64()?,
            };
            (min..=max).contains(&n).then(|| n.round() as u8)
        };
        let ink = match v.get("Color") {
            None => base.ink,
            Some(raw) => {
                let n = u32::try_from(raw.as_u64()?).ok()?;
                if n >> 24 != 255 {
                    return None;
                }
                n & 0xffffff
            }
        };
        Some(Self {
            ink,
            width: size("Width", base.width, 1., 10.)?,
            font: size("FontSize", base.font, 12., 96.)?,
        })
    }
    fn write(self, v: &mut Value) {
        v["Color"] = (self.ink | 0xff000000).into();
        v["Width"] = self.width.into();
        v["FontSize"] = self.font.into();
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorStyles {
    pub tools: [ToolStyle; 11],
    pub active: Option<usize>,
    groups: [usize; 3],
}
impl Default for EditorStyles {
    fn default() -> Self {
        Self {
            tools: Default::default(),
            active: None,
            groups: [0, 2, 5],
        }
    }
}
impl EditorStyles {
    pub fn groups(&self) -> [usize; 3] {
        self.groups
    }
    pub fn select(&mut self, index: Option<usize>) {
        self.active = index;
        if let Some(i) = index {
            for (g, (_, first, last)) in GROUPS.into_iter().enumerate() {
                if (first..=last).contains(&i) {
                    self.groups[g] = i;
                }
            }
        }
    }
    pub(super) fn read(prefs: &Value) -> Option<Self> {
        let mut out = Self::default();
        let Some(v) = prefs.get("ScreenshotEditor") else {
            return Some(out);
        };
        let global = ToolStyle::read(v, ToolStyle::default())?;
        out.tools.fill(global);
        let index = |s: &str| TOOLS.iter().position(|name| *name == s);
        if let Some(raw) = v.get("ActiveTool") {
            if raw != "select" {
                out.active = Some(index(raw.as_str()?)?)
            }
        }
        for (g, (key, first, last)) in GROUPS.into_iter().enumerate() {
            if let Some(raw) = v.get(key) {
                let i = index(raw.as_str()?)?;
                if !(first..=last).contains(&i) {
                    return None;
                }
                out.groups[g] = i;
            }
        }
        if !v["Tools"].is_null() {
            for (name, style) in v["Tools"].as_object()? {
                if !style["Tools"].is_null() {
                    return None;
                }
                out.tools[index(name)?] = ToolStyle::read(style, global)?;
            }
        }
        Some(out)
    }
}
pub(in super::super) fn save(
    base: &Path,
    before: EditorStyles,
    after: EditorStyles,
) -> Result<(), &'static str> {
    let mut prefs = preferences(base)?;
    let current = EditorStyles::read(&prefs).ok_or(INVALID)?;
    if current == after {
        return Ok(());
    }
    if current != before {
        return Err(INVALID);
    }
    let v = &mut prefs["ScreenshotEditor"];
    // Freeze inherited styles before switching the global fallback.
    for (i, name) in TOOLS.iter().enumerate() {
        if v["Tools"][*name].is_null() || before.tools[i] != after.tools[i] {
            after.tools[i].write(&mut v["Tools"][*name]);
        }
    }
    if let Some(i) = after.active {
        after.tools[i].write(v);
    }
    v["ActiveTool"] = after.active.map_or("select", |i| TOOLS[i]).into();
    for (g, (key, _, _)) in GROUPS.into_iter().enumerate() {
        v[key] = TOOLS[after.groups[g]].into();
    }
    if EditorStyles::read(&prefs) != Some(after) {
        return Err(INVALID);
    }
    save_preferences(base, &prefs)
}

#[test]
fn capture_preferences_round_trip_and_preserve_other_settings() {
    use std::fs;
    let base = std::env::temp_dir().join(format!(
        "mori-capture-style-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let path = base.join("preferences.json");
    let old = serde_json::json!({"OtpSound":false,"Other":{"unchanged":1},"ScreenshotEditor":{
    "Color":0xff123456u32,"Width":5,"ActiveTool":"number","Tools":{
        "text":{"FontSize":35,"Color":0xff654321u32,"extra":1}
    }}});
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let initial = EditorStyles::read(&preferences(&base).unwrap()).unwrap();
    assert_eq!(initial.active, Some(8));
    assert_eq!(initial.tools[9].ink, 0x123456);
    let mut next = initial;
    next.select(Some(3));
    next.select(Some(7));
    next.tools[7].font = 41;
    save(&base, initial, next).unwrap();
    let prefs = preferences(&base).unwrap();
    assert_eq!(EditorStyles::read(&prefs), Some(next));
    assert_eq!(prefs["Other"], old["Other"]);
    assert_eq!(prefs["OtpSound"], false);
    let editor = &prefs["ScreenshotEditor"];
    assert_eq!(editor["LineTool"], "arrow");
    assert_eq!(editor["Tools"]["text"]["extra"], 1);
    assert_eq!(editor["Color"], 0xff654321u32);
    assert_eq!(editor["Tools"]["number"]["Color"], 0xff123456u32);
    assert!(save(&base, initial, EditorStyles::default()).is_err());
    let broken = br#"{"ScreenshotEditor":{"Tools":{"text":{"FontSize":999}}}}"#;
    fs::write(&path, broken).unwrap();
    assert!(save(&base, EditorStyles::default(), next).is_err());
    assert_eq!(fs::read(&path).unwrap(), broken);
    fs::remove_file(path).unwrap();
    fs::remove_dir(base).unwrap();
}
