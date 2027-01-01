# Check the index, including files forcibly added despite .gitignore.
# This is a path and build-input check, not a substitute for secret scanning.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$top = git -C $root rev-parse --show-toplevel
if ($LASTEXITCODE -or [IO.Path]::GetFullPath($top) -ne [IO.Path]::GetFullPath($root)) {
    throw 'Run this check in the native repository.'
}
$paths = @(git -C $root -c core.quotepath=false ls-files --cached)
if ($LASTEXITCODE -or !$paths.Count) { throw 'Cannot read Git index.' }
$forbidden = @(
    '(^|/)(\.tools|artifacts|MoriData|Mori\.Native|target|build|obj|\.gradle|\.kotlin|\.cxx|\.idea|\.claude|\.codex|\.impeccable)/',
    '(^|/)(\.mori-upgrade|no_backup|shared_prefs|clipboard-history|island-backgrounds)/',
    '(^|/)(island-background\.bin(\..*\.tmp)?|[0-9a-f]{32}\.(frames|light))$',
    '(^|/)(clipboard-history\.bin|clipboard-pins\.bin|work-environments\.bin|drop-shelf\.json|todo/([^/]+/)?state\.bin[^/]*|Favorites/favorites\.json|(transfers|screenshots)/index\.bin)$',
    '^(apps/(windows|flutter_[^/]+)|packages|prototypes|apps/android/app/src/flutter[^/]*)/',
    '(^|/)(Mori\.Native\.Imported-[^/]+/|companion\.bin$|adbkey(\.pub)?$|local\.defaults\.properties$|[^/]*signing\.properties$)',
    '\.(der|bks|mobileprovision|dpapi|pkcs12|(?:db|sqlite\d*)-(?:wal|shm))$',
    '(^|/)(local\.properties|keystore\.properties|key\.properties|google-services\.json|\.env(?!\.example$)(\..*)?|.*-pair\.txt|pairing\.json|identity\.bin|devices\.bin|pairing\.bin)$',
    '\.(cs|csproj|dart|sln|pdb|apk|aab|exe|dll|so|lib|gguf|onnx|keystore|pem|jks|key|pfx|p12|db|sqlite[0-9]*|zip|dmp|log|hprof)$'
)
$unexpected = @($paths -match ($forbidden -join '|'))
if ($unexpected.Count -and $env:GITHUB_ACTIONS -eq 'true') {
    throw "Found $($unexpected.Count) excluded paths. Run scripts/check-source.ps1 locally for names."
}
if ($unexpected) { throw "Review excluded files before committing:`n$($unexpected -join [Environment]::NewLine)" }
$required = @(
    'LICENSE','THIRD_PARTY_NOTICES.txt','assets/notices/review.json','docs/development.md',
    'scripts/setup/runtime.rs','scripts/setup/runtime.ps1','assets/notices/shared/Artwork.txt',
    'scripts/signing.ps1','scripts/sign-candidate.ps1','scripts/distribution.ps1',
    'release-line.json','scripts/android-vault.ps1','scripts/android-key.ps1','scripts/release-line.ps1','scripts/record-distribution.ps1',
    'scripts/build-brand.py','scripts/build-glyphs.py','assets/brand/exports.json','assets/brand/provenance.json',
    'scripts/setup.ps1','scripts/setup/tools.json','scripts/setup/download.ps1','scripts/setup/gradle.init.gradle',
    'scripts/setup/rust.ps1','scripts/setup/windows.ps1','scripts/setup/android.ps1',
    'assets/notices/windows/Rust.txt','assets/notices/android/Rust.txt','assets/notices/android/Android.txt',
    'assets/notices/shared/Rust-stdlib.html','assets/notices/windows/llamafile.txt',
    'assets/notices/windows/jsonhpp.txt','assets/notices/android/libyuv.txt',
    'release-versions.json','scripts/build-native.ps1','scripts/setup-vox.ps1',
    '.github/workflows/native.yml','scripts/ci-plan.ps1','scripts/stage-ci.ps1','scripts/bump-version.ps1',
    'scripts/package-integrity.ps1','scripts/verify-package.ps1','tests/ReleasePipeline/candidates.ps1',
    'apps/rust/mori-windows/build.rs','apps/rust/mori-windows/src/bin/mori.rs',
    'apps/rust/mori-windows/src/workspace/desktop/window/island/source/cover.rs',
    'apps/rust/mori-windows/src/workspace/desktop/settings/wallpaper/view.rs',
    'apps/rust/mori-windows/src/workspace/desktop/settings/wallpaper/brightness.rs',
    'apps/rust/mori-windows/native/vox/bridge.cpp','apps/rust/mori-windows/native/vox/memory.patch',
    'apps/rust/mori-windows/assets/symbols.bin','apps/android/app/src/main/AndroidManifest.xml',
    'apps/android/app/build.gradle.kts','assets/brand/mori-icon.ico','assets/native/Ocr/models.json',
    'assets/native/FileSearch/License.txt','assets/native/Translation/VoxNexus/LICENSE',
    'tests/fixtures/mirror-grid.mp4'
    'scripts/check-privacy.py','apps/android/app/src/main/res/xml/mori_data_extraction_rules.xml'
    'scripts/check-docs.py','scripts/prepare-launch.ps1','docs/showcase/standalone.cjs',
    'docs/showcase/download-windows.svg','docs/showcase/download-android.svg'
)
foreach ($crate in 'windows','android','island','core','sync','workspace') {
    foreach ($file in 'Cargo.toml','Cargo.lock','src/lib.rs') {
        $required += "apps/rust/mori-$crate/$file"
    }
}
$missing = @($required | Where-Object { $_ -cnotin $paths })
if ($missing) { throw "Missing native inputs: $($missing -join ', ')" }
& "$PSScriptRoot/check-notices.ps1"
# A new media directory must not bypass the reviewed artwork roots.
$reviewed=(Get-Content "$root/assets/notices/review.json" -Raw | ConvertFrom-Json).PSObject.Properties.Name
$media=@($paths -match '\.(png|webp|svgz?|ico|jpe?g|gif|bmp|avif|tiff?|heic|ttf|otf|woff2?|mp4|webm|mov|m4[av]|mp3|wav|flac|ogg|opus|aac|bin)$')
$unknown=@($media | Where-Object { $_ -cnotin $reviewed })
if($unknown.Count){throw "Found $($unknown.Count) unreviewed media file(s). Check the asset paths and docs/development.md."}
Write-Output "Native source index verified ($($paths.Count) files)."
