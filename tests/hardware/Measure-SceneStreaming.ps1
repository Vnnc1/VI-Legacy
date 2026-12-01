# Periodic diagnostics fully inside a visually verified shot.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Trial,
    [Parameter(Mandatory)][long]$FirstFrame,
    [Parameter(Mandatory)][long]$LastFrame
)
$ErrorActionPreference = 'Stop'
if ($FirstFrame -lt 1 -or $FirstFrame -ge $LastFrame) { throw 'Expected an increasing frame range.' }
$shot = @(Import-Csv -LiteralPath (Join-Path $Trial 'frames.csv') | Where-Object {
    [long]$_.frame -ge $FirstFrame -and [long]$_.frame -le $LastFrame
})
if ($shot.Count -ne $LastFrame - $FirstFrame + 1) { throw 'Incomplete shot.' }
for ($i = 0; $i -lt $shot.Count; $i++) {
    if ([long]$shot[$i].frame -ne $FirstFrame + $i -or $shot[$i].utc_us -notmatch '^\d+$' -or
        ($i -gt 0 -and [long]$shot[$i].utc_us -lt [long]$shot[$i-1].utc_us)) { throw 'Invalid present timeline.' }
}
$lo = [long]$shot[0].utc_us
$hi = [long]$shot[-1].utc_us
$pipeline = [regex]'recording per frame \((\d+) frames\): .*? ([\d.]+) ms waiting for pipelines'
$refresh = [regex]'texture refreshes per frame, all threads: ([\d.]+) ms, .*? ([\d.]+) ms waiting for title memory'
$regionMessage = 'texture reads admitted during disjoint page remaps'
$queueMessage = 'textures picked by index, the queue:'
$queueSamples = 0
$maxDue = $maxAge = $null
$previousPipeline = $previousRefresh = $previousRegion = $null
$regionReports = 0
$regionReads = 0L
$crossingReports = 0
$crossingReads = 0L
$waits = [Collections.Generic.List[double]]::new()
$remaps = [Collections.Generic.List[double]]::new()
$refreshes = [Collections.Generic.List[double]]::new()
$frames = 0
function Get-Median($values) {
    if (!$values.Count) { return }
    $sorted = @($values | Sort-Object)
    [Math]::Round(($sorted[[int][Math]::Floor(($sorted.Count - 1) / 2)] + $sorted[[int][Math]::Floor($sorted.Count / 2)]) / 2, 2)
}
foreach ($line in [IO.File]::ReadLines((Get-Item -LiteralPath (Join-Path $Trial 'stderr.log')).FullName)) {
    if (!$line.Contains('recording per frame (') -and !$line.Contains('texture refreshes per frame, all threads:') -and
        !$line.Contains($regionMessage) -and !$line.Contains($queueMessage)) { continue }
    $utc = [datetimeoffset]::Parse($line.Substring(0, $line.IndexOf(' ')), [cultureinfo]::InvariantCulture)
    $time = [long](($utc.UtcTicks - [datetime]::UnixEpoch.Ticks) / 10)
    if ($time -gt $hi) { continue }
    if ($line.Contains($queueMessage)) {
        # The logger publishes the latest queue census. Its timestamp is the
        # report time; older runtimes did not record when the census was taken.
        if ($time -ge $lo -and $line -match 'queue: \d+ slots, (\d+) of them due \(the oldest written (\d+) frames ago\)') {
            $queueSamples++
            $maxDue = [Math]::Max([long]$maxDue, [long]$Matches[1])
            $maxAge = [Math]::Max([long]$maxAge, [long]$Matches[2])
        }
        continue
    }
    if ($line.Contains($regionMessage) -and $line -match '\breads=(\d+)\b') {
        if ($null -ne $previousRegion -and $previousRegion -ge $lo -and $previousRegion -le $time) {
            $regionReads += [long]$Matches[1]
            $regionReports++
            if ($line -match '\bcrossing=(\d+)\b') {
                $crossingReads += [long]$Matches[1]
                $crossingReports++
            }
        }
        $previousRegion = $time
        continue
    }
    $m = $pipeline.Match($line)
    if ($m.Success) {
        if ($null -ne $previousPipeline -and $previousPipeline -ge $lo -and $previousPipeline -le $time) {
            $frames += [int]$m.Groups[1].Value
            $waits.Add([double]$m.Groups[2].Value)
        }
        $previousPipeline = $time
        continue
    }
    $m = $refresh.Match($line)
    if ($m.Success) {
        if ($null -ne $previousRefresh -and $previousRefresh -ge $lo -and $previousRefresh -le $time) {
            $refreshes.Add([double]$m.Groups[1].Value)
            $remaps.Add([double]$m.Groups[2].Value)
        }
        $previousRefresh = $time
    }
}
[pscustomobject]@{
    PipelineReports = $waits.Count
    PipelineFrames = $frames
    MaxReportedPipelineWaitMsPerFrame = ($waits | Measure-Object -Maximum).Maximum
    TextureReports = $remaps.Count
    TextureQueueSamples = $queueSamples
    MaxDueTextureSlots = $maxDue
    MaxOldestDueAgeFrames = $maxAge
    MedianReportedTextureMsPerFrame = Get-Median $refreshes
    MedianReportedRemapWaitMsPerFrame = Get-Median $remaps
    DisjointRemapReports = $regionReports
    TextureReadsDuringDisjointRemaps = if ($regionReports -gt 0) { $regionReads }
    TextureReadsDuringDisjointRemapsAcrossBoundary = if ($crossingReports -gt 0 -and $crossingReports -eq $regionReports) { $crossingReads }
}
