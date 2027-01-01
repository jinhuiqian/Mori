//! Search aliases match the Windows launcher. ICU is optional and loaded
//! from System32 for the lifetime of a single catalog build.
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::*,
};
pub(super) const SETTINGS:&[(&str,&str,&str,&str)]=&[
    ("system:display","显示设置","显示器 分辨率 缩放 亮度 xianshi xs xssz fenbianlv fbl liangdu display monitor resolution brightness","ms-settings:display"),
    ("system:bluetooth","蓝牙","lanya ly bluetooth 蓝牙设备","ms-settings:bluetooth"),
    ("system:personalization","个性化","gexinghua gxh 外观 personalization appearance","ms-settings:personalization"),
    ("system:background","桌面背景","壁纸 zhuomianbeijing zmbj bizhi bz wallpaper background","ms-settings:personalization-background"),
    ("system:colors","颜色与深浅模式","主题颜色 深色 浅色 yanse ys shense colors dark light mode","ms-settings:personalization-colors"),
    ("system:sound","声音设置","音量 扬声器 麦克风 shengyin sy yinliang yl maikefeng sound volume audio microphone","ms-settings:sound"),
    ("system:network","网络与 Internet","网络连接 wangluo wl network internet","ms-settings:network-status"),
    ("system:wifi","Wi-Fi","无线网络 wifi wlan wuxianwangluo wxwl","ms-settings:network-wifi"),
    ("system:apps","已安装的应用","应用管理 卸载软件 yingyong yy installed apps uninstall","ms-settings:appsfeatures"),
    ("system:defaults","默认应用","默认浏览器 morenyingyong mryy default apps browser","ms-settings:defaultapps"),
    ("system:updates","Windows 更新","系统更新 gengxin gx windows update","ms-settings:windowsupdate"),
    ("system:taskbar","任务栏","renwulan rwl taskbar","ms-settings:taskbar"),
    ("system:date","日期和时间","时区 riqi rq shijian sj date time timezone","ms-settings:dateandtime"),
    ("system:mouse","鼠标设置","shubiao sb mouse cursor","ms-settings:mousetouchpad"),
    ("system:storage","存储设置","磁盘空间 cunchu cc cipan kongjian storage disk space","ms-settings:storagesense"),
];
const ALIASES: &[(&str, &str)] = &[
    ("Visual Studio Code", "vscode vs code"),
    ("夸克", "kuake kk quark"),
    ("剪映", "jianying jy"),
    ("微信", "weixin wx wechat"),
    ("企业微信", "qiyeweixin qywx wecom"),
    ("钉钉", "dingding dd dingtalk"),
    ("飞书", "feishu fs lark"),
    ("记事本", "jishiben jsb notepad"),
    ("计算器", "jisuanqi jsq calculator"),
    ("画图", "huatu ht paint"),
    ("设置", "shezhi sz settings"),
    ("资源管理器", "ziyuanguanliqi zyglq files explorer"),
    ("终端", "zhongduan zd terminal"),
    ("截图", "jietu jt snipping"),
    ("网易云音乐", "wangyiyunyinyue wyyyy music"),
    ("百度网盘", "baiduwangpan bdwp"),
    ("腾讯会议", "tengxunhuiyi txhy meeting"),
    ("浏览器", "liulanqi llq browser"),
];
type Open = unsafe extern "C" fn(
    *const u16,
    i32,
    i32,
    *const u16,
    i32,
    *mut c_void,
    *mut i32,
) -> *mut c_void;
type Apply = unsafe extern "C" fn(*mut c_void, *mut u16, *mut i32, i32, i32, *mut i32, *mut i32);
type Close = unsafe extern "C" fn(*mut c_void);
struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
pub(super) struct Pinyin {
    _dll: Library,
    handle: *mut c_void,
    apply: Apply,
    close: Close,
}
impl Drop for Pinyin {
    fn drop(&mut self) {
        unsafe { (self.close)(self.handle) }
    }
}
impl Pinyin {
    pub fn new() -> Option<Self> {
        unsafe {
            let m = LoadLibraryExW(
                windows_sys::core::w!("icu.dll"),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if m.is_null() {
                return None;
            }
            let dll = Library(m);
            let open: Open =
                std::mem::transmute(GetProcAddress(m, c"utrans_openU".as_ptr().cast())?);
            let apply: Apply =
                std::mem::transmute(GetProcAddress(m, c"utrans_transUChars".as_ptr().cast())?);
            let close: Close =
                std::mem::transmute(GetProcAddress(m, c"utrans_close".as_ptr().cast())?);
            let key = "Han-Latin; Latin-ASCII; Lower"
                .encode_utf16()
                .collect::<Vec<_>>();
            let mut error = 0;
            let handle = open(
                key.as_ptr(),
                key.len() as i32,
                0,
                null(),
                0,
                null_mut(),
                &mut error,
            );
            if handle.is_null() {
                return None;
            }
            (error <= 0).then_some(Self {
                _dll: dll,
                handle,
                apply,
                close,
            })
        }
    }
    fn convert(&self, name: &str) -> Option<String> {
        let mut buf = [0u16; 4096];
        let mut n = 0;
        for (i, c) in name.encode_utf16().enumerate() {
            *buf.get_mut(i)? = c;
            n += 1
        }
        let mut limit = n;
        let mut status = 0;
        unsafe {
            (self.apply)(
                self.handle,
                buf.as_mut_ptr(),
                &mut n,
                buf.len() as i32,
                0,
                &mut limit,
                &mut status,
            );
        }
        if status > 0 {
            return None;
        }
        String::from_utf16(buf.get(..n as usize)?).ok()
    }
}
// The original launcher used the GB2312 section boundaries for favorites.
// Keep ASCII runs intact (e.g. "API 文档" → "apiwd"), with no ICU cold start.
pub(super) fn initials(name: &str) -> String {
    const STARTS: [i32; 23] = [
        -20319, -20284, -19776, -19219, -18711, -18527, -18240, -17923, -17418, -16475, -16213,
        -15641, -15166, -14923, -14915, -14631, -14150, -14091, -13319, -12839, -12557, -11848,
        -11056,
    ];
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !c.is_ascii() && c.len_utf16() == 1 {
            let mut gb = [0u8; 2];
            let unit = c as u16;
            let n = unsafe {
                windows_sys::Win32::Globalization::WideCharToMultiByte(
                    936,
                    0,
                    &unit,
                    1,
                    gb.as_mut_ptr(),
                    2,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                )
            };
            if n != 2 {
                continue;
            }
            let code = i32::from(u16::from_be_bytes(gb)) - 65536;
            if (-20319..=-10247).contains(&code) {
                let ix = STARTS.partition_point(|&lo| lo <= code) - 1;
                out.push(b"abcdefghjklmnopqrstwxyz"[ix] as char);
            }
        }
    }
    out
}

pub(super) fn keywords(name: &str, icu: Option<&Pinyin>) -> String {
    let lower = name.to_lowercase();
    let mut result = ALIASES
        .iter()
        .filter(|(k, _)| lower.contains(&k.to_lowercase()))
        .map(|t| t.1)
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(latin) = icu
        .filter(|_| !name.is_ascii())
        .and_then(|v| v.convert(name))
    {
        let words = latin
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>();
        result.push_str(&format!(
            " {} {} {}",
            words.join(" "),
            words.concat(),
            words
                .iter()
                .filter_map(|w| w.chars().next())
                .collect::<String>()
        ));
    }
    result
}
#[test]
fn aliases_and_optional_pinyin_match_windows_names() {
    assert_eq!(initials("API 文档 · 合同"), "apiwdht");
    assert!(keywords("Visual Studio Code", None).contains("vscode"));
    assert!(keywords("网易云音乐", None).contains("wyyyy"));
    if let Some(v) = Pinyin::new() {
        let keys = keywords("日常工具", Some(&v));
        assert!(
            keys.contains("richanggongju") && keys.contains("rcgj"),
            "{keys}"
        );
    }
}
