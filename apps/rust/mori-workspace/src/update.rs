//! Shared manifest contract for the paired Windows host and Android installer.
pub const MAX_MANIFEST: u64 = 4096;
pub const MAX_APK: i64 = 100 * 1024 * 1024;

pub fn valid(package: &str, code: i64, name: &str, hash: &str, size: i64) -> bool {
    package == "dev.mori"
        && code > 0
        && (100_000..=MAX_APK).contains(&size)
        && (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+_-".contains(&b))
        && hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
}
