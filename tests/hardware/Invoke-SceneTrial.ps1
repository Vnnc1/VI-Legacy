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
    [hashtable]$Options = @{}
)
$ErrorActionPreference = 'Stop'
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
foreach ($arg in 'run', $gameFile.FullName, '--execute', '--preset', 'low') { $start.ArgumentList.Add($arg) }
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
foreach ($key in $Options.Keys) {
    if ($key -notmatch '^(VICTORY|KLBF)_[A-Z0-9_]+$' -or $settings.ContainsKey($key) -or $key -like '*DIR' -or $key -like '*PATH') {
        throw "Invalid experiment override: $key"
    }
    $settings[$key] = [string]$Options[$key]
}
foreach ($key in $settings.Keys) { $start.Environment[$key] = $settings[$key] }
$null = New-Item -ItemType Directory -Path $output
Copy-Item -LiteralPath $seedDir -Destination $settings.VICTORY_DATA_DIR -Recurse
$cacheManifest = Join-Path $cacheDir 'cache-inicial.json'
$manifest = [ordered]@{
    Runtime = $runtimeFile.FullName; RuntimeSHA256 = (Get-FileHash $runtimeFile.FullName).Hash
    Game = $gameFile.FullName; GameSHA256 = (Get-FileHash $gameFile.FullName).Hash
    Seed = $seedDir; SeedFiles = @(Get-ChildItem -LiteralPath $settings.VICTORY_DATA_DIR -File -Recurse | Sort-Object FullName | ForEach-Object {
        [pscustomobject]@{ File = [IO.Path]::GetRelativePath($settings.VICTORY_DATA_DIR,$_.FullName); SHA256 = (Get-FileHash -LiteralPath $_.FullName).Hash }
    })
    CacheSnapshotSHA256 = if (Test-Path -LiteralPath $cacheManifest) { (Get-FileHash -LiteralPath $cacheManifest).Hash }
    GPU = @(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion)
    MemoryKiB = Get-CimInstance Win32_OperatingSystem | Select-Object TotalVisibleMemorySize,FreePhysicalMemory
    Settings = $settings; Minutes = $Minutes
    StartUTC = [datetime]::UtcNow.ToString('o')
}
$manifest | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'trial.json')
$child = [Diagnostics.Process]::new()
$child.StartInfo = $start
$out = [IO.File]::Open((Join-Path $output 'stdout.log'), 'CreateNew', 'Write', 'Read')
$err = [IO.File]::Open((Join-Path $output 'stderr.log'), 'CreateNew', 'Write', 'Read')
$started = $false
try {
    $started = $child.Start()
    if (!$started) { throw 'Could not launch the runtime.' }
    $stdout = $child.StandardOutput.BaseStream.CopyToAsync($out)
    $stderr = $child.StandardError.BaseStream.CopyToAsync($err)
    $timedOut = !$child.WaitForExit($Minutes * 60000)
    if ($timedOut) { $child.Kill($true); $child.WaitForExit() }
    [Threading.Tasks.Task]::WaitAll($stdout, $stderr)
    $err.Flush()
    $deviceLost = [bool](Select-String -LiteralPath (Join-Path $output 'stderr.log') -Quiet -Pattern 'host GPU device removed|host GPU failure')
    [pscustomobject]@{ TimedOut = $timedOut; ExitCode = $child.ExitCode; DeviceLost = $deviceLost } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'exit.json')
    if ($deviceLost) { throw 'The runtime reported a lost GPU device.' }
    if (!$timedOut -and $child.ExitCode -ne 0) { throw "The runtime exited with code $($child.ExitCode)." }
} finally {
    if ($started -and !$child.HasExited) { $child.Kill($true); $child.WaitForExit() }
    $out.Dispose()
    $err.Dispose()
    $child.Dispose()
}
