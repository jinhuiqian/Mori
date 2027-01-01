# Invoked by the full release gate only. No UI toolkit, C# harness, phone or
# personal profile is required for these isolated tests.
function Get-MoriWindowsTestHost([string]$Root) {
    $manifest=Join-Path $Root 'apps/rust/mori-windows/Cargo.toml'
    $result=& cargo test --locked --offline --manifest-path $manifest --lib --no-run --message-format=json-render-diagnostics
    if($LASTEXITCODE -ne 0){throw 'Rust Windows test host build failed.'}
    $targets=@(foreach($line in $result){
        $record=$line | ConvertFrom-Json
        if($record.reason -eq 'compiler-artifact' -and $record.executable -and $record.target.name -eq 'mori_windows'){
            [IO.Path]::GetFullPath($record.executable)
        }
    })
    if($targets.Count -ne 1 -or !(Test-Path -LiteralPath $targets[0] -PathType Leaf)){throw 'Rust Windows test host missing.'}
    return $targets[0]
}

function Invoke-MoriNativeRegression {
    param([string]$Root,[string]$OutputDirectory,[switch]$Android,[switch]$GpuSoak)
    $prior=@{}
    foreach($key in @('PATH','CARGO_HOME','CARGO_TARGET_DIR','JAVA_HOME','ANDROID_HOME','ANDROID_SDK_ROOT','GRADLE_USER_HOME','ANDROID_USER_HOME','MORI_TEST_JVM_LOOPBACK','MORI_RUST_TEST_HOST')){
        $prior[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
    }
    try{
        $tools=Join-Path $Root '.tools/mori-rust'
        if(Test-Path -LiteralPath "$tools/toolchain/bin/cargo.exe"){
            $env:PATH="$tools/toolchain/bin;$env:PATH"
            $env:CARGO_HOME="$tools/cargo"
        }
        $crates=[ordered]@{
            'mori-workspace'='workspace-check'
            'mori-sync'='sync-target'
            'mori-core'='core-next-target'
            'mori-island'='island-target'
            'mori-windows'='windows-target'
        }
        if($Android){$crates['mori-android']='android-target'}
        foreach($crate in $crates.Keys){
            $env:CARGO_TARGET_DIR=Join-Path $tools $crates[$crate]
            $log=Join-Path $OutputDirectory "$crate.log"
            $manifest=Join-Path $Root "apps/rust/$crate/Cargo.toml"
            & cargo test --locked --offline --lib --manifest-path $manifest -- --test-threads=1 --color never > $log
            if($LASTEXITCODE -ne 0 -or !(Select-String -LiteralPath $log -Pattern 'test result: ok\. [1-9]\d* passed;' -Quiet)){throw "$crate tests failed or no tests ran. See $log"}
        }
        $env:CARGO_TARGET_DIR=Join-Path $tools 'windows-target'
        $hostPath=Get-MoriWindowsTestHost $Root
        $suite=Get-Content -LiteralPath "$OutputDirectory/mori-windows.log" -Raw
        foreach($case in @('isolated_native_window_and_profile','standalone_island_frames_share_hit_zones','shortcut_dispatches_to_native_launcher_and_retires_old_views','hidden_native_window_presents_only_current_generation','keyboard_pointer_and_capture_grants_expire_independently','file_transfer_resumes_without_overwriting_originals','android_frames_over_loopback_tls','paired_notifications_and_private_receipts_are_scoped','selected_styles_survive_editing_and_match_export_pixels')){
            if(!$suite.Contains("::$case ... ok")){throw "Missing native regression evidence: $case"}
        }
        Copy-MoriRuntimeFiles -Root $Root -Destination "$env:CARGO_TARGET_DIR/debug"
        & $hostPath --ignored pinned_ocr_fixture > "$OutputDirectory/ocr.log"
        if($LASTEXITCODE -ne 0 -or !(Select-String -LiteralPath "$OutputDirectory/ocr.log" -SimpleMatch 'pinned_ocr_fixture ... ok' -Quiet)){throw 'Native OCR verification failed.'}
        if($GpuSoak){
            foreach($iteration in 1..20){
                & $hostPath hidden_native_window_presents_only_current_generation decode_existing_grid_through_windows_h264 --test-threads=1 >> "$OutputDirectory/gpu-soak.log"
                if($LASTEXITCODE -ne 0){throw "Native media stress check failed in iteration $iteration"}
            }
        }
        if($Android){
            $env:JAVA_HOME=Get-MoriJavaHome
            $env:ANDROID_HOME=Get-MoriAndroidSdk
            $env:ANDROID_SDK_ROOT=$env:ANDROID_HOME
            $env:GRADLE_USER_HOME="$Root/.tools/gradle-cache"
            $env:ANDROID_USER_HOME="$Root/.tools/gradle-cache/android"
            $env:MORI_TEST_JVM_LOOPBACK='1'
            $env:MORI_RUST_TEST_HOST=$hostPath
            & "$Root/.tools/gradle-8.14.3/bin/gradle.bat" -p "$Root/apps/android" --offline --no-daemon --max-workers=2 '-Pandroid.builder.sdkDownload=false' '-Pkotlin.compiler.execution.strategy=in-process' :app:testDebugUnitTest --rerun > "$OutputDirectory/android-unit.log"
            if($LASTEXITCODE -ne 0){throw 'Android native JVM checks failed.'}
            $report=Join-Path $Root 'apps/android/app/build/test-results/testDebugUnitTest/TEST-dev.mori.InteropTest.xml'
            $interop=([xml](Get-Content -LiteralPath $report -Raw -Encoding UTF8)).testsuite
            if($interop.tests -lt 1 -or $interop.skipped -ne '0' -or $interop.failures -ne '0' -or $interop.errors -ne '0'){throw 'Native JVM interoperability was not verified.'}
        }
    }finally{
        foreach($key in $prior.Keys){[Environment]::SetEnvironmentVariable($key,$prior[$key],'Process')}
    }
}
