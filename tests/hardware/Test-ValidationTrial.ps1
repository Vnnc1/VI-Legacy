# Exercise the process supervisor without opening D3D12 or a game.
#requires -Version 7.2
$ErrorActionPreference = 'Stop'
$temp = (New-Item -Type Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid()))).FullName
try {
    foreach ($dir in 'inputs','seed','cache') { $null = New-Item -Type Directory -Path (Join-Path $temp $dir) }
    $source = Join-Path $temp 'inputs/probe.cs'
    $binary = Join-Path $temp 'inputs/probe.exe'
    @'
using System;
using System.Threading;
class Probe {
    static void Main(string[] args) {
        if (args.Length == 1 && args[0] == "sleep") { Thread.Sleep(15000); return; }
        Console.Error.WriteLine("D3D12: synthetic warning id=5 severity=2");
        switch (Environment.GetEnvironmentVariable("VICTORY_TRIAL_PROBE")) {
            case "removed":
                Console.Error.WriteLine("host GPU device removed");
                Console.Error.Flush();
                Thread.Sleep(15000);
                Environment.Exit(1);
                return;
            case "error":
                Console.Error.Write("D3D12: synthetic error id=7 ");
                Console.Error.Flush();
                Thread.Sleep(800);
                Console.Error.WriteLine("severity=1");
                Console.Error.Flush();
                Thread.Sleep(15000);
                return;
        }
    }
}
'@ | Set-Content -LiteralPath $source
    & (Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe') /nologo /target:exe "/out:$binary" $source
    if ($LASTEXITCODE) { throw 'Could not compile the synthetic test process.' }
    . (Join-Path $PSScriptRoot 'RadeonTrial.ps1')
    $peerName = 'scene-' + [guid]::NewGuid().ToString('n')
    $peerBinary = Join-Path $temp "inputs/$peerName.exe"
    Copy-Item -LiteralPath $binary -Destination $peerBinary
    $peer = Start-Process -FilePath $peerBinary -ArgumentList sleep -WindowStyle Hidden -PassThru
    try {
        if ((Test-OtherSceneRuntime $peer.Id $peerName) -or !(Test-OtherSceneRuntime $PID $peerName) -or $peer.HasExited) {
            throw 'The physical guard must detect a second runtime and leave it running.'
        }
    } finally {
        if (!$peer.HasExited) { $peer.Kill(); $peer.WaitForExit() }
        $peer.Dispose()
    }
    $probeOutput = Join-Path $temp 'unguarded-replay'
    try {
        & (Join-Path $PSScriptRoot 'Invoke-SceneTrial.ps1') -Runtime $binary -Game $source -Cache "$temp/cache" -Seed "$temp/seed" -OutputDirectory $probeOutput -CardBindingReplay @(65536)
        throw 'A physical binding replay was accepted without its guard.'
    } catch {
        if ($_.Exception.Message -notlike 'A card binding replay requires the physical guard*') { throw }
    }
    if (Test-Path -LiteralPath $probeOutput) { throw 'Unguarded replay created a trial.' }
    foreach ($mode in 'warning','error','removed') {
        $result = Join-Path $temp $mode
        $problem = $null
        try {
            & (Join-Path $PSScriptRoot 'Invoke-SceneTrial.ps1') -Runtime $binary -Game $source -Cache "$temp/cache" -Seed "$temp/seed" -OutputDirectory $result -Minutes 1 -StopOnD3DError -MinAvailableMiB 1 -MinCommitMiB 1 -Options @{VICTORY_D3D12_DEBUG='1'; VICTORY_TRIAL_PROBE=$mode}
        } catch { $problem = $_.Exception.Message }
        $run = Get-Content -Raw -LiteralPath "$result/exit.json" | ConvertFrom-Json
        if (!$run.Started -or $run.MemoryStop -or !(Import-Csv "$result/host-memory.csv")) { throw 'Missing guarded trial data.' }
        if ($run.TimedOut) { throw 'Fixture reached its time limit.' }
        switch ($mode) {
            'warning' { if ($problem -or $run.ExitCode -ne 0) { throw 'Warning prevented a normal exit.' } }
            'error' { if ($problem -notlike 'D3D12 validation stopped*' -or $run.ExitCode -eq 0 -or $run.ValidationError -notmatch 'id=7 severity=1') { throw 'Validation error failed to stop the test.' } }
            'removed' { if ($problem -notlike 'Host GPU failure*' -or !$run.DeviceLost) { throw 'Device loss failed to reach the supervisor.' } }
        }
    }
    . (Join-Path $PSScriptRoot 'SceneMemory.ps1')
    if (Stop-SceneOnMemoryPressure @(4097,4097) 4096 4096) { throw 'Healthy sample rejected.' }
    foreach ($sample in @(@(4096,9000),@(9000,4000))) {
        $info = [Diagnostics.ProcessStartInfo]::new($binary, 'sleep')
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $child = [Diagnostics.Process]::Start($info)
        try {
            [Victory.Hardware.SceneMemory]::LimitResidentMiB($child.Handle, 256)
            $why = Stop-SceneOnMemoryPressure $sample 4096 4096 $child
            if (!$why -or !$child.WaitForExit(2000) -or $child.ExitCode -eq 0) { throw 'Low-memory sample failed to terminate the fixture.' }
        } finally {
            if (!$child.HasExited) { $child.Kill($true); $child.WaitForExit() }
            $child.Dispose()
        }
    }
    $blocked = Join-Path $temp 'blocked'
    try {
        & (Join-Path $PSScriptRoot 'Invoke-SceneTrial.ps1') -Runtime $binary -Game $source -Cache "$temp/cache" -Seed "$temp/seed" -OutputDirectory $blocked -MinAvailableMiB 1048576 -MinCommitMiB 1
    } catch { if ($_.Exception.Message -notlike 'Memory guard blocked launch*') { throw } }
    $run = Get-Content -LiteralPath "$blocked/exit.json" -Raw | ConvertFrom-Json
    if ($run.Started -or !$run.MemoryStop -or $run.TimedOut) { throw 'Preflight failed to block the fixture.' }
    $reserve = Join-Path $temp 'launch-reserve'
    try {
        & (Join-Path $PSScriptRoot 'Invoke-SceneTrial.ps1') -Runtime $binary -Game $source -Cache "$temp/cache" -Seed "$temp/seed" -OutputDirectory $reserve -MinAvailableMiB 1 -MinCommitMiB 1 -StartAvailableMiB 1048576 -StartCommitMiB 1
    } catch { if ($_.Exception.Message -notlike 'Memory guard blocked launch*') { throw } }
    $run = Get-Content -LiteralPath "$reserve/exit.json" -Raw | ConvertFrom-Json
    if ($run.Started -or $run.MemoryStop -notlike '*launch minimum 1048576*') { throw 'Launch reserve was not checked at process start.' }
    'Validation and memory trials passed.'
} finally {
    $path = [IO.Path]::GetFullPath($temp)
    if ([IO.Path]::GetDirectoryName($path) -eq [IO.Path]::GetTempPath().TrimEnd([IO.Path]::DirectorySeparatorChar) -and
        [IO.Path]::GetFileName($path) -as [guid]) { Remove-Item -Recurse -Force -LiteralPath $path }
}
