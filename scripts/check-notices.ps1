# Compare the reviewed inputs and notices without network access or a compiler.
[CmdletBinding()]
param([switch]$RecordReview)
$ErrorActionPreference = 'Stop'
$root=Split-Path $PSScriptRoot -Parent
$record=Join-Path $root 'assets/notices/review.json'
$inputs=@(
    'LICENSE','THIRD_PARTY_NOTICES.txt','assets/brand/exports.json','assets/brand/provenance.json','docs/versions.svg',
    'scripts/build-brand.py','scripts/build-glyphs.py','scripts/setup/runtime.rs','scripts/setup/runtime.ps1',
    'scripts/signing.ps1','scripts/sign-candidate.ps1','scripts/distribution.ps1','scripts/verify-package.ps1','scripts/build-android.ps1',
    'scripts/android-vault.ps1','scripts/android-key.ps1','scripts/release-line.ps1','scripts/record-distribution.ps1',
    'scripts/build-native.ps1','scripts/package-integrity.ps1','scripts/stage-ci.ps1',
    'scripts/check-notices.ps1','scripts/check-release.ps1','scripts/setup.ps1','scripts/build-rust-windows.ps1',
    'apps/android/build.gradle.kts','apps/android/app/build.gradle.kts','apps/android/settings.gradle.kts',
    'scripts/setup-vox.ps1','scripts/update-notices.py','scripts/runtime-notices.gradle','scripts/native-package.ps1',
    'scripts/setup/tools.json','scripts/setup/gradle.init.gradle',
    'scripts/prepare-file-search-engine.ps1','scripts/prepare-ocr-models.ps1','scripts/prepare-vox-model.py',
    'apps/rust/mori-windows/native/vox/CMakeLists.txt','apps/rust/mori-windows/native/vox/memory.patch',
    'assets/native/Ocr/models.json','assets/native/Ocr/NOTICE.txt','assets/native/fonts/provenance.json',
    'assets/native/fonts/NotoSansSC-LICENSE.txt','assets/native/FileSearch/License.txt'
)
foreach($crate in Get-ChildItem "$root/apps/rust" -Directory -Filter 'mori-*'){
    $manifest="apps/rust/$($crate.Name)/Cargo.toml"
    if(!((Get-Content -LiteralPath "$root/$manifest") -match '^license\s*=\s*"GPL-3\.0-only"\s*$')){
        throw "Review application license: $manifest"
    }
    $inputs += $manifest,"apps/rust/$($crate.Name)/Cargo.lock"
}
foreach($directory in @('assets/notices/android','assets/notices/windows','assets/notices/shared',
    'assets/native/Translation/Licenses','assets/native/Translation/VoxNexus',
    'assets/native/Ocr/Licenses','assets/native/licenses','apps/android/app/src/main/assets/licenses')){
    foreach($file in Get-ChildItem -LiteralPath "$root/$directory" -File){
        $inputs += "$directory/$($file.Name)"
    }
}
# Review the distributed artwork too. A new file in these source directories
# must be reviewed even when it is not referenced by the previous manifest.
$visualRoots=@('assets/brand','assets/native/launcher','assets/native/fonts',
    'apps/rust/mori-windows/assets','apps/android/app/src/main/res',
    'apps/android/app/src/androidTest/assets','tests/fixtures','docs/showcase')
foreach($dir in $visualRoots){
    foreach($asset in Get-ChildItem -LiteralPath "$root/$dir" -Recurse -File){
        $name=$asset.FullName.Substring($root.Length+1).Replace('\','/')
        if($name -match '\.(png|webp|svg|ico|jpe?g|gif|bmp|avif|ttf|otf|woff2?|mp4|webm|bin)$' -or
            $name -match '/(drawable[^/]*|mipmap[^/]*)/[^/]+\.xml$' -or
            $name -match '^(assets/brand|apps/rust/mori-windows/assets)/.*\.(xml|json|txt)$'){
            $inputs += $name
        }
    }
}
$brand=Get-Content "$root/assets/brand/exports.json" -Raw -Encoding utf8 | ConvertFrom-Json
if(!$brand.files.Count -or ($brand.files | Sort-Object -Unique).Count -ne $brand.files.Count){
    throw 'Missing or duplicate Mori brand exports.'
}
foreach($name in $brand.files){
    if($name -cnotin $inputs){throw "Missing or unaudited brand export: $name"}
}
$origins=Get-Content "$root/assets/brand/provenance.json" -Raw -Encoding utf8 | ConvertFrom-Json
foreach($key in $origins.distribution.scope){
    $source=$origins.inputRecords.$key
    if(!$source -or $source -cnotin $inputs){throw "Untracked artwork source record: $key"}
}
$sha=[Security.Cryptography.SHA256]::Create()
$actual=[ordered]@{}
try {
    foreach($name in $inputs | Sort-Object -Unique){
        $path=Join-Path $root $name
        if((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint){ throw "Linked file: $name" }
        if($name -match '\.(png|webp|ico|jpe?g|gif|bmp|avif|ttf|otf|woff2?|mp4|webm|bin)$'){
            $actual[$name]=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
            continue
        }
        # Git checks out LF text, but some editors save PowerShell files with CRLF.
        $content=[IO.File]::ReadAllText($path).Replace("`r`n","`n")
        if($name -eq 'docs/versions.svg'){
            # The version tool changes these labels. Keep every other byte under review.
            $versions=Get-Content "$root/release-versions.json" -Raw | ConvertFrom-Json
            foreach($platform in 'windows','android'){
                $label=[regex]('(<text\b[^>]*\bid="'+$platform+'"[^>]*>)([0-9.]+)(</text>)')
                $matchesInBadge=$label.Matches($content)
                if($matchesInBadge.Count -ne 1 -or $matchesInBadge[0].Groups[2].Value -cne $versions.$platform.versionName){
                    throw "Version badge differs from release-versions.json: $platform"
                }
                $content=$label.Replace($content,'${1}VERSION${3}')
            }
        }
        $bytes=[Text.Encoding]::UTF8.GetBytes($content)
        $actual[$name]=[BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','')
    }
} finally { $sha.Dispose() }
if ($actual['LICENSE'] -ne '3972DC9744F6499F0F9B2DBF76696F2AE7AD8AF9B23DDE66D6AF86C9DFB36986'){
    throw 'The GPL v3 text changed. Review LICENSE before proceeding.'
}
foreach($pair in @(
    @('assets/brand/devices.png','apps/android/app/src/main/res/drawable/mori_devices.png'),
    @('apps/android/app/src/androidTest/assets/coast.png','apps/android/app/src/androidTest/assets/grid-photo.png'),
    @('apps/android/app/src/androidTest/assets/grid-video.mp4','tests/fixtures/mirror-grid.mp4')
)){
    if(!$actual[$pair[0]] -or $actual[$pair[0]] -cne $actual[$pair[1]]){
        throw "Artwork copies diverged. Review both origins: $($pair[0]) / $($pair[1])"
    }
}
if($RecordReview){
    [IO.File]::WriteAllText($record,($actual | ConvertTo-Json).Replace("`r`n","`n")+"`n",[Text.UTF8Encoding]::new($false))
    return
}
$expected=Get-Content -LiteralPath $record -Raw -Encoding UTF8 | ConvertFrom-Json
$review=@(foreach($name in (@($actual.Keys)+@($expected.PSObject.Properties.Name) | Sort-Object -Unique)){
    if(!$actual.Contains($name) -or $expected.$name -ne $actual[$name]){ $name }
})
if($review.Count){throw "Review dependencies and notices per docs/development.md: $($review -join ', ')"}
