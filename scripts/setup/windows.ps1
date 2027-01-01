function Initialize-MoriWindows($Root,$Packages,[switch]$Offline) {
    $dll=Join-Path $Root '.tools/onnxruntime/1.23.2/win-x64/onnxruntime.dll'
    Assert-MoriToolPath $Root $dll
    $onnx=$Packages.onnx
    if(!(Test-Path $dll -PathType Leaf) -or (Get-FileHash $dll).Hash -ne $onnx.dll){
        $archive=Join-Path $Root '.tools/downloads/microsoft.ml.onnxruntime.1.23.2.nupkg'
        Get-MoriDownload $Root $archive $onnx.url $onnx.sha256 -Offline:$Offline
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dll))
        $zip=[IO.Compression.ZipFile]::OpenRead($archive)
        $temp="$dll.$([guid]::NewGuid().ToString('N')).tmp"
        try {
            $entry=$zip.GetEntry('runtimes/win-x64/native/onnxruntime.dll')
            if(!$entry){throw 'Missing Win64 ONNX library.'}
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$temp)
            if((Get-FileHash $temp).Hash -ne $onnx.dll){throw 'Invalid ONNX DLL.'}
            [IO.File]::Move($temp,$dll,$true)
        }finally{
            $zip.Dispose()
            if([IO.File]::Exists($temp)){[IO.File]::Delete($temp)}
        }
    }
    & "$Root/scripts/prepare-file-search-engine.ps1" -VerifyOnly:$Offline | Out-Null
    & "$Root/scripts/prepare-ocr-models.ps1" -VerifyOnly:$Offline | Out-Null
    & "$Root/scripts/setup-vox.ps1" -Offline:$Offline | Out-Host
    . "$Root/scripts/native-package.ps1"
    $files=Get-MoriRuntimeFiles $Root
    Write-Host "Verified $($files.Count) Windows runtime files."
}
