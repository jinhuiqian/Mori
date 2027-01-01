# Only the installed bundle is stopped; QA tools and other checkouts are untouched.
function Stop-InstalledRelease([string]$Root) {
    $native=[IO.Path]::GetFullPath((Join-Path $Root 'artifacts/windows/Mori.exe'))
    if(Test-Path -LiteralPath $native -PathType Leaf){
        $live=@(Get-Process -Name Mori -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $native})
        if(!$live.Count){return}
        if(!('MoriReleaseWindow' -as [type])){
            Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class MoriReleaseWindow {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string name, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint message, UIntPtr w, IntPtr l);
    public static void Request(uint target) {
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowEx(IntPtr.Zero, h, "Mori.Native.Workspace", null)) != IntPtr.Zero) {
            uint owner;
            GetWindowThreadProcessId(h, out owner);
            if (owner == target) { PostMessageW(h, 0x8732, (UIntPtr)target, IntPtr.Zero); return; }
        }
    }
}
"@
        }
        $requests=@()
        try {
            foreach($process in $live){
                if($process.HasExited){continue}
                $signal=[Threading.EventWaitHandle]::new($false,'ManualReset',"Local\Mori.Native.Update.$($process.Id)")
                $requests+=$signal
                [void]$signal.Set()
                [MoriReleaseWindow]::Request($process.Id)
            }
            foreach($process in $live){
                if(!$process.HasExited -and !$process.WaitForExit(8000)){
                    throw 'Mori is still running. Finish active work and exit via the tray, then retry. No forced termination.'
                }
            }
        }finally{
            foreach($signal in $requests){[void]$signal.Reset();$signal.Dispose()}
        }
    }
}

function Start-InstalledRelease([string]$Root,[switch]$FirstInstall) {
    $native=Join-Path $Root 'artifacts/windows/Mori.exe'
    if(Test-Path -LiteralPath $native -PathType Leaf){
        # Ordinary upgrades and rollback must not switch an active profile.
        if($FirstInstall -and !(Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'Mori.Native'))){
            $migration=Start-Process -FilePath $native -ArgumentList '--prepare-data' -WindowStyle Hidden -PassThru -Wait
            if($migration.ExitCode -ne 0){throw 'Native profile import was not committed. Original files were retained.'}
        }
        Start-Process -FilePath $native -ArgumentList '--background' -WindowStyle Hidden
        return
    }
}

function Test-InstalledRelease([string]$Root) {
    $native=[IO.Path]::GetFullPath((Join-Path $Root 'artifacts/windows/Mori.exe'))
    if(Test-Path -LiteralPath $native -PathType Leaf){
        $deadline=[DateTime]::UtcNow.AddSeconds(20)
        do {
            $ready=@(foreach($process in Get-Process -Name Mori -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $native}){
                try{
                    $signal=[Threading.EventWaitHandle]::OpenExisting("Local\Mori.Native.Ready.$($process.Id)")
                    try{if($signal.WaitOne(0) -and !$process.HasExited){$process.Id}}finally{$signal.Dispose()}
                }catch [Threading.WaitHandleCannotBeOpenedException]{}
            })
            if($ready.Count -eq 1){return}
            Start-Sleep -Milliseconds 250
        }while([DateTime]::UtcNow -lt $deadline)
        throw 'Native workspace did not report a loaded profile.'
    }
    throw 'Installed Mori.exe is missing.'
}
