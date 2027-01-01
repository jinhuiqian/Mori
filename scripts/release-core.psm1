Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-ReleasePath([string]$Root, [string]$Path) {
    $base = [IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    $full = [IO.Path]::GetFullPath($Path)
    if (!$full.StartsWith($base + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw "Outside release root: $full" }
    # Check every ancestor, including non-existent destinations behind a junction.
    $cursor = $full
    while ($cursor.Length -ge $base.Length) {
        if ((Test-Path -LiteralPath $cursor) -and ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Linked release path: $cursor" }
        $cursor = Split-Path $cursor -Parent
    }
    if (Test-Path -LiteralPath $full -PathType Container) {
        foreach ($child in Get-ChildItem -LiteralPath $full -Force) {
            Assert-ReleasePath $base $child.FullName
        }
    }
}

function Get-ReleaseRelativePath([string]$Base, [string]$Path) {
    $baseFull = [IO.Path]::GetFullPath($Base).TrimEnd('\', '/')
    $pathFull = [IO.Path]::GetFullPath($Path)
    if ($pathFull.StartsWith($baseFull + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        return $pathFull.Substring($baseFull.Length + 1)
    }
    if ($pathFull.Equals($baseFull, [StringComparison]::OrdinalIgnoreCase)) { return '.' }
    $baseUri = [Uri]($baseFull + '\')
    $pathUri = [Uri]$pathFull
    return [Uri]::UnescapeDataString($baseUri.MakeRelativeUri($pathUri).ToString()).Replace('/', '\')
}

function Move-ReleaseFile([string]$Source, [string]$Destination) {
    if ($PSVersionTable.PSVersion.Major -ge 7) {
        [IO.File]::Move($Source, $Destination, $true)
        return
    }
    if (Test-Path -LiteralPath $Destination -PathType Leaf) {
        [IO.File]::Replace($Source, $Destination, [NullString]::Value, $true)
    } else {
        [IO.File]::Move($Source, $Destination)
    }
}

function Get-ReleaseSha256Hex([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($Bytes)).Replace('-', '') }
    finally { $sha.Dispose() }
}

function Get-ReleaseFileSha256([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $sha.Dispose() }
}

function ConvertTo-ReleaseHashtable($Value) {
    if ($null -eq $Value) { return $null }
    if ($Value -is [System.Collections.IDictionary]) {
        $map = [ordered]@{}
        foreach ($key in $Value.Keys) { $map[$key] = ConvertTo-ReleaseHashtable $Value[$key] }
        return $map
    }
    if ($Value -is [pscustomobject]) {
        $map = [ordered]@{}
        foreach ($prop in $Value.PSObject.Properties) { $map[$prop.Name] = ConvertTo-ReleaseHashtable $prop.Value }
        return $map
    }
    if ($Value -is [System.Collections.IEnumerable] -and -not ($Value -is [string])) {
        $items = [System.Collections.ArrayList]::new()
        foreach ($entry in $Value) { $null = $items.Add((ConvertTo-ReleaseHashtable $entry)) }
        return ,$items.ToArray()
    }
    return $Value
}

function Read-ReleaseJson([string]$Path) {
    $raw = Get-Content -LiteralPath $Path -Raw
    if ($PSVersionTable.PSVersion.Major -ge 7) {
        return ($raw | ConvertFrom-Json -AsHashtable)
    }
    return (ConvertTo-ReleaseHashtable ($raw | ConvertFrom-Json))
}

function Write-ReleaseJson([string]$Path, $Value) {
    $temp = $Path + '.tmp'
    [IO.File]::WriteAllText($temp, ($Value | ConvertTo-Json -Depth 15), [Text.UTF8Encoding]::new($false))
    Move-ReleaseFile $temp $Path
}

function Enter-ReleaseLock([string]$Root) {
    $path = Join-Path $Root '.tools/release.lock'
    Assert-ReleasePath $Root $path
    New-Item -ItemType Directory -Force (Split-Path $path -Parent) | Out-Null
    try { return [IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'None') }
    catch { throw 'Another release or restore is running; try again after it finishes.' }
}

function Get-ReleaseManifest([string]$Path) {
    $result = [ordered]@{}
    if (!(Test-Path -LiteralPath $Path)) { return $result }
    if (Test-Path -LiteralPath $Path -PathType Leaf) {
        $result['.'] = Get-ReleaseFileSha256 $Path
    } else {
        foreach ($file in Get-ChildItem -LiteralPath $Path -File -Recurse -Force | Sort-Object FullName) {
            $result[(Get-ReleaseRelativePath $Path $file.FullName)] = Get-ReleaseFileSha256 $file.FullName
        }
    }
    return $result
}

function Assert-ReleaseManifest([string]$Path, $Expected) {
    if (!(Test-Path -LiteralPath $Path)) { throw "Manifest path missing: $Path" }
    $actual = Get-ReleaseManifest $Path
    if ($actual.Count -ne $Expected.Count) { throw "File count mismatch: $Path" }
    foreach ($key in $Expected.Keys) {
        if (!$actual.Contains($key) -or $actual[$key] -ne $Expected[$key]) { throw "File hash mismatch: $Path / $key" }
    }
}

function Get-ReleaseSourceManifest([string]$Root) {
    $files = [ordered]@{}
    function Visit([string]$Directory) {
        foreach ($item in Get-ChildItem -LiteralPath $Directory -Force | Sort-Object Name) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Linked source: $($item.FullName)" }
            if ($item.PSIsContainer) {
                if ($item.Name -notin @('build','bin','obj','target','.gradle','.kotlin','.cxx') -and !$item.Name.StartsWith('.build-')) { Visit $item.FullName }
            } elseif ($item.Extension -ne '.md' -and $item.Name -notin @('local.properties')) {
                $files[(Get-ReleaseRelativePath $Root $item.FullName)] = Get-ReleaseFileSha256 $item.FullName
            }
        }
    }
    foreach ($name in @('apps','scripts','tests')) {
        $source = Join-Path $Root $name
        Visit $source
    }
    # The native executable entry point is source, unlike generated bin folders.
    foreach ($relative in @('apps/rust/mori-windows/src/bin','assets/native','assets/brand','assets/notices')) {
        $tree=Join-Path $Root $relative
        if(Test-Path -LiteralPath $tree -PathType Container){Assert-ReleasePath $Root $tree; Visit $tree}
    }
    $files['release-versions.json'] = Get-ReleaseFileSha256 (Join-Path $Root 'release-versions.json')
    foreach ($name in @('LICENSE','THIRD_PARTY_NOTICES.txt')) {
        $file=Join-Path $Root $name
        if(Test-Path -LiteralPath $file -PathType Leaf){ $files[$name]=Get-ReleaseFileSha256 $file }
    }
    return $files
}

function Get-ReleaseSourceHash([string]$Root, $Files = $null) {
    if ($null -eq $Files) { $Files = Get-ReleaseSourceManifest $Root }
    $lines = foreach ($path in $Files.Keys) { $path + ':' + $Files[$path] }
    return Get-ReleaseSha256Hex ([Text.Encoding]::UTF8.GetBytes(($lines -join "`n")))
}

function Assert-ReleaseGate($Gate, [string]$SourceHash, [bool]$Android) {
    if (!$Gate.passed -or $Gate.sourceHash -ne $SourceHash -or !$Gate.coreSpecialists -or ($Android -and !$Gate.androidUnitTests)) { throw 'Regression gate does not cover these sources and targets.' }
}

function Copy-ReleaseSlot([string]$Source, [string]$Destination) {
    New-Item -ItemType Directory -Force (Split-Path $Destination -Parent) | Out-Null
    Copy-Item -LiteralPath $Source -Destination $Destination -Recurse -Force
}

# Only package-owned files may change. Old installations sometimes also
# contain a profile, downloads or a model tree next to the executable.
function Test-ReleaseWindowsTarget([string]$Root,[string]$Path){
    return [IO.Path]::GetFullPath($Path).TrimEnd('\') -eq [IO.Path]::GetFullPath((Join-Path $Root 'artifacts/windows'))
}

function Get-ReleaseProgramPath([string]$Root,[string]$Directory,[string]$Name) {
    if($Name -notmatch '^(?:Mori(?:-Setup)?\.exe|(?:onnxruntime|msvcp140(?:_1)?|vcruntime140(?:_1)?)\.dll|(?:assets|FileSearch|Ocr|Translation|licenses)\\.+)$' -or
        $Name -match '[:/]|(?:^|\\)\.{1,2}(?:\\|$)|[. ](?:\\|$)|(?:^|\\)MoriData(?:\\|$)|\.(gguf|partial|db|sqlite|bin)$'){
        throw "Unexpected program manifest entry: $Name"
    }
    $path=Join-Path $Directory $Name
    Assert-ReleasePath $Root $path
    if(Test-Path -LiteralPath $path -PathType Container){throw "A directory occupies a program file: $Name"}
    return $path
}

function Assert-ReleaseProgramFiles($Root,$Directory,$Old,$New,[switch]$Recovering) {
    foreach($name in @($Old.Keys)+@($New.Keys) | Sort-Object -Unique){
        $path=Get-ReleaseProgramPath $Root $Directory $name
        if(!(Test-Path -LiteralPath $path)){
            if(!$Recovering -and $Old.Contains($name)){throw "Installed program file missing: $name"}
            continue
        }
        $actual=Get-ReleaseFileSha256 $path
        if($Old.Contains($name) -and $actual -eq $Old[$name]){continue}
        if($Recovering -and $New.Contains($name) -and $actual -eq $New[$name]){continue}
        throw "Unrecognized or changed file at the update destination: $name"
    }
}

function Sync-ReleaseProgramFiles($Root,$Source,$Target,$Old,$New) {
    # A crash may leave a mix of old/new files. Refuse to overwrite anything
    # else. Never recurse into user directories, including during rollback.
    Assert-ReleaseProgramFiles $Root $Target $Old $New -Recovering
    foreach($name in $New.Keys){
        $from=Get-ReleaseProgramPath $Root $Source $name
        $to=Get-ReleaseProgramPath $Root $Target $name
        $null=[IO.Directory]::CreateDirectory((Split-Path $to -Parent))
        $temp=$to+'.'+[guid]::NewGuid().ToString('N')+'.incoming'
        try{
            [IO.File]::Copy($from,$temp,$false)
            if((Get-ReleaseFileSha256 $temp) -ne $New[$name]){throw "Incomplete update file: $name"}
            Move-ReleaseFile $temp $to
        } finally { if([IO.File]::Exists($temp)){[IO.File]::Delete($temp)} }
    }
    foreach($name in $Old.Keys){
        if(!$New.Contains($name)){
            $path=Get-ReleaseProgramPath $Root $Target $name
            if([IO.File]::Exists($path)){
                if((Get-ReleaseFileSha256 $path) -ne $Old[$name]){throw "Obsolete file changed: $name"}
                [IO.File]::Delete($path)
            }
        }
    }
    foreach($name in $New.Keys){
        if((Get-ReleaseFileSha256 (Get-ReleaseProgramPath $Root $Target $name)) -ne $New[$name]){
            throw "Installed program file did not verify: $name"
        }
    }
}

# Used by both failure recovery and explicit restore.
function Restore-ReleaseTransaction([string]$Root, [string]$Record, [scriptblock]$Stop = {}, [scriptblock]$Start = {}) {
    Assert-ReleasePath $Root $Record
    $journal = Read-ReleaseJson $Record
    if ($journal.state -notin @('publishing','committed','rollback-failed')) { throw 'Release record is not restorable.' }
    # Validate all backups before touching any installed file.
    foreach ($slot in $journal.slots) {
        foreach ($path in @($slot.target, $slot.backup)) { Assert-ReleasePath $Root $path }
        if ($slot.existed) { Assert-ReleaseManifest $slot.backup $slot.previous }
    }
    foreach($slot in $journal.slots){
        if((Test-ReleaseWindowsTarget $Root $slot.target)){
            if(!$slot.candidate.Contains('Mori.exe')){throw 'Incomplete Windows recovery manifest.'}
            Assert-ReleaseProgramFiles $Root $slot.target $slot.candidate $slot.previous -Recovering
        }
    }
    & $Stop
    foreach ($slot in $journal.slots) {
        if((Test-ReleaseWindowsTarget $Root $slot.target)){
            Sync-ReleaseProgramFiles $Root $slot.backup $slot.target $slot.candidate $slot.previous
            continue
        }
        if (Test-Path -LiteralPath $slot.target) { Remove-Item -LiteralPath $slot.target -Recurse -Force }
        if ($slot.existed) { Copy-ReleaseSlot $slot.backup $slot.target; Assert-ReleaseManifest $slot.target $slot.previous }
    }
    & $Start
    $journal.state = 'rolled-back'
    Write-ReleaseJson $Record $journal
}

function Invoke-ReleaseTransaction {
    param([string]$Root, [string]$Directory, [array]$Slots,
        [scriptblock]$Validate = {}, [scriptblock]$Stop = {}, [scriptblock]$Start = {},
        [scriptblock]$Health = {}, [scriptblock]$Checkpoint = {})
    Assert-ReleasePath $Root $Directory
    if (Test-Path -LiteralPath $Directory) { throw 'Release transaction already exists.' }
    & $Validate
    $journal = @{state='preparing';at=(Get-Date).ToString('o');slots=@()}
    foreach ($slot in $Slots) {
        foreach ($path in @($slot.source, $slot.target)) { Assert-ReleasePath $Root $path }
        if (!(Test-Path -LiteralPath $slot.source)) { throw "Candidate missing: $($slot.source)" }
        Assert-ReleaseManifest $slot.source $slot.manifest
    }
    New-Item -ItemType Directory $Directory | Out-Null
    $record = Join-Path $Directory 'transaction.json'
    foreach ($slot in $Slots) {
        $backup = Join-Path $Directory ('backup/' + $journal.slots.Count)
        $exists = Test-Path -LiteralPath $slot.target
        if((Test-ReleaseWindowsTarget $Root $slot.target)){
            if(!$slot.manifest.Contains('Mori.exe')){throw 'Not a Windows program candidate.'}
            $previous=[ordered]@{}
            $metadata=Join-Path $Root 'artifacts/windows-release.json'
            if(Test-Path -LiteralPath $metadata){
                $previous=(Read-ReleaseJson $metadata).hashes
                if(!$previous -or !$previous.Contains('Mori.exe')){throw 'Invalid previous Windows release manifest.'}
            }
            Assert-ReleaseProgramFiles $Root $slot.target $previous $slot.manifest
            if($exists){
                $null=[IO.Directory]::CreateDirectory($backup)
                foreach($name in $previous.Keys){
                    Copy-ReleaseSlot (Get-ReleaseProgramPath $Root $slot.target $name) (Get-ReleaseProgramPath $Root $backup $name)
                }
                Assert-ReleaseManifest $backup $previous
            }
        }else{
            $previous = Get-ReleaseManifest $slot.target
            if ($exists) { Copy-ReleaseSlot $slot.target $backup; Assert-ReleaseManifest $backup $previous }
        }
        $journal.slots += @{target=$slot.target;backup=$backup;existed=$exists;previous=$previous;candidate=$slot.manifest}
    }
    Write-ReleaseJson $record $journal
    & $Checkpoint 'backed-up'
    # Recheck after backup copying; an edited candidate cannot slip into publication.
    & $Validate
    foreach ($slot in $Slots) { Assert-ReleaseManifest $slot.source $slot.manifest }
    $journal.state = 'publishing'
    Write-ReleaseJson $record $journal
    try { & $Stop } catch {
        # No slot was written. A second stop/restore attempt would create
        # a spurious rollback failure and block the next release.
        $journal.state='stop-failed'
        Write-ReleaseJson $record $journal
        throw
    }
    try {
        for ($i=0; $i -lt $Slots.Count; $i++) {
            $slot = $Slots[$i]
            if((Test-ReleaseWindowsTarget $Root $slot.target)){
                Sync-ReleaseProgramFiles $Root $slot.source $slot.target $journal.slots[$i].previous $slot.manifest
                & $Checkpoint "installed-$i"
                continue
            }
            if (Test-Path -LiteralPath $slot.source -PathType Leaf) {
                $incoming = $slot.target + '.incoming'
                Assert-ReleasePath $Root $incoming
                Copy-Item -LiteralPath $slot.source -Destination $incoming -Force
                Move-ReleaseFile $incoming $slot.target
            } else {
                if (Test-Path -LiteralPath $slot.target) { Remove-Item -LiteralPath $slot.target -Recurse -Force }
                Copy-ReleaseSlot $slot.source $slot.target
            }
            Assert-ReleaseManifest $slot.target $slot.manifest
            & $Checkpoint "installed-$i"
        }
        & $Start
        & $Health
        & $Checkpoint 'healthy'
        $journal.state = 'committed'
        Write-ReleaseJson $record $journal
    } catch {
        $failure = $_
        try { Restore-ReleaseTransaction $Root $record $Stop $Start }
        catch {
            $journal.state = 'rollback-failed'
            Write-ReleaseJson $record $journal
            throw "Publication failed: $failure; rollback needs attention: $_; record: $record"
        }
        throw "Publication failed; previous release restored: $failure"
    }
    return $record
}

function Read-RollbackBatch([string]$Root, [IO.DirectoryInfo]$Directory, [string[]]$WindowsTargets, [string[]]$AndroidTargets) {
    if ($Directory.Name -notmatch '^\d{8}-\d{6}-\d{3}-[a-f0-9]{8}$') { return }
    $backup = Join-Path $Directory.FullName 'backup'
    if (!(Test-Path -LiteralPath $backup -PathType Container)) { return }
    $record = Join-Path $Directory.FullName 'transaction.json'
    Assert-ReleasePath $Root $record
    if ((Get-Item -LiteralPath $backup -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked backup directory.' }
    $journal = Read-ReleaseJson $record
    if ($journal.state -notin @('committed','rolled-back')) { return }

    $known = $WindowsTargets + $AndroidTargets
    $slots = @{}
    $names = @()
    foreach ($slot in $journal.slots) {
        $target = [IO.Path]::GetFullPath($slot.target)
        if ($target -notin $known -or $slots.ContainsKey($target)) { throw 'Unexpected release target.' }
        $expected = Join-Path $backup ([string]$slots.Count)
        if ([IO.Path]::GetFullPath($slot.backup) -ne $expected) { throw 'Backup path does not match its slot.' }
        $slots[$target] = $slot
        if ($slot.existed) {
            $item = Get-Item -LiteralPath $expected -Force
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked backup slot.' }
            if ($item.PSIsContainer -ne ($target -eq $WindowsTargets[0])) { throw 'Unexpected backup slot type.' }
            $names += $item.Name
        }
    }
    $windows = @($WindowsTargets | Where-Object { $slots.ContainsKey($_) }).Count
    $android = @($AndroidTargets | Where-Object { $slots.ContainsKey($_) }).Count
    if ($windows -eq 1 -or $android -eq 1 -or !$names.Count) { throw 'Incomplete backup batch.' }
    $actual = @(Get-ChildItem -LiteralPath $backup -Force | ForEach-Object Name)
    if ($actual.Count -ne $names.Count -or @($actual | Where-Object { $_ -notin $names }).Count) {
        throw 'Unrecorded backup contents.'
    }
    [pscustomobject]@{
        id=$Directory.Name; state=$journal.state; backup=$backup; slots=$slots
        windows=$windows -eq 2; android=$android -eq 2
    }
}

# Called while the publisher still owns the release lock, after writing its final report.
function Remove-ReleaseExpiredBackups([string]$Root, [string]$ReleaseId) {
    if ($ReleaseId -notmatch '^\d{8}-\d{6}-\d{3}-[a-f0-9]{8}$') { throw 'Invalid release ID for backup retention.' }
    $reportPath = Join-Path $Root "artifacts/qa/releases/$ReleaseId/release.json"
    Assert-ReleasePath $Root $reportPath
    $report = Read-ReleaseJson $reportPath
    if ($report.releaseId -ne $ReleaseId -or $report.target -notin @('windows','all') -or
        $report.published -ne $true -or $report.runtimeChecked -ne $true) { return }

    $base = Join-Path $Root '.tools/release-transactions'
    $record = Join-Path $base "$ReleaseId/transaction.json"
    Assert-ReleasePath $Root $record
    $latest = Read-ReleaseJson $record
    if ($latest.state -ne 'committed') { throw 'Verified release transaction is not committed.' }
    $windowsTargets = @('windows','windows-release.json' | ForEach-Object { Join-Path $Root "artifacts/$_" })
    $androidTargets = @('Mori.apk','release.json' | ForEach-Object { Join-Path $Root "artifacts/$_" })
    if (@($windowsTargets | Where-Object { $_ -notin $latest.slots.target }).Count) { throw 'Verified transaction has no Windows installation.' }
    Assert-ReleasePath $Root $windowsTargets[1]
    $installed = Read-ReleaseJson $windowsTargets[1]
    if ($installed.releaseId -ne $ReleaseId) { throw 'Installed Windows release differs from the verified release.' }

    $batches = @(foreach ($directory in (Get-ChildItem -LiteralPath $base -Directory -Force | Sort-Object Name -Descending)) {
        try { Read-RollbackBatch $Root $directory $windowsTargets $androidTargets }
        catch { Write-Warning "Retaining backup $($directory.Name): $($_.Exception.Message)" }
    })
    $windows = @($batches | Where-Object { $_.windows -and $_.state -eq 'committed' })
    $androidBatches = @($batches | Where-Object android)
    $android = @($androidBatches | Where-Object state -eq 'committed')
    # A combined release rolls back both platforms together.
    $keep = @($ReleaseId) + @($windows | Select-Object -First 2 -ExpandProperty id) +
        @($android | Select-Object -First 2 -ExpandProperty id)
    if ($androidBatches.Count) {
        $publishedAndroid = $null
        if ((Test-Path -LiteralPath $androidTargets[0] -PathType Leaf) -and (Test-Path -LiteralPath $androidTargets[1] -PathType Leaf)) {
            foreach ($path in $androidTargets) { Assert-ReleasePath $Root $path }
            $apk = (Get-ReleaseManifest $androidTargets[0])['.']
            $metadata = (Get-ReleaseManifest $androidTargets[1])['.']
            $publishedAndroid = $android | Where-Object {
                $_.slots[$androidTargets[0]].candidate['.'] -eq $apk -and
                $_.slots[$androidTargets[1]].candidate['.'] -eq $metadata
            } | Select-Object -First 1
        }
        if ($publishedAndroid) { $keep += $publishedAndroid.id }
        else {
            $keep += @($androidBatches | Select-Object -ExpandProperty id)
            Write-Warning 'Retaining Android backups because the published package has no matching transaction.'
        }
    }
    $removed = 0
    foreach ($batch in $batches) {
        if ($batch.id -in $keep -or $batch.id -ge $ReleaseId) { continue }
        try {
            $expected = [IO.Path]::GetFullPath((Join-Path $base "$($batch.id)/backup"))
            $resolved = (Resolve-Path -LiteralPath $batch.backup).Path
            if ($resolved -ne $expected) { throw 'Backup directory differs from the recorded location.' }
            Assert-ReleasePath $Root $resolved
            foreach ($slot in $batch.slots.Values) {
                if ($slot.existed) { Assert-ReleaseManifest $slot.backup $slot.previous }
            }
            Remove-Item -LiteralPath $resolved -Recurse -Force
            $removed++
        } catch { Write-Warning "Retaining backup $($batch.id): $($_.Exception.Message)" }
    }
    if ($removed) { Write-Output "Removed $removed expired release backup batch(es)." }
}

Export-ModuleMember -Function *-Release*
