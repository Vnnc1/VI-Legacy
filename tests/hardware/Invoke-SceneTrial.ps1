# Run a diagnostics build using a private copy of a prepared save/settings seed.
# The runtime's cache is warm and shared across trials. The caller selects the seed.
#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$Game,
    [Parameter(Mandatory)][string]$Cache,
    [Parameter(Mandatory)][string]$Seed,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateRange(1, 240)][int]$Minutes = 19,
    [string]$Keys = '18:Enter,32:Enter,46:Enter,60:Enter,74:Enter,88:Enter',
    [hashtable]$Options = @{},
    [switch]$CompactTextures,
    [switch]$PreloadAssets,
    [uint64[]]$CardBindingReplay,
    [switch]$StopOnD3DError,
    [ValidateRange(0,1048576)][int]$MinAvailableMiB = 0,
    [ValidateRange(0,1048576)][int]$MinCommitMiB = 0,
    [ValidateRange(0,1048576)][int]$StartAvailableMiB = 0,
    [ValidateRange(0,1048576)][int]$StartCommitMiB = 0,
    [ValidateRange(0,1048576)][int]$MaxResidentMiB = 0,
    [string]$RadeonCooldownFile,
    [ValidateRange(0,600)][int]$WaitForStartSeconds = 0
)
$ErrorActionPreference = 'Stop'
if (($MinAvailableMiB -eq 0) -ne ($MinCommitMiB -eq 0)) { throw 'Specify both memory floors together.' }
$guard = $MinAvailableMiB -gt 0
$physical = ![string]::IsNullOrEmpty($RadeonCooldownFile)
$replay = $PSBoundParameters.ContainsKey('CardBindingReplay')
if ($replay -and (!$physical -or !$CardBindingReplay.Count -or $CardBindingReplay.Count -gt 1024)) {
    throw 'A card binding replay requires the physical guard and 1 to 1024 captured buffer lengths.'
}
if ($physical -and ($StartAvailableMiB -lt 9216 -or $StartCommitMiB -lt 12288 -or $MinAvailableMiB -lt 5120 -or $MinCommitMiB -lt 6144)) {
    throw 'The physical RX 580 trial requires its launch and in-run memory reserves.'
}
if (($StartAvailableMiB -or $StartCommitMiB) -and !$guard) { throw 'Launch reserves require an in-run memory guard.' }
if ($MaxResidentMiB -and !$guard) { throw 'A resident limit requires in-run RAM and commit monitoring.' }
if ($WaitForStartSeconds -and !$guard) { throw 'Waiting for memory requires in-run monitoring.' }
if ($guard) {
    . (Join-Path $PSScriptRoot 'SceneMemory.ps1')
}
$runtimeFile = Get-Item -LiteralPath $Runtime
$gameFile = Get-Item -LiteralPath $Game
$cacheDir = (Get-Item -LiteralPath $Cache).FullName
$seedDir = (Get-Item -LiteralPath $Seed).FullName
$parent = (Get-Item -LiteralPath (Split-Path -Parent $OutputDirectory)).FullName
$output = Join-Path $parent (Split-Path -Leaf $OutputDirectory)
$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '../..')).FullName
foreach ($base in $repo, $cacheDir, $seedDir, $gameFile.DirectoryName) {
    if ($parent.Equals($base, [StringComparison]::OrdinalIgnoreCase) -or
        $parent.StartsWith($base + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Select a separate directory for results outside $base."
    }
}
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = $runtimeFile.FullName
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.WorkingDirectory = $output
$start.RedirectStandardError = $true
$start.RedirectStandardOutput = $true
if ($replay) {
    foreach ($arg in '--exact','card_commit_probe::captured_card_bindings_on_radeon','--ignored','--nocapture','--test-threads=1') {
        $start.ArgumentList.Add($arg)
    }
} else {
    foreach ($arg in 'run', $gameFile.FullName, '--execute', '--preset', 'low') { $start.ArgumentList.Add($arg) }
    if ($CompactTextures) { $start.ArgumentList.Add('--compact-textures') }
    if ($PreloadAssets) { $start.ArgumentList.Add('--preload-assets') }
}
# Preserve SDK locations and the user's config path. Graphics overrides belong in the manifest.
foreach ($key in @($start.Environment.Keys)) {
    if ($key -like 'KLBF_*' -or ($key -like 'VICTORY_*' -and $key -notin 'VICTORY_CONFIG','VICTORY_DXIL','VICTORY_PC_DXC')) {
        $null = $start.Environment.Remove($key)
    }
}
$settings = @{
    VICTORY_GAME_DIR = $gameFile.DirectoryName; VICTORY_CACHE_DIR = $cacheDir
    VICTORY_DATA_DIR = Join-Path $output 'data'; VICTORY_CAPTURE = Join-Path $output 'frames'
    VICTORY_FRAME_TIMES = Join-Path $output 'frames.csv'; VICTORY_CAPTURE_WORLD = '1'
    VICTORY_DISPLAY_MODE = '1280x720'; VICTORY_LOG = 'info'; VICTORY_KEYS = $Keys
    VICTORY_RELAY_COPY_2K = '0'; VICTORY_SKIP_MOVIES = '0'
}
if ($replay) {
    $settings.VICTORY_TEST_CARD_ADAPTER = 'RX 580'
    $settings.VICTORY_TEST_CARD_LENGTHS = $CardBindingReplay -join ','
}
foreach ($key in $Options.Keys) {
    if ($key -notmatch '^(VICTORY|KLBF)_[A-Z0-9_]+$' -or $settings.ContainsKey($key) -or $key -like '*DIR' -or $key -like '*PATH') {
        throw "Invalid experiment override: $key"
    }
    $settings[$key] = [string]$Options[$key]
}
foreach ($key in $settings.Keys) { $start.Environment[$key] = $settings[$key] }
if ($StopOnD3DError -and $settings.VICTORY_D3D12_DEBUG -ne '1') {
    throw 'StopOnD3DError requires the D3D12 debug layer in the trial options.'
}
$null = New-Item -ItemType Directory -Path $output
Copy-Item -LiteralPath $seedDir -Destination $settings.VICTORY_DATA_DIR -Recurse
$cacheManifest = Join-Path $cacheDir 'cache-inicial.json'
$adapters = @(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion,Status,ConfigManagerErrorCode)
$os = Get-CimInstance Win32_OperatingSystem
if ($physical) {
    . (Join-Path $PSScriptRoot 'RadeonTrial.ps1')
    Assert-RadeonReady $adapters $os.LastBootUpTime $RadeonCooldownFile $settings
}
$manifest = [ordered]@{
    Runtime = $runtimeFile.FullName; RuntimeSHA256 = (Get-FileHash $runtimeFile.FullName).Hash
    Game = $gameFile.FullName; GameSHA256 = (Get-FileHash $gameFile.FullName).Hash
    Seed = $seedDir; SeedFiles = @(Get-ChildItem -LiteralPath $settings.VICTORY_DATA_DIR -File -Recurse | Sort-Object FullName | ForEach-Object {
        [pscustomobject]@{ File = [IO.Path]::GetRelativePath($settings.VICTORY_DATA_DIR,$_.FullName); SHA256 = (Get-FileHash -LiteralPath $_.FullName).Hash }
    })
    CacheSnapshotSHA256 = if (Test-Path -LiteralPath $cacheManifest) { (Get-FileHash -LiteralPath $cacheManifest).Hash }
    GPU = $adapters
    MemoryKiB = $os | Select-Object TotalVisibleMemorySize,FreePhysicalMemory
    Settings = $settings; Minutes = $Minutes; StopOnD3DError = $StopOnD3DError.IsPresent
    MinAvailableMiB = $MinAvailableMiB; MinCommitMiB = $MinCommitMiB
    StartAvailableMiB = $StartAvailableMiB; StartCommitMiB = $StartCommitMiB
    MaxResidentMiB = $MaxResidentMiB
    RadeonGuard = $physical
    WaitForStartSeconds = $WaitForStartSeconds
    CompactTextures = $CompactTextures.IsPresent
    PreloadAssets = $PreloadAssets.IsPresent
    StartUTC = [datetime]::UtcNow.ToString('o')
}
$manifest | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'trial.json')
$child = [Diagnostics.Process]::new()
$child.StartInfo = $start
$out = [IO.File]::Open((Join-Path $output 'stdout.log'), 'CreateNew', 'Write', 'Read')
$err = [IO.FileStream]::new((Join-Path $output 'stderr.log'), 'CreateNew', 'Write', 'Read', $(if ($StopOnD3DError -or $physical) {1} else {4096}))
$validation = $null
$firstError = $null
$memoryLog = $null
$budgetStop = $null
$driverStop = $null
$monitorError = $null
$started = $false
try {
    if ($guard) {
        $memoryLog = [IO.StreamWriter]::new((Join-Path $output 'host-memory.csv'), $false)
        $memoryLog.AutoFlush = $true
        $memoryLog.WriteLine('utc,available_mib,commit_headroom_mib')
        $waiting = [Diagnostics.Stopwatch]::StartNew()
        if ($physical) {
            [GC]::Collect()
            $null = [Victory.Hardware.SceneMemory]::ReleaseSupervisorPages()
        }
        do {
            $sample = [Victory.Hardware.SceneMemory]::ReadMiB()
            if ($physical -and $sample[0] -ge $StartAvailableMiB -and $sample[1] -ge $StartCommitMiB) {
                $currentAdapters = @(Get-CimInstance Win32_VideoController | Select-Object Name,Status,ConfigManagerErrorCode)
                Assert-RadeonReady $currentAdapters $os.LastBootUpTime $RadeonCooldownFile $settings
                $null = [Victory.Hardware.SceneMemory]::ReleaseSupervisorPages()
                $sample = [Victory.Hardware.SceneMemory]::ReadMiB()
            }
            $memoryLog.WriteLine(('{0:o},{1},{2}' -f [datetime]::UtcNow,$sample[0],$sample[1]))
            $budgetStop = Stop-SceneOnMemoryPressure $sample $MinAvailableMiB $MinCommitMiB
            if (!$budgetStop -and ($sample[0] -lt $StartAvailableMiB -or $sample[1] -lt $StartCommitMiB)) {
                $budgetStop = "Available RAM $($sample[0]) MiB (launch minimum $StartAvailableMiB), commit headroom $($sample[1]) MiB (launch minimum $StartCommitMiB)."
            }
            if (!$budgetStop -or $waiting.Elapsed.TotalSeconds -ge $WaitForStartSeconds) { break }
            Start-Sleep -Milliseconds 1000
        } while ($true)
        if ($budgetStop) {
            [pscustomobject]@{Started=$false; TimedOut=$false; DeviceLost=$false; ExitCode=$null; ValidationError=$null; MemoryStop=$budgetStop} |
                ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'exit.json')
            throw "Memory guard blocked launch. $budgetStop"
        }
    }
    $started = $child.Start()
    if (!$started) { throw 'Could not launch the runtime.' }
    $stdout = $child.StandardOutput.BaseStream.CopyToAsync($out)
    $stderr = $child.StandardError.BaseStream.CopyToAsync($err)
    if ($MaxResidentMiB) { [Victory.Hardware.SceneMemory]::LimitResidentMiB($child.Handle, $MaxResidentMiB) }
    if ($StopOnD3DError -or $physical) {
        $path = Join-Path $output 'stderr.log'
        $reader = [IO.FileStream]::new($path, 'Open', 'Read', 'ReadWrite')
        $validation = [IO.StreamReader]::new($reader)
    }
    if ($StopOnD3DError -or $guard) {
        $elapsed = [Diagnostics.Stopwatch]::StartNew()
        $partial = ''
        $driverCheckAt = 0
        $runtimeCheckAt = 0
        do {
            $exited = $child.WaitForExit(200)
            if ($physical -and !$exited -and $elapsed.ElapsedMilliseconds -ge $runtimeCheckAt) {
                try {
                    if (Test-OtherSceneRuntime $child.Id) { $monitorError = 'Another game runtime opened during this trial.' }
                } catch { $monitorError = "Runtime monitoring failed: $($_.Exception.Message)" }
                if ($monitorError) { break }
                $runtimeCheckAt = $elapsed.ElapsedMilliseconds + 1000
            }
            if ($guard -and !$exited) {
                try {
                    $sample = [Victory.Hardware.SceneMemory]::ReadMiB()
                    $budgetStop = Stop-SceneOnMemoryPressure $sample $MinAvailableMiB $MinCommitMiB $child
                    $memoryLog.WriteLine(('{0:o},{1},{2}' -f [datetime]::UtcNow,$sample[0],$sample[1]))
                } catch {
                    $budgetStop = "Memory monitoring failed: $($_.Exception.Message)"
                    break
                }
            }
            if ($validation -and !$budgetStop) {
                if ($exited) { [Threading.Tasks.Task]::WaitAll($stdout, $stderr); $err.Flush() }
                $lines = ($partial + $validation.ReadToEnd()) -split "\n"
                $partial = $lines[-1]
                $complete = if ($exited) { $lines } else { $lines | Select-Object -SkipLast 1 }
                if ($StopOnD3DError) {
                    $firstError = $complete | Where-Object { $_ -match 'D3D12:' -and $_ -match '\bseverity=[01]\b' } | Select-Object -First 1
                }
                if ($complete -match 'device removed|DEVICE_HUNG|host GPU failure') { $driverStop = 'Runtime reported device loss.' }
            }
            if ($physical -and ($elapsed.ElapsedMilliseconds -ge $driverCheckAt -or $exited) -and !$driverStop) {
                try {
                    if (Test-RadeonReset ([datetimeoffset]::Parse($manifest.StartUTC))) { $driverStop = 'Windows reported display event 4101.' }
                } catch { $monitorError = "Display monitoring failed: $($_.Exception.Message)" }
                $driverCheckAt = $elapsed.ElapsedMilliseconds + 5000
            }
        } until ($exited -or $driverStop -or $monitorError -or $firstError -or $budgetStop -or $elapsed.Elapsed.TotalMinutes -ge $Minutes)
        $timedOut = !$exited -and !$driverStop -and !$monitorError -and !$firstError -and !$budgetStop
    } else {
        $timedOut = !$child.WaitForExit($Minutes * 60000)
    }
    if (!$child.HasExited) { $child.Kill($true); $child.WaitForExit() }
    [Threading.Tasks.Task]::WaitAll($stdout, $stderr)
    $err.Flush()
    if ($replay -and !$budgetStop -and !$driverStop -and !$monitorError) {
        $out.Flush()
        $probeLog = Join-Path $output 'stdout.log'
        $bindings = '^bindings=' + $CardBindingReplay.Count + ' staging_bytes='
        if ($timedOut -or $child.ExitCode -ne 0 -or !(Select-String -LiteralPath $probeLog -Quiet -Pattern $bindings) -or
            !(Select-String -LiteralPath $probeLog -Quiet -Pattern '^test result: ok\. 1 passed;')) {
            $firstError = 'The captured binding replay did not finish with the expected binding count.'
        }
    }
    $deviceLost = $driverStop -or [bool](Select-String -LiteralPath (Join-Path $output 'stderr.log') -Quiet -Pattern 'host GPU device removed|host GPU failure')
    if ($physical -and $deviceLost) { [IO.File]::WriteAllText($RadeonCooldownFile, "Device loss $([DateTimeOffset]::Now.ToString('o')) $driverStop") }
    [pscustomobject]@{ Started = $true; TimedOut = $timedOut; ExitCode = $child.ExitCode; DeviceLost = $deviceLost; ValidationError = $firstError; MemoryStop = $budgetStop; MonitorError = $monitorError } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'exit.json')
    # Propagate the runtime's signal to a supervising launcher even though stderr is private to the trial.
    if ($deviceLost) { throw 'Host GPU failure: device removed. See stderr.log in the trial directory.' }
    if ($monitorError) { throw $monitorError }
    if ($budgetStop) { throw "Memory guard stopped the trial. $budgetStop" }
    if ($firstError -and $replay) { throw $firstError }
    if ($firstError) { throw "D3D12 validation stopped the trial: $firstError" }
    if (!$timedOut -and $child.ExitCode -ne 0) { throw "The runtime exited with code $($child.ExitCode)." }
} finally {
    if ($started -and !$child.HasExited) { $child.Kill($true); $child.WaitForExit() }
    if ($validation) { $validation.Dispose() }
    if ($memoryLog) { $memoryLog.Dispose() }
    $out.Dispose()
    $err.Dispose()
    $child.Dispose()
}
