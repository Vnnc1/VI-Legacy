#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Trial,
    [ValidatePattern('^[0-9a-fA-F]{16}$')][string]$MeshShader,
    [datetimeoffset]$AfterUtc
)
$ErrorActionPreference = 'Stop'
$sites = @{}
$sample = [regex]' scene memory sample frame=(\d+) resident=(\d+) private=(\d+) free=(\d+) rust_bytes=(\d+) video=(?:Some\(\[(\d+), (\d+), (\d+), (\d+)\]\)|None)'
$allocation = [regex]' scene allocation interval frame=\d+ kind="(\w+)" site=(.+?) count=(\d+) bytes=(\d+)'
$first = $last = $mark = $null
$retention = $null
$pins = $beforeDraw = $maxCacheAlone = $null
$reached = $false
$includeInterval = $false
$log = (Get-Item -LiteralPath (Join-Path $Trial 'stderr.log')).FullName
$reader = [IO.File]::OpenText($log)
try {
    while ($null -ne ($line = $reader.ReadLine())) {
        if ($line.Contains('scene memory sample')) {
            if ($reached) { break }
            $m = $sample.Match($line)
            if (!$m.Success) { throw "Unrecognized scene memory sample in $log" }
            $utc = $line.Split(' ',2)[0]
            if ($PSBoundParameters.ContainsKey('AfterUtc') -and [datetimeoffset]::Parse($utc) -lt $AfterUtc) { continue }
            # The interval ending at the first retained sample can straddle AfterUtc.
            $includeInterval = [bool]$first -or !$PSBoundParameters.ContainsKey('AfterUtc')
            $last = [pscustomobject]@{
                utc = $utc
                frame = [long]$m.Groups[1].Value
                resident_bytes = [long]$m.Groups[2].Value
                private_bytes = [long]$m.Groups[3].Value
                available_bytes = [long]$m.Groups[4].Value
                rust_bytes = [long]$m.Groups[5].Value
                gpu_local_bytes = if ($m.Groups[7].Success) { [long]$m.Groups[7].Value }
                gpu_shared_bytes = if ($m.Groups[9].Success) { [long]$m.Groups[9].Value }
                prefix_lookups = if ($line -match ' prefix_lookups=(\d+)\b') { [long]$Matches[1] }
            }
            if (!$first) { $first = $last }
            if ($mark) { $reached = $true }
        } elseif ($includeInterval -and $line.Contains('scene allocation interval')) {
            $m = $allocation.Match($line)
            if (!$m.Success) { throw "Unrecognized scene allocation interval in $log" }
            $kind = $m.Groups[1].Value
            $site = $m.Groups[2].Value
            $key = "$kind $site"
            if (!$sites.ContainsKey($key)) {
                $sites[$key] = [pscustomobject]@{ kind = $kind; caller = $site; count = 0L; requested_bytes = 0L }
            }
            $sites[$key].count += [long]$m.Groups[3].Value
            $sites[$key].requested_bytes += [long]$m.Groups[4].Value
        } elseif ($first -and $line.Contains('scene window retention bytes')) {
            if ($line -notmatch ' frame=(\d+) shadow_owners=(\d+) resource_owners=(\d+) too_recent=(\d+) eligible=(\d+)') {
                throw "Unrecognized scene window retention in $log"
            }
            $retention = [pscustomobject]@{
                utc = $line.Split(' ',2)[0]
                frame = [long]$Matches[1]
                shadow_owners = [long]$Matches[2]
                resource_owners = [long]$Matches[3]
                too_recent = [long]$Matches[4]
                eligible = [long]$Matches[5]
            }
        } elseif ($line.Contains('scene heap range pin bytes') -or $line.Contains('scene buffer ranges before consuming draw')) {
            $utc = $line.Split(' ',2)[0]
            if ($PSBoundParameters.ContainsKey('AfterUtc') -and [datetimeoffset]::Parse($utc) -lt $AfterUtc) { continue }
            if ($line -notmatch ' frame=(?<frame>\d+)(?: views=(?<views>\d+) copies=(?<copies>\d+) shadow_owners=(?<shadow_owners>\d+))? also_rust=(?<also_rust>\d+) also_native=(?<also_native>\d+) also_recent=(?<also_recent>\d+) only_cache=(?<only_cache>\d+) recorded_with_cache=(?<recorded_with_cache>\d+) recorded_without_cache=(?<recorded_without_cache>\d+)') {
                throw "Unrecognized scene heap range owners in $log"
            }
            $owners = [ordered]@{ utc = $utc }
            foreach ($field in 'frame','also_rust','also_native','also_recent','only_cache','recorded_with_cache','recorded_without_cache') {
                $owners[$field] = [long]$Matches[$field]
            }
            if ($line.Contains('scene buffer ranges before consuming draw')) {
                # This event comes from the recording thread, independently of the sampler.
                if ($reached -and [datetimeoffset]::Parse($utc) -gt [datetimeoffset]::Parse($last.utc)) { continue }
                foreach ($field in 'views','copies','shadow_owners') {
                    if (!$Matches.ContainsKey($field)) { throw "Incomplete pre-draw sample in $log" }
                    $owners[$field] = [long]$Matches[$field]
                }
                $beforeDraw = [pscustomobject]$owners
            } else {
                $pins = [pscustomobject]$owners
            }
            $maxCacheAlone = [Math]::Max([long]$maxCacheAlone, $owners.only_cache)
        } elseif ($first -and $MeshShader -and !$mark -and $line.Contains('first bind pipeline=') -and
            $line.Contains('stage="mesh"') -and $line -match " hash=$MeshShader\b") {
            $mark = $line.Split(' ',2)[0]
        }
    }
} finally {
    $reader.Dispose()
}
if (!$first) { throw "No scene memory samples in $log" }
if ($MeshShader -and !$reached) { throw "No complete sample after mesh shader $MeshShader in $log" }
[pscustomobject]@{
    first_sample = $first
    last_sample = $last
    last_window_retention_bytes = $retention
    last_heap_range_pin_bytes = $pins
    before_consuming_draw_bytes = $beforeDraw
    max_only_heap_range_pin_bytes = $maxCacheAlone
    mesh_bind_utc = $mark
    allocations = @($sites.Values | Sort-Object requested_bytes -Descending)
}
