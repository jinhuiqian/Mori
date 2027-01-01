//! Only fixed, local, protected service paths are accepted. Queries and the
//! user's own Everything instance never pass through this installer.
use super::{path16, scan, Result};
use ring::digest::{Context, SHA256};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, GENERIC_WRITE},
    Security::*,
    Storage::FileSystem::*,
};

const PIN: &str = "F191F756996A14A11E5445FA7103D302EFD510CF2FBF920E6C0C8ED51D512E36";
const ACCESS: &str = "搜索组件目录权限异常，请修复安装目录。";
const MUTATE: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_WRITE_EA
    | FILE_WRITE_ATTRIBUTES
    | FILE_DELETE_CHILD
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | GENERIC_WRITE
    | GENERIC_ALL;

// NT AUTHORITY\SYSTEM, BUILTIN\Administrators and TrustedInstaller.
fn trusted_sid(bytes: &[u8]) -> bool {
    if bytes.len() < 8
        || bytes[0] != 1
        || bytes[2..8] != [0, 0, 0, 0, 0, 5]
        || bytes.len() != 8 + 4 * bytes[1] as usize
    {
        return false;
    }
    let matches = |ids: &[u32]| {
        ids.len() == bytes[1] as usize
            && bytes[8..]
                .chunks_exact(4)
                .zip(ids)
                .all(|(b, id)| b == id.to_le_bytes())
    };
    matches(&[18])
        || matches(&[32, 544])
        || matches(&[
            80, 956008885, 3418522649, 1831038044, 1853292631, 2271478464,
        ])
}

unsafe fn protected_acl(sd: PSECURITY_DESCRIPTOR) -> bool {
    let mut owner = null_mut();
    let mut acl = null_mut();
    let (mut present, mut defaulted) = (0, 0);
    if IsValidSecurityDescriptor(sd) == 0
        || GetSecurityDescriptorOwner(sd, &mut owner, &mut defaulted) == 0
        || owner.is_null()
        || IsValidSid(owner) == 0
        || !trusted_sid(std::slice::from_raw_parts(
            owner.cast(),
            GetLengthSid(owner) as usize,
        ))
        || GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted) == 0
        || present == 0
        || acl.is_null()
        || IsValidAcl(acl) == 0
    {
        return false;
    }
    for i in 0..(*acl).AceCount as u32 {
        let mut raw = null_mut();
        if GetAce(acl, i, &mut raw) == 0 || raw.is_null() {
            return false;
        }
        let head = &*raw.cast::<ACE_HEADER>();
        if head.AceFlags as u32 & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        // Standard deny entries cannot grant write access. Fail closed on
        // object-specific and conditional grants we cannot evaluate here.
        match head.AceType {
            1 => continue,
            0 if head.AceSize >= 16 => {
                let grant = &*raw.cast::<ACCESS_ALLOWED_ACE>();
                let sid =
                    std::slice::from_raw_parts(raw.cast::<u8>().add(8), head.AceSize as usize - 8);
                if grant.Mask & MUTATE != 0 && !trusted_sid(sid) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}
pub(super) fn protected(path: &Path) -> Result<()> {
    if !scan::plain_path(path) {
        return Err(ACCESS);
    }
    let name = path16(path);
    let flags = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut size = 0;
    unsafe {
        GetFileSecurityW(name.as_ptr(), flags, null_mut(), 0, &mut size);
        if size == 0 || size > 256 * 1024 {
            return Err(ACCESS);
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let sd = buf.as_mut_ptr().cast();
        if GetFileSecurityW(name.as_ptr(), flags, sd, size, &mut size) == 0 || !protected_acl(sd) {
            return Err(ACCESS);
        }
    }
    Ok(())
}
fn pinned(mut input: impl Read) -> bool {
    let mut key = Context::new(&SHA256);
    let mut buf = [0u8; 32768];
    loop {
        match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => key.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let hash = key.finish();
    hash.as_ref()
        .iter()
        .zip(PIN.as_bytes().chunks_exact(2))
        .all(|(&v, p)| {
            let hex = b"0123456789ABCDEF";
            [hex[(v >> 4) as usize], hex[(v & 15) as usize]] == p
        })
}
pub(super) fn reader(path: &Path, max: u64) -> Option<File> {
    if !scan::plain_path(path) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || info.nNumberOfLinks != 1
        || file.metadata().ok()?.len() > max
    {
        return None;
    }
    Some(file)
}
pub(super) fn verified(path: &Path) -> Option<File> {
    use std::io::Seek;
    let mut f = reader(path, 32 << 20)?;
    if !pinned(&mut f) {
        return None;
    }
    f.rewind().ok()?;
    Some(f)
}
#[test]
fn service_payload_and_directory_permissions_require_exact_identity() {
    assert_eq!(PIN.len(), 64);
    assert!(!pinned(&b"not the bundled component"[..]));
    assert!(trusted_sid(&[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]));
    assert!(trusted_sid(&[
        1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0
    ]));
    assert!(!trusted_sid(&[
        1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 33, 2, 0, 0
    ]));
    assert!(!trusted_sid(&[1, 1, 0, 0, 0, 0, 0, 5, 18]));
    assert_eq!(MUTATE & FILE_GENERIC_READ, 0);
    assert_ne!(MUTATE & FILE_DELETE_CHILD, 0);
}
