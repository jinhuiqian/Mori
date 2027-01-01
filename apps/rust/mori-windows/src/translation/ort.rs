//! Minimal ONNX Runtime 1.23.2 CPU ABI. Indices verified with
//! offsetof(OrtApi, field) / sizeof(void*) from the pinned NuGet header.
//! The verified DLL is loaded only by the short-lived translation worker.
use super::{verify, Result, MODEL};
use std::{
    ffi::{c_void, CStr, CString},
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::null_mut,
};
type P = *mut c_void;
#[repr(C)]
struct Base {
    api: unsafe extern "system" fn(u32) -> *const P,
    version: unsafe extern "system" fn() -> *const i8,
}
#[allow(non_snake_case)]
struct Api {
    CreateEnv: unsafe extern "system" fn(i32, *const u8, *mut P) -> P,
    ReleaseStatus: unsafe extern "system" fn(P),
    ReleaseEnv: unsafe extern "system" fn(P),
    CreateSession: unsafe extern "system" fn(P, *const u16, P, *mut P) -> P,
    ReleaseSession: unsafe extern "system" fn(P),
    CreateSessionOptions: unsafe extern "system" fn(*mut P) -> P,
    ReleaseSessionOptions: unsafe extern "system" fn(P),
    SetIntraOpNumThreads: unsafe extern "system" fn(P, i32) -> P,
    SetInterOpNumThreads: unsafe extern "system" fn(P, i32) -> P,
    DisableMemPattern: unsafe extern "system" fn(P) -> P,
    SetSessionGraphOptimizationLevel: unsafe extern "system" fn(P, i32) -> P,
    AddSessionConfigEntry: unsafe extern "system" fn(P, *const u8, *const u8) -> P,
    GetAllocatorWithDefaultOptions: unsafe extern "system" fn(*mut P) -> P,
    SessionGetInputCount: unsafe extern "system" fn(P, *mut usize) -> P,
    SessionGetOutputCount: unsafe extern "system" fn(P, *mut usize) -> P,
    SessionGetInputName: unsafe extern "system" fn(P, usize, P, *mut P) -> P,
    SessionGetOutputName: unsafe extern "system" fn(P, usize, P, *mut P) -> P,
    AllocatorFree: unsafe extern "system" fn(P, P) -> P,
    Run: unsafe extern "system" fn(
        P,
        P,
        *const *const i8,
        *const P,
        usize,
        *const *const i8,
        usize,
        *mut P,
    ) -> P,
    CreateTensorAsOrtValue: unsafe extern "system" fn(P, *const i64, usize, i32, *mut P) -> P,
    GetTensorMutableData: unsafe extern "system" fn(P, *mut P) -> P,
    GetTensorTypeAndShape: unsafe extern "system" fn(P, *mut P) -> P,
    GetTensorShapeElementCount: unsafe extern "system" fn(P, *mut usize) -> P,
    GetTensorElementType: unsafe extern "system" fn(P, *mut i32) -> P,
    GetDimensionsCount: unsafe extern "system" fn(P, *mut usize) -> P,
    GetDimensions: unsafe extern "system" fn(P, *mut i64, usize) -> P,
    ReleaseTensorTypeAndShapeInfo: unsafe extern "system" fn(P),
    ReleaseValue: unsafe extern "system" fn(P),
}
const DLL: &str = "DEC964AB1EE36CC9B0AE247D13B376627992FC57DEC0454354017AB8FD84F1EA";
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
impl Api {
    unsafe fn load(path: &Path) -> Result<Self> {
        use windows_sys::Win32::System::LibraryLoader::*;
        let _lock = verify(path, None, DLL).map_err(|_| "文字识别组件缺失或版本不匹配。")?;
        let module = LoadLibraryExW(
            wide(path).as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return Err(MODEL);
        }
        let entry: unsafe extern "system" fn() -> *const Base = std::mem::transmute(
            GetProcAddress(module, c"OrtGetApiBase".as_ptr().cast()).ok_or(MODEL)?,
        );
        let base = entry().as_ref().ok_or(MODEL)?;
        let table = (base.api)(23);
        if table.is_null() {
            return Err(MODEL);
        }
        Ok(Self {
            CreateEnv: std::mem::transmute(*table.add(3)),
            ReleaseStatus: std::mem::transmute(*table.add(93)),
            ReleaseEnv: std::mem::transmute(*table.add(92)),
            CreateSession: std::mem::transmute(*table.add(7)),
            ReleaseSession: std::mem::transmute(*table.add(95)),
            CreateSessionOptions: std::mem::transmute(*table.add(10)),
            ReleaseSessionOptions: std::mem::transmute(*table.add(100)),
            SetIntraOpNumThreads: std::mem::transmute(*table.add(24)),
            SetInterOpNumThreads: std::mem::transmute(*table.add(25)),
            DisableMemPattern: std::mem::transmute(*table.add(17)),
            SetSessionGraphOptimizationLevel: std::mem::transmute(*table.add(23)),
            AddSessionConfigEntry: std::mem::transmute(*table.add(130)),
            GetAllocatorWithDefaultOptions: std::mem::transmute(*table.add(78)),
            SessionGetInputCount: std::mem::transmute(*table.add(30)),
            SessionGetOutputCount: std::mem::transmute(*table.add(31)),
            SessionGetInputName: std::mem::transmute(*table.add(36)),
            SessionGetOutputName: std::mem::transmute(*table.add(37)),
            AllocatorFree: std::mem::transmute(*table.add(76)),
            Run: std::mem::transmute(*table.add(9)),
            CreateTensorAsOrtValue: std::mem::transmute(*table.add(48)),
            GetTensorMutableData: std::mem::transmute(*table.add(51)),
            GetTensorTypeAndShape: std::mem::transmute(*table.add(65)),
            GetTensorShapeElementCount: std::mem::transmute(*table.add(64)),
            GetTensorElementType: std::mem::transmute(*table.add(60)),
            GetDimensionsCount: std::mem::transmute(*table.add(61)),
            GetDimensions: std::mem::transmute(*table.add(62)),
            ReleaseTensorTypeAndShapeInfo: std::mem::transmute(*table.add(99)),
            ReleaseValue: std::mem::transmute(*table.add(96)),
        })
    }
    fn check(&self, status: P) -> Result<()> {
        if status.is_null() {
            Ok(())
        } else {
            unsafe { (self.ReleaseStatus)(status) };
            Err(MODEL)
        }
    }
}
struct Owned(P, unsafe extern "system" fn(P));
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { (self.1)(self.0) }
        }
    }
}
impl Owned {
    fn new(f: unsafe extern "system" fn(P)) -> Self {
        Self(null_mut(), f)
    }
}
pub struct Runtime {
    api: Api,
    env: Owned,
    allocator: P,
}
pub struct Tensor(Owned);
pub struct Session {
    session: Owned,
    inputs: Vec<CString>,
    outputs: Vec<CString>,
}
impl Runtime {
    pub fn open(path: &Path) -> Result<Self> {
        unsafe {
            let api = Api::load(path)?;
            let mut env = Owned::new(api.ReleaseEnv);
            let mut allocator = null_mut();
            api.check((api.CreateEnv)(3, c"mori".as_ptr().cast(), &mut env.0))?;
            api.check((api.GetAllocatorWithDefaultOptions)(&mut allocator))?;
            Ok(Self {
                api,
                env,
                allocator,
            })
        }
    }
    pub fn session(&self, path: &Path, ni: usize, no: usize) -> Result<Session> {
        unsafe {
            let a = &self.api;
            let mut opts = Owned::new(a.ReleaseSessionOptions);
            a.check((a.CreateSessionOptions)(&mut opts.0))?;
            let threads =
                (std::thread::available_parallelism().map_or(1, |v| v.get()) / 3).clamp(1, 4);
            a.check((a.SetIntraOpNumThreads)(opts.0, threads as i32))?;
            a.check((a.SetInterOpNumThreads)(opts.0, 1))?;
            a.check((a.DisableMemPattern)(opts.0))?;
            a.check((a.SetSessionGraphOptimizationLevel)(opts.0, 0))?;
            a.check((a.AddSessionConfigEntry)(
                opts.0,
                c"session.intra_op.allow_spinning".as_ptr().cast(),
                c"0".as_ptr().cast(),
            ))?;
            let mut session = Owned::new(a.ReleaseSession);
            a.check((a.CreateSession)(
                self.env.0,
                wide(path).as_ptr(),
                opts.0,
                &mut session.0,
            ))?;
            let names = |input: bool, expected: usize| -> Result<Vec<CString>> {
                let mut count = 0;
                let size = if input {
                    a.SessionGetInputCount
                } else {
                    a.SessionGetOutputCount
                };
                let get = if input {
                    a.SessionGetInputName
                } else {
                    a.SessionGetOutputName
                };
                a.check(size(session.0, &mut count))?;
                if count != expected {
                    return Err(MODEL);
                }
                (0..count)
                    .map(|i| {
                        let mut ptr = null_mut();
                        a.check(get(session.0, i, self.allocator, &mut ptr))?;
                        if ptr.is_null() {
                            return Err(MODEL);
                        }
                        let s = CStr::from_ptr(ptr.cast()).to_owned();
                        a.check((a.AllocatorFree)(self.allocator, ptr))?;
                        Ok(s)
                    })
                    .collect()
            };
            Ok(Session {
                inputs: names(true, ni)?,
                outputs: names(false, no)?,
                session,
            })
        }
    }
    pub fn run(&self, model: &Session, feed: &[&Tensor]) -> Result<Vec<Tensor>> {
        let names = |v: &[CString]| v.iter().map(|n| n.as_ptr()).collect::<Vec<_>>();
        let inputs = names(&model.inputs);
        let outputs = names(&model.outputs);
        if inputs.len() != feed.len() {
            return Err(MODEL);
        }
        let slots = feed.iter().map(|v| v.0 .0).collect::<Vec<_>>();
        let mut out = vec![null_mut(); outputs.len()];
        let status = unsafe {
            (self.api.Run)(
                model.session.0,
                null_mut(),
                inputs.as_ptr(),
                slots.as_ptr(),
                inputs.len(),
                outputs.as_ptr(),
                outputs.len(),
                out.as_mut_ptr(),
            )
        };
        let result = out
            .into_iter()
            .map(|p| Tensor(Owned(p, self.api.ReleaseValue)))
            .collect::<Vec<_>>();
        self.api.check(status)?;
        if result.iter().any(|t| t.0 .0.is_null()) {
            return Err(MODEL);
        }
        Ok(result)
    }
    fn allocate(&self, dims: &[i64], kind: i32) -> Result<Tensor> {
        let mut ptr = Owned::new(self.api.ReleaseValue);
        self.api.check(unsafe {
            (self.api.CreateTensorAsOrtValue)(
                self.allocator,
                dims.as_ptr(),
                dims.len(),
                kind,
                &mut ptr.0,
            )
        })?;
        Ok(Tensor(ptr))
    }
    fn data(&self, t: &Tensor) -> Result<P> {
        let mut p = null_mut();
        self.api
            .check(unsafe { (self.api.GetTensorMutableData)(t.0 .0, &mut p) })?;
        if p.is_null() {
            Err(MODEL)
        } else {
            Ok(p)
        }
    }
    pub fn image(&self, planes: &[f32], n: usize, h: usize, w: usize) -> Result<Tensor> {
        if !(1..=4).contains(&n)
            || w == 0
            || h == 0
            || w > 4096
            || h > 4096
            || planes.len() != n * 3 * h * w
        {
            return Err(MODEL);
        }
        let t = self.allocate(&[n as i64, 3, h as i64, w as i64], 1)?;
        unsafe {
            std::ptr::copy_nonoverlapping(planes.as_ptr(), self.data(&t)?.cast(), planes.len())
        }
        Ok(t)
    }
    pub fn shape<const N: usize>(&self, t: &Tensor) -> Result<[usize; N]> {
        let a = &self.api;
        let mut info = Owned::new(a.ReleaseTensorTypeAndShapeInfo);
        let mut count = 0;
        let mut dims = [0; N];
        unsafe {
            a.check((a.GetTensorTypeAndShape)(t.0 .0, &mut info.0))?;
            a.check((a.GetDimensionsCount)(info.0, &mut count))?;
            if count != N {
                return Err(MODEL);
            }
            a.check((a.GetDimensions)(info.0, dims.as_mut_ptr(), N))?;
        }
        if dims.iter().any(|d| !(1..=100_000).contains(d)) {
            return Err(MODEL);
        }
        Ok(dims.map(|v| v as usize))
    }
    pub fn floats<'t>(&self, t: &'t Tensor, count: usize) -> Result<&'t [f32]> {
        unsafe {
            let a = &self.api;
            let mut shape = Owned::new(a.ReleaseTensorTypeAndShapeInfo);
            a.check((a.GetTensorTypeAndShape)(t.0 .0, &mut shape.0))?;
            let mut n = 0;
            let mut ty = 0;
            a.check((a.GetTensorElementType)(shape.0, &mut ty))?;
            a.check((a.GetTensorShapeElementCount)(shape.0, &mut n))?;
            if ty != 1 || n != count || n > 16_000_000 {
                return Err(MODEL);
            }
            Ok(std::slice::from_raw_parts(self.data(t)?.cast(), n))
        }
    }
}
