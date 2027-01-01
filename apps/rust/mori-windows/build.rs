//! Attach the version and icon to the Rust executable, without a runner.
#[path = "src/graphics/pack.rs"]
mod pack;
use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    // Cargo may reuse a compiled build script across isolated checkouts.
    // Always pin the engines, artwork and version of the current checkout.
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"))
        .ancestors()
        .nth(3)
        .unwrap()
        .to_owned();
    // Pin both CPU engines to this build; a loose sidecar manifest cannot
    // authorize loading a replaced DLL. No native dependency in the UI.
    for (name, key) in [
        ("MoriVox.dll", "MORI_VOX_PORTABLE"),
        ("MoriVox-avx2.dll", "MORI_VOX_AVX2"),
    ] {
        let file = root.join(".tools/mori-vox").join(name);
        println!("cargo:rerun-if-changed={}", file.display());
        let bytes = fs::read(&file).unwrap_or_default();
        let hash = ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|v| format!("{v:02X}"))
            .collect::<String>();
        println!("cargo:rustc-env={key}={}:{}", bytes.len(), hash);
    }
    let catalog = root.join("release-versions.json");
    let icon = root.join("assets/brand/mori-icon.ico");
    println!("cargo:rerun-if-changed={}", catalog.display());
    println!("cargo:rerun-if-changed={}", icon.display());
    let versions: serde_json::Value = serde_json::from_slice(&fs::read(catalog).unwrap()).unwrap();
    let win = &versions["windows"];
    let v = win["versionName"].as_str().unwrap();
    let n = win["buildNumber"].as_u64().unwrap();
    let version = format!("{v}.{n}");
    println!("cargo:rustc-env=MORI_VERSION_NAME={v}");
    println!("cargo:rustc-env=MORI_BUILD_NUMBER={n}");
    let parts = version
        .split('.')
        .map(|s| s.parse::<u16>().expect("version component"))
        .collect::<Vec<_>>();
    assert_eq!(parts.len(), 4);
    let digits = version.replace('.', ",");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    pack::artwork(&root, &out);
    let target = out.join("Mori.res");
    let source = out.join("Mori.rc");
    fs::write(
        &source,
        format!(
            r#"#pragma code_page(65001)
1 ICON "{}"
1 VERSIONINFO
FILEVERSION {digits}
PRODUCTVERSION {digits}
FILEFLAGSMASK 0x3fL
FILEOS 0x40004L
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Mori\0"
      VALUE "FileVersion", "{version}\0"
      VALUE "InternalName", "Mori\0"
      VALUE "OriginalFilename", "Mori.exe\0"
      VALUE "ProductName", "Mori\0"
      VALUE "ProductVersion", "{version}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
            icon.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    let sdk = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
        .join("Windows Kits/10/bin");
    let rc = fs::read_dir(sdk)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path().join("x64/rc.exe"))
        .filter(|f| f.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into());
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&target)
        .arg(&source)
        .status()
        .expect("Windows SDK rc.exe");
    assert!(status.success(), "Mori resource compilation failed");
    println!("cargo:rustc-link-arg-bin=mori={}", target.display());
}
