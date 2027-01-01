# The standalone candidates and the eventual signed release use the same
# resource contract. Only named public assets may enter a package.
. "$PSScriptRoot/setup/runtime.ps1"
. "$PSScriptRoot/package-integrity.ps1"

function Get-MoriVisualCppRoot {
    $finder=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
    $vs=& $finder -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.CMake.Project -property installationPath
    if(!$vs){throw 'Visual Studio x64 build tools required.'}
    return Join-Path $vs 'VC'
}

function New-MoriCandidateDirectory {
    param([string]$Root)
    $path=Join-Path $Root ('artifacts/native/'+(Get-Date -Format 'yyyyMMdd-HHmmss')+'-'+[Guid]::NewGuid().ToString('N').Substring(0,6))
    foreach($parent in @("$Root/artifacts","$Root/artifacts/native")){
        if((Test-Path -LiteralPath $parent) -and ((Get-Item -LiteralPath $parent -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)){
            throw "Refusing redirected output: $parent"
        }
    }
    (New-Item -ItemType Directory -Path $path -ErrorAction Stop).FullName
}

function New-MoriWindowsPackage {
    param([string]$Root,[string]$Directory,$Version)
    $stage=Join-Path $Directory 'windows'
    $exe=Join-Path $Root '.tools/mori-rust/windows-target/x86_64-pc-windows-msvc/release/mori.exe'
    if(!(Test-Path -LiteralPath $stage)){
        New-Item -ItemType Directory -Path $stage -ErrorAction Stop | Out-Null
        Copy-Item -LiteralPath $exe -Destination "$stage/Mori.exe" -ErrorAction Stop
    }elseif(((Get-Item -LiteralPath $stage).Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath "$stage/Mori.exe" -ErrorAction Stop).Hash -ne (Get-FileHash -LiteralPath $exe).Hash){throw 'Candidate directory already in use.'}
    $vc=Get-MoriVcContract
    Copy-MoriRuntimeFiles -Root $Root -Destination $stage
    $deps=Test-MoriNativeWindows -Root $Root -Directory $stage -Version $Version
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $name="Mori-$($Version.versionName)-$($Version.buildNumber)-windows-x64.zip"
    $output=Join-Path $Directory $name
    [IO.Compression.ZipFile]::CreateFromDirectory($stage,$output,[IO.Compression.CompressionLevel]::Fastest,$false)
    Import-Module "$PSScriptRoot/release-core.psm1" -Scope Local
    Assert-MoriZipContents $output (Get-ReleaseManifest $stage)
    $metadata=[ordered]@{platform='windows';version=$Version;file=$name;bytes=(Get-Item -LiteralPath $output).Length;sha256=(Get-FileHash -LiteralPath $output).Hash;imports=$deps;prerequisites=@{vcRuntimeX64=$vc.minimum.ToString();systemDlls=$vc.names;firstRun='Mori.exe'}}
    $metadata | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$Directory/windows.json" -Encoding UTF8
    Write-Output "Verified Windows x64 package: $output"
}

function Invoke-MoriAndroidBuild {
    param([string]$Root,$Version)
    $original=@{}
    foreach($key in @('JAVA_HOME','ANDROID_HOME','ANDROID_SDK_ROOT','GRADLE_USER_HOME','ANDROID_USER_HOME')){$original[$key]=[Environment]::GetEnvironmentVariable($key,'Process')}
    try{
        $env:JAVA_HOME=Get-MoriJavaHome
        $env:ANDROID_HOME=Get-MoriAndroidSdk
        $env:ANDROID_SDK_ROOT=$env:ANDROID_HOME
        $env:GRADLE_USER_HOME="$Root/.tools/gradle-cache"
        $env:ANDROID_USER_HOME="$Root/.tools/gradle-cache/android"
        & "$Root/.tools/gradle-8.14.3/bin/gradle.bat" -p "$Root/apps/android" -I "$Root/scripts/setup/gradle.init.gradle" --offline --no-daemon --max-workers=2 '-Pandroid.builder.sdkDownload=false' '-Dorg.gradle.vfs.watch=false' '-Pkotlin.compiler.execution.strategy=in-process' '-PmoriNativeCandidate=true' :app:verifyMoriRuntime :app:assembleRelease
        if($LASTEXITCODE -ne 0){throw 'Native Android release build failed.'}
    }finally{
        foreach($key in $original.Keys){[Environment]::SetEnvironmentVariable($key,$original[$key],'Process')}
    }
}

function New-MoriAndroidPackage {
    param([string]$Root,[string]$Directory,$Version)
    $name="Mori-$($Version.versionName)-$($Version.versionCode)-android-unsigned.apk"
    $output=Join-Path $Directory $name
    $src=Join-Path $Root 'apps/android/app/build/native-candidate/outputs/apk/release/app-release-unsigned.apk'
    Copy-Item -LiteralPath $src -Destination $output -ErrorAction Stop
    $abis=Test-MoriNativeApk -Root $Root -Apk $output -Version $Version
    $metadata=[ordered]@{platform='android';version=$Version;file=$name;bytes=(Get-Item -LiteralPath $output).Length;sha256=(Get-FileHash -LiteralPath $output).Hash;architectures=$abis;signed=$false}
    $metadata | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath "$Directory/android.json" -Encoding UTF8
    Write-Output "Verified Android package (unsigned): $output"
}
function Get-MoriRuntimeFiles {
    param([string]$Root)
    $assets=Join-Path $Root 'assets/native'
    $runtime=Join-Path $HOME '.nuget/packages/microsoft.ml.onnxruntime/1.23.2/runtimes/win-x64/native/onnxruntime.dll'
    $cached=Join-Path $Root '.tools/onnxruntime/1.23.2/win-x64/onnxruntime.dll'
    if(Test-Path -LiteralPath $cached -PathType Leaf){$runtime=$cached}
    $spec=Get-Content -LiteralPath "$assets/Ocr/models.json" -Encoding utf8 -Raw | ConvertFrom-Json
    if($spec.version -ne 'ppocr6-small-medium-1' -or $spec.models.Count -ne 2){throw 'Unsupported OCR asset manifest.'}
    $files=[ordered]@{}
    function Add-MoriRuntimeFile([string]$key,[string]$source,[string]$sha=''){
        $file=Get-Item -LiteralPath $source -ErrorAction Stop
        if($file.PSIsContainer -or !$file.Length -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw "Invalid asset: $key"}
        $hash=(Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
        if($sha -and $hash -ne $sha){throw "Checksum mismatch: $key"}
        $files[$key]=@{source=$file.FullName;sha256=$hash}
    }
    Add-MoriRuntimeFile 'onnxruntime.dll' $runtime 'DEC964AB1EE36CC9B0AE247D13B376627992FC57DEC0454354017AB8FD84F1EA'
    # Both UI surfaces open this exact combined notice. Do not package a
    # stale cached copy even when the three standalone legal files are valid.
    Add-MoriRuntimeFile 'Translation/Licenses/VoxNexus-Model.txt' "$Root/.tools/mori-vox/VoxNexus-Model.txt" '7FEC062FC92332A3B8B1CBD22E233DDB510EB2C0C4E6EAA91BD784740DDDE43B'
    # Keep the original files beside the human-readable in-app notices, even
    # when the downloader streams the weights without retaining the ZIP.
    Add-MoriRuntimeFile 'Translation/Licenses/VoxNexus/LICENSE' "$assets/Translation/VoxNexus/LICENSE" 'E7DFDDCE21A6631B28DB9F4641E9E57ADDA3EC77D8F7FAD17DC2D7B0B4A36370'
    Add-MoriRuntimeFile 'Translation/Licenses/VoxNexus/GEMMA_TERMS' "$assets/Translation/VoxNexus/GEMMA_TERMS" '8F14717AD1CB6E783CAE8DC238640E5E15315CA0CBCCBA58DD96CC8DA5B117A8'
    Add-MoriRuntimeFile 'Translation/Licenses/VoxNexus/NOTICE' "$assets/Translation/VoxNexus/NOTICE" '5D65145C1310E96FC41DE454F509C698D6B7562F7DAE5C7FF3FFA0F6CF553D8A'
    foreach($dll in @('MoriVox.dll','MoriVox-avx2.dll')){
        Add-MoriRuntimeFile "Translation/$dll" "$Root/.tools/mori-vox/$dll"
    }
    foreach($font in (Get-Content -LiteralPath "$assets/fonts/provenance.json" -Encoding utf8 -Raw|ConvertFrom-Json).files){
        if($font.file -notmatch '^NotoSansSC-((400|500|600)\.ttf|LICENSE\.txt)$'){throw 'Unexpected Windows font'}
        Add-MoriRuntimeFile "assets/fonts/$($font.file)" "$assets/fonts/$($font.file)" $font.sha256
    }
    foreach($weight in @(400,500,600)){if(!$files.Contains("assets/fonts/NotoSansSC-$weight.ttf")){throw "Font missing: $weight"}}
    if(!$files.Contains('assets/fonts/NotoSansSC-LICENSE.txt')){throw 'Missing font license.'}
    Add-MoriRuntimeFile 'assets/licenses/MaterialIcons.txt' "$assets/licenses/MaterialIcons.txt"
    foreach($model in $spec.models){
        if($model.name -notin @('detector.onnx','recognizer.onnx')){throw 'Unexpected OCR model'}
        Add-MoriRuntimeFile "Ocr/Models/$($spec.version)/$($model.name)" "$Root/.tools/ocr-models/$($spec.version)/$($model.name)" $model.sha256
    }
    Add-MoriRuntimeFile 'Ocr/characters.json' "$assets/Ocr/characters.json" 'E6948B0B16C8D2C1255403B884FB9B3ECC3E5DEA0DDAFDFEBE7276EF41520A08'
    Add-MoriRuntimeFile 'Ocr/NOTICE.txt' "$assets/Ocr/NOTICE.txt"
    foreach($name in @('ONNX-Runtime-LICENSE.txt','ONNX-Runtime-ThirdPartyNotices.txt','PaddleOCR-LICENSE.txt')){
        Add-MoriRuntimeFile "Ocr/Licenses/$name" "$assets/Ocr/Licenses/$name"
    }
    foreach($name in @('NOTICE.txt','ECDICT-MIT.txt','cc-by-sa-4.0.txt','VoxNexus-Engine-MIT.txt')){
        Add-MoriRuntimeFile "Translation/Licenses/$name" "$assets/Translation/Licenses/$name"
    }
    foreach($entry in (Get-MoriNotices $Root 'windows').GetEnumerator()){
        Add-MoriRuntimeFile "licenses/$($entry.Key)" $entry.Value
    }
    Add-MoriRuntimeFile 'Translation/Dictionaries/en-zh.dict' "$assets/Translation/Dictionaries/en-zh.dict" '7662E78B4E1F3541DBDB038846BCE7A2D2FE6DCE3AFBDA0E009A91BB582B4F3E'
    Add-MoriRuntimeFile 'Translation/Dictionaries/zh-en.dict' "$assets/Translation/Dictionaries/zh-en.dict" '38FA0E267AF140B08AB9ECE3708D27BD48E4AB076A3F9E2C67819D390A7DCD0B'
    $search="$Root/.tools/file-search-engine/1.4.1.1032"
    Add-MoriRuntimeFile 'FileSearch/Everything.exe' "$search/Everything.exe" 'F191F756996A14A11E5445FA7103D302EFD510CF2FBF920E6C0C8ED51D512E36'
    Add-MoriRuntimeFile 'FileSearch/Everything.lng' "$search/Everything.lng" '84E0AE09A9E268424CE85A85135C704C534FF60F92E150413B9DF05A88979BE7'
    Add-MoriRuntimeFile 'FileSearch/License.txt' "$assets/FileSearch/License.txt" 'B9CD569C402800898505FABC5A283F72C3BCA4902CE54796CF72AEB06B6CC5D2'
    return $files
}

function Copy-MoriRuntimeFiles {
    param([string]$Root,[string]$Destination)
    $files=Get-MoriRuntimeFiles $Root
    foreach($key in $files.Keys){
        $target=Join-Path $Destination $key
        $parent=Split-Path $target -Parent
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
        if((Test-Path -LiteralPath $target) -and (Get-FileHash -LiteralPath $target).Hash -eq $files[$key].sha256){continue}
        Copy-Item -LiteralPath $files[$key].source -Destination $target -Force
        if((Get-FileHash -LiteralPath $target).Hash -ne $files[$key].sha256){throw "Incomplete asset copy: $key"}
    }
}

function Test-MoriNativeWindows {
    param([string]$Root,[string]$Directory,$Version)
    $app=Get-Item -LiteralPath "$Directory/Mori.exe" -ErrorAction Stop
    if ($app.VersionInfo.FileVersion -ne "$($Version.versionName).$($Version.buildNumber)") {throw 'Mori.exe version mismatch.'}
    $files=Get-MoriRuntimeFiles $Root
    $all=@(Get-ChildItem -LiteralPath $Directory -Recurse -File -Force)
    if($all.Name -match '^(?:msvcp|msvcr|vcruntime|concrt|vcomp|mfc|vccorlib)\d.*\.dll$|^vc[_-]?redist.*\.exe$'){
        throw 'Visual C++ runtime files must not be included in the Windows package.'
    }
    if($all.Count -ne $files.Count+1){throw 'Unexpected files in the native Windows package.'}
    foreach($key in $files.Keys){
        if((Get-FileHash -LiteralPath (Join-Path $Directory $key) -Algorithm SHA256 -ErrorAction Stop).Hash -ne $files[$key].sha256) {throw "Asset mismatch: $key"}
    }
    $contract=Get-MoriVcContract
    $dump=Get-Item -LiteralPath (Join-Path (Split-Path $contract.linker -Parent) 'dumpbin.exe')
    if(!$dump){throw 'Missing Windows PE import tool.'}
    $imports=@{}
    foreach($image in $all | Where-Object {$_.Extension -in @('.dll','.exe')}){
        $output=& $dump.FullName /nologo /dependents $image.FullName
        if($LASTEXITCODE -ne 0){throw "Invalid PE image: $($image.Name)"}
        $dlls=@($output |ForEach-Object {$_.Trim()}|Where-Object {$_ -match '^[\w.+-]+\.dll$'}|Sort-Object -Unique)
        if(!$dlls.Count){throw "No imports found: $($image.Name)"}
        foreach($dll in $dlls){
            if($dll -match '^(flutter|dart|coreclr|clr\.|mscoree|hostfxr|hostpolicy|Mori\.)'){throw "Unexpected import: $dll"}
            if($image.Name -eq 'Mori.exe' -and $dll -match '^(onnxruntime|MoriVox.*)\.dll$'){
                throw "Mori must start before optional engines load: $dll"
            }
            if($dll -match '^(msvcp|msvcr|vcruntime|concrt|vcomp|mfc|vccorlib)\d'){
                Assert-MoriExternalVc $image.Name $dll $contract
                continue
            }
            if($dll -notmatch '^(api|ext)-ms-' -and !$files.Contains($dll) -and !(Test-Path -LiteralPath "$env:SystemRoot/System32/$dll")){throw "Unresolved Windows dependency: $dll"}
        }
        $imports[$image.Name]=$dlls
    }
    return $imports
}

function Get-MoriNotices([string]$Root, [ValidateSet('windows','android')]$Platform) {
    $files=[ordered]@{
        'LICENSE'="$Root/LICENSE"
        'Artwork.txt'="$Root/assets/notices/shared/Artwork.txt"
        'THIRD_PARTY_NOTICES.txt'="$Root/THIRD_PARTY_NOTICES.txt"
        'Rust-stdlib.html'="$Root/assets/notices/shared/Rust-stdlib.html"
        'Rust.txt'="$Root/assets/notices/$Platform/Rust.txt"
    }
    if($Platform -eq 'windows'){
        $files['llamafile.txt']="$Root/assets/notices/windows/llamafile.txt"
        $files['jsonhpp.txt']="$Root/assets/notices/windows/jsonhpp.txt"
    }else{
        $files['Android.txt']="$Root/assets/notices/android/Android.txt"
        $files['libyuv.txt']="$Root/assets/notices/android/libyuv.txt"
        $files['Apache-2.0.txt']="$Root/assets/native/Translation/Licenses/apache-2.0.txt"
        foreach($name in @('Geist-OFL.txt','MaterialIcons-NOTICE.txt','MaterialIcons.txt')){
            $files[$name]="$Root/apps/android/app/src/main/assets/licenses/$name"
        }
    }
    return $files
}

function Assert-MoriApkNotices($Root, $Zip) {
    foreach($item in (Get-MoriNotices $Root 'android').GetEnumerator()){
        $path="assets/licenses/$($item.Key)"
        $entry=$Zip.GetEntry($path)
        if(!$entry -or !$entry.Length){throw "Missing APK notice: $path"}
        $stream=$entry.Open()
        try { $actual=(Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash }
        finally { $stream.Dispose() }
        if($actual -ne (Get-FileHash -LiteralPath $item.Value).Hash){throw "APK notice mismatch: $path"}
    }
}

function Test-MoriNativeApk {
    param([string]$Root,[string]$Apk,$Version)
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $sdk=Join-Path (Get-MoriAndroidSdk) 'build-tools/35.0.0'
    & "$sdk/zipalign.exe" -c -P 16 4 $Apk
    if($LASTEXITCODE -ne 0){throw 'Native APK alignment failed.'}
    $info=(& "$sdk/aapt.exe" dump badging $Apk) -join [Environment]::NewLine
    if($LASTEXITCODE -ne 0 -or $info -notmatch "package: name='dev\.mori' versionCode='(\d+)' versionName='([^']+)'" -or
       $Matches[1] -ne "$($Version.versionCode)" -or $Matches[2] -ne $Version.versionName -or
       $info -notmatch "launchable-activity: name='dev\.mori\.MainActivity'"){throw 'Invalid native launcher or Android version.'}
    $manifest=(& "$sdk/aapt.exe" dump xmltree $Apk AndroidManifest.xml) -join [Environment]::NewLine
    if($LASTEXITCODE -or $manifest -match 'android:(debuggable|testOnly)\([^)]*\)=\(type 0x12\)0xffffffff' -or
       $manifest -notmatch 'android:allowBackup\([^)]*\)=\(type 0x12\)0x0\b' -or
       $manifest -notmatch 'android:usesCleartextTraffic\([^)]*\)=\(type 0x12\)0x0\b' -or
       $manifest -notmatch 'android:dataExtractionRules\([^)]*\)=@0x[0-9a-f]+'){
        throw 'Unexpected Android release privacy settings.'
    }
    $zip=[IO.Compression.ZipFile]::OpenRead($Apk)
    try{
        $names=$zip.Entries.FullName
        if($names -match '(?i)(flutter|\.dart$|/libapp\.so$|/libcoreclr\.so$|^assets/(pairing|devices)\.)'){throw 'Unexpected runtime or pairing assets in APK.'}
        if($names -notcontains 'assets/command-icons.png'){throw 'Missing command artwork.'}
        Assert-MoriApkNotices $Root $zip
        $abis=@($names|Where-Object {$_ -match '^lib/[^/]+/[^/]+\.so$'}|ForEach-Object {($_ -split '/')[1]}|Sort-Object -Unique)
        if(($abis -join ',') -ne 'arm64-v8a,armeabi-v7a,x86_64'){throw "Unexpected native ABI list: $abis"}
        foreach($abi in $abis){
            $lib=$zip.GetEntry("lib/$abi/libmori_android.so")
            if(!$lib -or $lib.Length -lt 16384){throw "Missing Rust library for $abi"}
        }
        $dexCount=0
        foreach($dex in $zip.Entries|Where-Object {$_.FullName -match '^classes\d*\.dex$'}){
            $dexCount++
            $stream=$dex.Open()
            $reader=[IO.StreamReader]::new($stream,[Text.Encoding]::ASCII)
            try{
                $tail=''
                $buffer=New-Object char[] 65536
                while(($count=$reader.Read($buffer,0,$buffer.Length)) -gt 0){
                    $chunk=$tail+[string]::new($buffer,0,$count)
                    if($chunk.Contains('Lio/flutter/') -or $chunk.Contains('Ldev/mori/Flutter')){throw 'Old host is present in Android bytecode.'}
                    $tail=$chunk.Substring([Math]::Max(0,$chunk.Length-64))
                }
            }finally{$reader.Dispose()}
        }
        if(!$dexCount){throw 'Missing Android bytecode.'}
    } finally {$zip.Dispose()}
    if((Get-Item -LiteralPath $Apk).Length -gt 100MB){throw 'APK exceeds the phone updater limit.'}
    return $abis
}
