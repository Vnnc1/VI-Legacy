# Intervals between title presents whose two endpoints belong to the verified shot.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Trace,
    [Parameter(Mandatory)][long]$FirstFrame,
    [Parameter(Mandatory)][long]$LastFrame,
    [switch]$Work
)
$ErrorActionPreference = 'Stop'
if ($FirstFrame -lt 1 -or $LastFrame -le $FirstFrame) { throw 'Expected an increasing frame range.' }
$rows = @(Import-Csv -LiteralPath $Trace | Where-Object {
    $null -ne $_.frame -and [long]$_.frame -ge $FirstFrame -and [long]$_.frame -le $LastFrame
})
if ($rows.Count -ne $LastFrame - $FirstFrame + 1) { throw 'The trace does not cover the entire shot.' }
$intervals = for ($i = 0; $i -lt $rows.Count; $i++) {
    if ([long]$rows[$i].frame -ne $FirstFrame + $i) { throw 'Frames are missing, duplicated or out of order.' }
    if ($i -gt 0) {
        $us = [long]$rows[$i].interval_us
        if ($us -le 0) { throw 'Invalid present interval.' }
        $us
    }
}
$sorted = @($intervals | Sort-Object)
$count = $sorted.Count
$middle = [int][Math]::Floor($count / 2)
$median = ($sorted[[int][Math]::Floor(($count - 1) / 2)] + $sorted[$middle]) / 2
$p95 = $sorted[[int][Math]::Ceiling(0.95 * $count) - 1]
$sum = ($sorted | Measure-Object -Sum).Sum
$result = [ordered]@{
    FirstFrame = $FirstFrame
    LastFrame = $LastFrame
    Intervals = $count
    FPS = [Math]::Round(1000000 * $count / $sum, 2)
    MedianMs = [Math]::Round($median / 1000, 2)
    P95Ms = [Math]::Round($p95 / 1000, 2)
    WorstMs = [Math]::Round($sorted[-1] / 1000, 2)
}
if ($Work) {
    # These counters cover concurrent work. Their times cannot be added to present intervals.
    $columns = @(
        @('draws', 'DrawsPerFrame', 1),
        @('copy_us', 'UploadMsPerFrame', 1000), @('copy_bytes', 'UploadMiBPerFrame', 1MB),
        @('back_us', 'ReadbackMsPerFrame', 1000), @('back_bytes', 'ReadbackMiBPerFrame', 1MB)
    )
    foreach ($column in $columns) {
        $name, $label, $unit = $column
        $total = [decimal]0
        for ($i = 1; $i -lt $rows.Count; $i++) {
            if ($rows[$i].$name -notmatch '^\d+$') { throw "Missing or invalid $name in frame $($rows[$i].frame)." }
            $total += [decimal]$rows[$i].$name
        }
        $result[$label] = [Math]::Round($total / $count / $unit, 2)
    }
}
[pscustomobject]$result
