//! The only offline engine. Each worker owns at most one context, reused
//! across input surfaces, language pairs and OCR regions.
use super::{executable, packages, verify, Language, Result, MODEL};
use std::{
    ffi::{c_char, c_void, CString},
    fs::File,
    os::windows::ffi::OsStrExt,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::*,
};

type Init = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void);
type Translate = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_char,
    *const c_char,
    *mut u8,
    u32,
) -> i32;
const UNAVAILABLE: &str = "翻译组件缺失或版本不匹配，请检查安装包。";
const LONG: &str = "翻译片段过长，请缩小选区。";
struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
pub(super) struct Engine {
    context: *mut c_void,
    call: Translate,
    close: Close,
    _module: Module,
    _model: File,
    buffer: Vec<u8>,
}
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.context);
        }
    }
}
fn accelerated() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("avx2")
            && std::is_x86_feature_detected!("fma")
            && std::is_x86_feature_detected!("f16c")
            && std::is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}
impl Engine {
    pub fn open() -> Result<Self> {
        Self::load(accelerated())
    }
    fn load(fast: bool) -> Result<Self> {
        let (file, proof) = if fast {
            ("MoriVox-avx2.dll", env!("MORI_VOX_AVX2"))
        } else {
            ("MoriVox.dll", env!("MORI_VOX_PORTABLE"))
        };
        let (len, hash) = proof.split_once(':').ok_or(UNAVAILABLE)?;
        let path = executable()?.join("Translation").join(file);
        let (model, _model) = packages::model()?;
        let filename = CString::new(model.to_str().ok_or(MODEL)?).map_err(|_| MODEL)?;
        let _lock = verify(&path, Some(len.parse().map_err(|_| UNAVAILABLE)?), hash)
            .map_err(|_| UNAVAILABLE)?;
        let dll = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        unsafe {
            let raw = LoadLibraryExW(
                dll.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
            );
            if raw.is_null() {
                return Err(UNAVAILABLE);
            }
            let _module = Module(raw);
            let init: Init = std::mem::transmute(
                GetProcAddress(raw, c"mori_vox_open_v1".as_ptr().cast()).ok_or(UNAVAILABLE)?,
            );
            let close: Close = std::mem::transmute(
                GetProcAddress(raw, c"mori_vox_close_v1".as_ptr().cast()).ok_or(UNAVAILABLE)?,
            );
            let call: Translate = std::mem::transmute(
                GetProcAddress(raw, c"mori_vox_translate_v1".as_ptr().cast()).ok_or(UNAVAILABLE)?,
            );
            let context = init(filename.as_ptr());
            if context.is_null() {
                return Err(MODEL);
            }
            Ok(Self {
                context,
                call,
                close,
                _module,
                _model,
                buffer: vec![0; 32768],
            })
        }
    }
    pub fn infer(&mut self, s: &str, from: Language, to: Language) -> Result<String> {
        let input = CString::new(s).map_err(|_| "原文包含无效字符。")?;
        let n = unsafe {
            (self.call)(
                self.context,
                input.as_ptr(),
                from.code()?.as_ptr(),
                to.code()?.as_ptr(),
                self.buffer.as_mut_ptr(),
                self.buffer.len() as u32,
            )
        };
        if n == -2 {
            return Err(LONG);
        }
        if n <= 0 || n as usize > self.buffer.len() {
            return Err(MODEL);
        }
        let value = std::str::from_utf8(&self.buffer[..n as usize])
            .map_err(|_| MODEL)?
            .trim();
        if value.is_empty() || value.contains(['\0', '\u{fffd}']) {
            return Err(MODEL);
        }
        Ok(value.to_owned())
    }
}

impl Language {
    pub(crate) fn target(id: i32) -> Option<Self> {
        [Self::Chinese, Self::English, Self::Japanese, Self::Korean]
            .get(id as usize)
            .copied()
    }
    fn code(self) -> Result<&'static std::ffi::CStr> {
        Ok(match self {
            Self::Chinese => c"zho_Hans",
            Self::English => c"eng_Latn",
            Self::Japanese => c"jpn_Jpan",
            Self::Korean => c"kor_Hang",
            Self::Other => return Err("未识别出原文语言，可选择 Google 在线。"),
        })
    }
}
