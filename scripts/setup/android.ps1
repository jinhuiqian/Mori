function Initialize-MoriAndroid {
    param([string]$Root,$Packages,[string]$AndroidSdk,[switch]$Offline)
    $tools=Join-Path $Root '.tools'
    $env:GRADLE_USER_HOME="$tools/gradle-cache"
    $env:ANDROID_USER_HOME="$tools/gradle-cache/android"
    Assert-MoriToolPath $Root $env:ANDROID_USER_HOME
    if((Test-Path "$tools/jdk-21/.mori-archive-sha256") -or !(Get-MoriJavaHome -Optional)){
        Expand-MoriDistribution $Root $Packages.jdk "$tools/jdk-21" 'bin/javac.exe' -Offline:$Offline
    }
    $env:JAVA_HOME=Get-MoriJavaHome
    $env:PATH="$env:JAVA_HOME/bin;$env:PATH"
    Expand-MoriDistribution $Root $Packages.gradle "$tools/gradle-8.14.3" 'bin/gradle.bat' -Offline:$Offline
    if($AndroidSdk){
        $sdk=[IO.Path]::GetFullPath((Resolve-Path -LiteralPath $AndroidSdk).Path)
        if(!(Test-MoriAndroidSdk $sdk)){throw "Incomplete SDK at $sdk. Expected platforms;android-36, build-tools;35.0.0 and ndk;28.2.13676358."}
        $config="$tools/android-sdk.path"
        Assert-MoriToolPath $Root $config
        [IO.File]::WriteAllText($config,$sdk)
    }else{
        $sdk=Get-MoriAndroidSdk -Optional
    }
    if(!$sdk){
        if($Offline){throw 'No complete Android SDK. Supply -AndroidSdk or run setup online.'}
        # Never install into the user's Android Studio SDK or accept licenses on their behalf.
        $sdk="$tools/android-sdk"
        Assert-MoriToolPath $Root $sdk
        $cli="$tools/android-command-line/cmdline-tools/latest"
        Expand-MoriDistribution $Root $Packages.androidTools $cli 'bin/sdkmanager.bat'
        $env:ANDROID_HOME=$env:ANDROID_SDK_ROOT=$sdk
        Write-Host "Android SDK Manager will prompt for any required license agreements."
        & "$cli/bin/sdkmanager.bat" "--sdk_root=$sdk" 'platforms;android-36' 'build-tools;35.0.0' 'ndk;28.2.13676358'
        if($LASTEXITCODE -or !(Test-MoriAndroidSdk $sdk)){
            throw 'SDK installation incomplete. Review SDK Manager output or provide a prepared -AndroidSdk directory.'
        }
    }
    $env:ANDROID_HOME=$env:ANDROID_SDK_ROOT=$sdk
    $options=@('--no-daemon','--max-workers=3','-Dorg.gradle.vfs.watch=false',
        '-Dorg.gradle.internal.http.socketTimeout=180000','-Pandroid.builder.sdkDownload=false',
        '-Pkotlin.compiler.execution.strategy=in-process','-PmoriNativeCandidate=true')
    if($Offline){$options+='--offline'}
    & "$tools/gradle-8.14.3/bin/gradle.bat" -p "$Root/apps/android" -I "$Root/scripts/setup/gradle.init.gradle" @options :app:prepareMoriOffline
    if($LASTEXITCODE){throw 'Gradle dependency preparation failed. Fix the reported issue and rerun setup.'}
}
