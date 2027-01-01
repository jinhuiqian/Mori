//! Private, per-peer snapshots. The platform performs authenticated encryption
//! with its system key. This module only transports the existing sealed bytes.
use crate::journal::string;
use jni_sys::{jboolean, jbyteArray, jlongArray, jobject, jstring, JNIEnv};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::UNIX_EPOCH,
};

const MAX: u64 = 48 << 20;
const CHUNK: usize = 64 << 10;
type Stamp = [i64; 5]; // length, modification time (s + ns), file identity, legacy backup
static FILES: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];

fn metadata(path: &Path) -> Option<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(info) => Some(Some(info)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}
fn directory(path: &Path, create: bool) -> Option<()> {
    match metadata(path)? {
        Some(m) => m.is_dir().then_some(()),
        None if create => fs::create_dir(path).ok(),
        None => Some(()),
    }
}
fn location(root: &Path, peer: &str, history: bool, create: bool) -> Option<PathBuf> {
    if !root.is_absolute() || peer.len() != 64 || !peer.bytes().all(|v| v.is_ascii_hexdigit()) {
        return None;
    }
    directory(root, false)?;
    if history {
        let dir = root.join("clipboard-history");
        directory(&dir, create)?;
        Some(dir.join(format!("{peer}.bin")))
    } else {
        let dir = root.join("todo");
        directory(&dir, create)?;
        let dir = dir.join(peer);
        directory(&dir, create)?;
        Some(dir.join("state.bin"))
    }
}
fn stamp(info: &fs::Metadata, backup: bool) -> Option<Stamp> {
    if !info.is_file() || !(1..=MAX).contains(&info.len()) {
        return None;
    }
    let time = info.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    #[cfg(unix)]
    let identity = std::os::unix::fs::MetadataExt::ino(info) as i64;
    #[cfg(not(unix))]
    let identity = 0;
    Some([
        info.len() as i64,
        time.as_secs() as i64,
        time.subsec_nanos() as i64,
        identity,
        backup as i64,
    ])
}
fn current(file: &Path) -> Option<(PathBuf, Stamp)> {
    // AtomicFile's legacy .bak is the last committed state. Its .new was
    // never committed. Do not mutate either while trying to decrypt a load.
    let backup = file.with_extension("bin.bak");
    let primary = metadata(file)?;
    if primary.as_ref().is_some_and(|m| !m.is_file()) {
        return None;
    }
    if let Some(info) = metadata(&backup)? {
        return Some((backup, stamp(&info, true)?));
    }
    let id = match primary {
        None => [0; 5],
        Some(info) => stamp(&info, false)?,
    };
    Some((file.into(), id))
}

fn write(
    file: &Path,
    expected: Stamp,
    copy: impl FnOnce(&mut File) -> Option<()>,
) -> Option<Stamp> {
    let (prior, actual) = current(file)?;
    if actual != expected {
        return None;
    } // a retired connection cannot replace a newer commit
    let tmp = file.with_extension("bin.mori-new");
    if let Some(info) = metadata(&tmp)? {
        if !info.is_file() {
            return None;
        }
        fs::remove_file(&tmp).ok()?;
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .ok()?;
    let result = (|| {
        copy(&mut output)?;
        output.sync_all().ok()?;
        drop(output);
        let next = stamp(&fs::metadata(&tmp).ok()?, false)?;
        // Restore only after the caller successfully opened the old envelope.
        // A crash between these renames leaves the prior version readable.
        if actual[4] != 0 {
            fs::rename(prior, file).ok()?;
        }
        fs::rename(&tmp, file).ok()?;
        #[cfg(unix)]
        if let Some(dir) = file.parent().and_then(|p| File::open(p).ok()) {
            let _ = dir.sync_all();
        }
        Some(next)
    })();
    if result.is_none() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

// A null payload means read. A failed operation returns null and never
// publishes a new stamp. Use array regions, not a second full-sized snapshot.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriReplicaFile_access(
    env: *mut JNIEnv,
    _: jobject,
    base: jstring,
    peer: jstring,
    history: jboolean,
    version: jlongArray,
    payload: jbyteArray,
) -> jbyteArray {
    let result = (|| {
        let root = unsafe { string(env, base, 4096) }?;
        let peer = unsafe { string(env, peer, 64) }?;
        let api = unsafe { &**env };
        let (len, check, store_version) = (
            api.GetArrayLength?,
            api.ExceptionCheck?,
            api.SetLongArrayRegion?,
        );
        if version.is_null() || unsafe { len(env, version) } != 5 {
            return None;
        }
        let _lock = FILES[(history != 0) as usize].lock().ok()?;
        let file = location(Path::new(&root), &peer, history != 0, !payload.is_null())?;
        let mut buf = vec![0u8; CHUNK];
        let (data, next) = if payload.is_null() {
            let (path, stamp) = current(&file)?;
            let n = stamp[0] as usize;
            let output = unsafe { api.NewByteArray?(env, n as i32) };
            if output.is_null() {
                return None;
            }
            if n > 0 {
                let mut input = File::open(path).ok()?;
                for start in (0..n).step_by(CHUNK) {
                    let size = (n - start).min(CHUNK);
                    input.read_exact(&mut buf[..size]).ok()?;
                    unsafe {
                        api.SetByteArrayRegion?(
                            env,
                            output,
                            start as i32,
                            size as i32,
                            buf.as_ptr().cast(),
                        )
                    }
                    if unsafe { check(env) } != 0 {
                        return None;
                    }
                }
                if input.read(&mut buf[..1]).ok()? != 0 {
                    return None;
                }
            }
            (output, stamp)
        } else {
            let n = unsafe { len(env, payload) } as usize;
            if !(1..=MAX as usize).contains(&n) {
                return None;
            }
            let mut expected = [0; 5];
            unsafe { api.GetLongArrayRegion?(env, version, 0, 5, expected.as_mut_ptr()) }
            if unsafe { check(env) } != 0 {
                return None;
            }
            let next = write(&file, expected, |out| {
                for start in (0..n).step_by(CHUNK) {
                    let size = (n - start).min(CHUNK);
                    unsafe {
                        api.GetByteArrayRegion?(
                            env,
                            payload,
                            start as i32,
                            size as i32,
                            buf.as_mut_ptr().cast(),
                        )
                    }
                    if unsafe { check(env) } != 0 {
                        return None;
                    }
                    out.write_all(&buf[..size]).ok()?;
                }
                Some(())
            })?;
            (payload, next)
        };
        unsafe { store_version(env, version, 0, 5, next.as_ptr()) }
        Some(data)
    })();
    result.unwrap_or(std::ptr::null_mut())
}
