//! User-initiated version discovery. Both native clients use the same
//! release naming rules. A result can open a release page, never run a file.
use serde_json::Value;

pub(crate) const LIMIT: usize = 2 * 1024 * 1024;
pub(crate) const LIMITED: &str = "更新服务暂时受限";
const INVALID: &str = "版本信息不完整，请稍后重试";

#[derive(Debug, PartialEq)]
pub(crate) struct Offer {
    pub version: String,
    pub page: String,
}

impl Offer {
    pub(crate) fn caption(&self) -> String {
        format!("新版本 v{}", self.version)
    }
}

fn numbers(version: &str) -> Option<[u16; 3]> {
    let mut fields = version.split('.');
    let mut parts = [0; 3];
    for part in &mut parts {
        let raw = fields.next()?;
        if raw.len() > 5 || (raw.len() > 1 && raw.starts_with('0')) || !raw.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *part = raw.parse().ok()?;
    }
    fields.next().is_none().then_some(parts)
}

/// Read only the Location of GitHub's official latest-release permalink.
/// Never navigate to an arbitrary HTTP redirect or accept draft/preview names.
pub(crate) fn latest(location: &str, version: &str) -> Result<Option<Offer>, &'static str> {
    let name = location.strip_prefix("https://github.com/jinhuiqian/Mori/releases/tag/v")
        .or_else(|| location.strip_prefix("/jinhuiqian/Mori/releases/tag/v"))
        .ok_or(INVALID)?;
    let latest = numbers(name).ok_or(INVALID)?;
    let current = numbers(version).ok_or(INVALID)?;
    Ok((latest > current).then(|| Offer {
        version: name.to_owned(),
        page: format!("https://github.com/jinhuiqian/Mori/releases/tag/v{name}"),
    }))
}

// Only the public X.Y.Z version travels through GitHub. Package build
// numbers belong to the OS installers and the separate paired-device channel.
pub(crate) fn check(data: &[u8], suffix: &str, version: &str) -> Result<Option<Offer>, &'static str> {
    if data.len() > LIMIT { return Err(INVALID); }
    let current = numbers(version).ok_or(INVALID)?;
    let entries: Vec<Value> = serde_json::from_slice(data).map_err(|_| INVALID)?;
    let mut newest = None;
    for entry in &entries {
        if entry["draft"] != false || entry["prerelease"] != false {
            continue;
        }
        let Some(name) = entry["tag_name"].as_str().and_then(|s| s.strip_prefix('v'))
        else { continue };
        let Some(parts) = numbers(name) else { continue };
        let Some(assets) = entry["assets"].as_array() else { continue };
        let expected = format!("Mori-{name}{suffix}");
        if assets.iter().any(|file| {
            file["state"] == "uploaded" && file["size"].as_u64().unwrap_or(0) > 0
                && file["name"].as_str() == Some(expected.as_str())
        }) {
            newest = newest.max(Some((parts, name)));
        }
    }
    let Some((parts, name)) = newest else { return Err("暂无适用的公开版本") };
    Ok((parts > current).then(|| Offer {
        version: name.to_owned(),
        page: format!("https://github.com/jinhuiqian/Mori/releases/tag/v{name}"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const APK: &str = "-android.apk";
    const ZIP: &str = "-windows-x64.zip";

    fn release(version: &str, suffix: &str) -> Value {
        json!({
            "tag_name":format!("v{version}"),"draft":false,"prerelease":false,
            "assets":[{"state":"uploaded","name":format!("Mori-{version}{suffix}"),"size":1234}]
        })
    }

    #[test]
    fn latest_requires_the_exact_release_origin_and_a_stable_version() {
        let base = "https://github.com/jinhuiqian/Mori/releases/tag/v";
        let url = format!("{base}1.0.10");
        assert_eq!(latest(&url, "1.0.9").unwrap().unwrap().page, url);
        assert_eq!(latest(&url, "1.0.10"), Ok(None));
        assert_eq!(latest("/jinhuiqian/Mori/releases/tag/v1.0.2", "1.0.3"), Ok(None));
        for bad in ["1.0.2-beta", "1.1.0?next=x", "1.0.0/", "1.01.0", "1.2.0-123"] {
            assert!(latest(&format!("{base}{bad}"), "1.0.0").is_err());
        }
        assert!(latest("https://example.com/jinhuiqian/Mori/releases/tag/v2.0.0", "1.0.0").is_err());
    }

    #[test]
    fn stable_updates_use_numeric_versions_per_platform() {
        let data = json!([
            release("1.0.2", ZIP), release("1.0.1", APK), release("1.0.10", ZIP),
            release("1.0.0", APK), release("1.0.9", ZIP)
        ]).to_string();
        let android = check(data.as_bytes(), APK, "1.0.0").unwrap().unwrap();
        assert_eq!(android.caption(), "新版本 v1.0.1");
        assert_eq!(android.page, "https://github.com/jinhuiqian/Mori/releases/tag/v1.0.1");
        assert_eq!(check(data.as_bytes(), APK, "1.0.1"), Ok(None));
        assert_eq!(check(data.as_bytes(), APK, "1.0.2"), Ok(None));
        assert_eq!(check(data.as_bytes(), ZIP, "1.0.9").unwrap().unwrap().version, "1.0.10");
    }

    #[test]
    fn require_an_uploaded_package_matching_its_release() {
        let mut draft = release("2.0.0", APK);
        draft["draft"] = json!(true);
        let mut beta = release("3.0.0", APK);
        beta["prerelease"] = json!(true);
        let mut wrong = release("4.0.0", APK);
        wrong["tag_name"] = json!("v4.0.1");
        let mut empty = release("5.0.0", APK);
        empty["assets"][0]["size"] = json!(0);
        let data = json!([
            draft, beta, wrong, empty, release("1.0.0", APK), release("6.0.0", "-android-unsigned.apk"),
            release("../bad", APK), release("1.0.02", APK), release("1.0.1-180", APK)
        ]).to_string();
        assert_eq!(check(data.as_bytes(), APK, "1.0.0"), Ok(None));
        assert!(check(data.as_bytes(), ZIP, "1.0.0").is_err());
        assert!(check(b"invalid", APK, "1.0.0").is_err());
    }
}
