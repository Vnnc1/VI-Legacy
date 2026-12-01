# Align each runtime memory report with the latest recorded present.
#requires -Version 7.2
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Trial)
$ErrorActionPreference = 'Stop'
$times = [Collections.Generic.List[long]]::new()
$frames = [Collections.Generic.List[long]]::new()
foreach ($row in (Import-Csv -LiteralPath (Join-Path $Trial 'frames.csv'))) {
    $frame = [long]$row.frame
    $stamp = [long]$row.utc_us
    if ($frames.Count -and ($frame -le $frames[-1] -or $stamp -lt $times[-1])) { throw 'Unordered present trace.' }
    $frames.Add($frame)
    $times.Add($stamp)
}
if (!$frames.Count) { throw 'Empty present trace.' }
$memory = [regex]('memory: (\d+) MB private \((\d+) MB of it in memory; the PC has (\d+) MB free and (\d+) MB left to commit\)' +
    '; host copies of title memory: \d+ alive (\d+) MB, of them \d+ windows outside buffers (\d+) MB' +
    '.*?staging of textures: \d+ alive (\d+) MB.*?host textures: \d+ alive (\d+) MB')
$video = [regex]'the card: (\d+) MB in use of a budget of (\d+) MB, (\d+) MB'
$videoStamp = $null
$count = 0
foreach ($line in [IO.File]::ReadLines((Get-Item -LiteralPath (Join-Path $Trial 'stderr.log')).FullName)) {
    if (!$line.Contains('victory_gpu::copystat: memory')) { continue }
    $utc = $line.Substring(0,$line.IndexOf(' '))
    $stamp = [long](([datetimeoffset]::Parse($utc,[cultureinfo]::InvariantCulture).UtcTicks - [datetime]::UnixEpoch.Ticks) / 10)
    $adapter = $video.Match($line)
    if ($adapter.Success) {
        $videoStamp = $stamp
        $gpu = @(1..3 | ForEach-Object { [long]$adapter.Groups[$_].Value })
        continue
    }
    $ram = $memory.Match($line)
    if (!$ram.Success) { continue }
    $i = $times.BinarySearch($stamp)
    if ($i -lt 0) { $i = (-bnot $i) - 1 }
    while ($i + 1 -lt $times.Count -and $times[$i + 1] -eq $stamp) { $i++ }
    $paired = $null -ne $videoStamp -and $stamp -ge $videoStamp -and $stamp - $videoStamp -lt 1000000
    [pscustomobject]@{
        utc = $utc
        last_present = if ($i -ge 0) { $frames[$i] }
        since_first_present_s = [Math]::Round(($stamp - $times[0]) / 1000000, 3)
        private_mib = [long]$ram.Groups[1].Value
        working_set_mib = [long]$ram.Groups[2].Value
        available_mib = [long]$ram.Groups[3].Value
        process_commit_headroom_mib = [long]$ram.Groups[4].Value
        host_buffer_mib = [long]$ram.Groups[5].Value
        loose_window_mib = [long]$ram.Groups[6].Value
        staging_mib = [long]$ram.Groups[7].Value
        host_texture_mib = [long]$ram.Groups[8].Value
        local_usage_mib = if ($paired) { $gpu[0] }
        local_budget_mib = if ($paired) { $gpu[1] }
        shared_usage_mib = if ($paired) { $gpu[2] }
    }
    $count++
}
if (!$count) { throw 'No runtime memory samples.' }
