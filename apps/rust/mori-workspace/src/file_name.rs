//! Presentation plan for the native text measurers. Never alter a file
//! identifier, path, clipboard value or accessible label to fit the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Suffix {
    pub extension: usize,
    pub version: usize,
    pub photo_time: usize,
}
fn digits(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}
fn version(base: &str) -> Option<usize> {
    let body = base.strip_suffix([')', '）']).unwrap_or(base);
    let at = body.rfind(['V', 'v'])?;
    let sep = body[..at].chars().next_back();
    if sep.is_some_and(|c| !matches!(c, '-' | '_' | ' ' | '.' | '（' | '(')) {
        return None;
    }
    let mut parts = body[at + 1..].split('.');
    if !digits(parts.next()?, 1, 4) {
        return None;
    }
    for (i, n) in parts.enumerate() {
        if i >= 2 || !digits(n, 1, 3) {
            return None;
        }
    }
    Some(base[at..].chars().count() + usize::from(sep.is_some()))
}
fn camera(base: &str) -> Option<usize> {
    let stamp = base.strip_prefix("Mori_")?;
    let (day, time) = stamp.split_once('_')?;
    if !digits(day, 8, 8) {
        return None;
    }
    let plain = if let Some((s, dup)) = time.split_once(" (") {
        if !digits(dup.strip_suffix(')')?, 1, 20) {
            return None;
        }
        s
    } else {
        time
    };
    let (clock, millis) = plain.split_once('_')?;
    (digits(clock, 6, 6) && digits(millis, 3, 3)).then_some(time.len())
}
pub fn suffix(name: &str) -> Option<Suffix> {
    let (base, ext) = name.rsplit_once('.')?;
    if base.is_empty()
        || ext.len() > 12
        || !ext.as_bytes().first()?.is_ascii_alphanumeric()
        || !ext
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_+-".contains(&c))
    {
        return None;
    }
    let tar = base.len() > 4
        && base
            .get(base.len() - 4..)
            .is_some_and(|end| end.eq_ignore_ascii_case(".tar"))
        && ["gz", "xz", "bz2"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s));
    let extension = ext.len() + 1 + if tar { 4 } else { 0 };
    let stem = &name[..name.len() - extension];
    Some(Suffix {
        extension,
        version: version(stem).unwrap_or(0),
        photo_time: if ext.eq_ignore_ascii_case("jpg") {
            camera(stem).unwrap_or(0)
        } else {
            0
        },
    })
}
impl Suffix {
    /// The first value is the minimum readable prefix. Candidates are
    /// grapheme counts ending immediately before the ASCII extension.
    pub fn choices(self, stem_len: usize) -> [usize; 6] {
        let tail = (stem_len / 3).min(6);
        let min = if self.photo_time != 0 {
            0
        } else if self.version != 0 {
            3
        } else {
            4
        };
        [
            min,
            if self.photo_time > 0 {
                self.photo_time + 5
            } else {
                0
            },
            self.photo_time,
            self.version,
            tail,
            tail / 2,
        ]
    }
}
#[test]
fn file_names_distinguish_revisions_bursts_and_archives() {
    assert_eq!(suffix("交付合同（v2.3.1）.docx").unwrap().version, 8);
    assert_eq!(suffix("archive-v12.TAR.GZ").unwrap().extension, 7);
    assert_eq!(
        suffix("Mori_20261221_195403_007 (2).JPG")
            .unwrap()
            .choices(28)[..3],
        [0, 19, 14]
    );
    assert_eq!(suffix("Mori_20261221_bad.jpg").unwrap().photo_time, 0);
    assert!(suffix(".gitignore").is_none());
    assert!(suffix("合同.").is_none());
    assert_eq!(suffix("archivev2.zip").unwrap().version, 0);
}
