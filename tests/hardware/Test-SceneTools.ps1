$ErrorActionPreference = 'Stop'
$temp = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid()))).FullName
$trace = Join-Path $temp 'trace.csv'
try {
    'frame,interval_us', '1,1', '2,10000', '3,30000', '4,60000' | Set-Content $trace
    $measure = Join-Path $PSScriptRoot 'Measure-Scene.ps1'
    $r = & $measure $trace 1 4
    if ($r.Intervals -ne 3 -or $r.FPS -ne 30 -or $r.MedianMs -ne 30 -or $r.P95Ms -ne 60) {
        throw 'Wrong summary, including the interval before a shot would bias it.'
    }
    if ((& $measure $trace 2 4).MedianMs -ne 45) { throw 'Wrong median for two intervals.' }
    'frame,interval_us,draws,copy_us,copy_bytes,back_us,back_bytes',
        '1,1,999,999,999,999,999', '2,10000,10,500,1048576,2000,0', '3,20000,20,1500,0,4000,2097152' | Set-Content $trace
    $work = & $measure $trace 1 3 -Work
    if ($work.DrawsPerFrame -ne 15 -or $work.UploadMsPerFrame -ne 1 -or $work.UploadMiBPerFrame -ne 0.5 -or
        $work.ReadbackMsPerFrame -ne 3 -or $work.ReadbackMiBPerFrame -ne 1) { throw 'Wrong per-frame work.' }
    foreach ($invalid in @('2,30000', '4,30000', '3,0')) {
        'frame,interval_us', '1,1', '2,10000', $invalid | Set-Content $trace
        $rejected = $false
        try { $null = & $measure $trace 1 3 } catch { $rejected = $true }
        if (!$rejected) { throw "Accepted a damaged trace ($invalid)." }
    }
    'frame,utc_us', '1,0', '2,1000000', '3,2000000', '4,3000000', '5,4000000' |
        Set-Content -LiteralPath (Join-Path $temp 'frames.csv')
    $reports = foreach ($sec in 0..4) {
        $when = '1970-01-01T00:00:0{0}.000000Z' -f $sec
        "$when INFO recording per frame (2 frames): measured; $sec.0 ms waiting for pipelines"
        "$when INFO texture refreshes per frame, all threads: $sec.5 ms, of them 0.0 ms checking, $sec.0 ms waiting for title memory"
        "$when INFO texture reads admitted during disjoint page remaps reads=$sec crossing=1 frames=2"
        "$when INFO textures picked by index, the queue: 10 slots, $sec of them due (the oldest written $sec frames ago)"
    }
    $reports | Set-Content -LiteralPath (Join-Path $temp 'stderr.log')
    $stream = & (Join-Path $PSScriptRoot 'Measure-SceneStreaming.ps1') $temp 2 4
    if ($stream.TextureQueueSamples -ne 3 -or $stream.MaxDueTextureSlots -ne 3 -or $stream.MaxOldestDueAgeFrames -ne 3 -or
        $stream.PipelineFrames -ne 4 -or $stream.MaxReportedPipelineWaitMsPerFrame -ne 3 -or
        $stream.TextureReports -ne 2 -or $stream.MedianReportedTextureMsPerFrame -ne 3 -or
        $stream.MedianReportedRemapWaitMsPerFrame -ne 2.5 -or $stream.DisjointRemapReports -ne 2 -or
        $stream.TextureReadsDuringDisjointRemaps -ne 5 -or $stream.TextureReadsDuringDisjointRemapsAcrossBoundary -ne 2) { throw 'Wrong in-shot streaming counters.' }
    ($reports -replace ' crossing=1','') | Set-Content -LiteralPath (Join-Path $temp 'stderr.log')
    $legacy = & (Join-Path $PSScriptRoot 'Measure-SceneStreaming.ps1') $temp 2 4
    if ($legacy.TextureReadsDuringDisjointRemaps -ne 5 -or $null -ne $legacy.TextureReadsDuringDisjointRemapsAcrossBoundary) { throw 'Legacy trace misreported crossing reads.' }
    @($reports[0], $reports[1]) | Set-Content -LiteralPath (Join-Path $temp 'stderr.log')
    $empty = & (Join-Path $PSScriptRoot 'Measure-SceneStreaming.ps1') $temp 1 5
    if ($empty.TextureQueueSamples -ne 0 -or $null -ne $empty.MaxDueTextureSlots -or
        $empty.PipelineReports -ne 0 -or $null -ne $empty.MaxReportedPipelineWaitMsPerFrame -or
        $null -ne $empty.MedianReportedRemapWaitMsPerFrame -or $null -ne $empty.TextureReadsDuringDisjointRemaps) { throw 'Missing evidence was reported as a measured interval.' }
    $allocationTrace = foreach ($sec in 0..3) {
        $when = '1970-01-01T00:00:0{0}Z' -f $sec
        $prefixCount = if ($sec -gt 0) { " prefix_lookups=$sec" } else { '' }
        "$when INFO scene memory sample frame=4 resident=10 private=20 free=30 rust_bytes=5 video=None$prefixCount"
        '{0} INFO scene allocation interval frame=4 kind="shared" site=shadow.rs:1:1 count=2 bytes=12' -f $when
        if ($sec -ne 1) { "$when INFO scene window retention bytes frame=4 shadow_owners=8 resource_owners=4 too_recent=$sec eligible=0" }
        "$when INFO scene heap range pin bytes frame=4 also_rust=10 also_native=8 also_recent=3 only_cache=$sec recorded_with_cache=6 recorded_without_cache=4"
        if ($sec -eq 2) { "$when INFO scene buffer ranges before consuming draw frame=4 views=18 copies=5 shadow_owners=40 also_rust=10 also_native=8 also_recent=3 only_cache=9 recorded_with_cache=6 recorded_without_cache=4" }
        if ($sec -eq 1) { '{0} INFO first bind pipeline=0x1 stage="mesh" hash=1122334455667788' -f $when }
    }
    $allocationTrace | Set-Content -LiteralPath (Join-Path $temp 'stderr.log')
    $alloc = & (Join-Path $PSScriptRoot 'Measure-SceneAllocations.ps1') $temp -AfterUtc '1970-01-01T00:00:00.5Z' -MeshShader '1122334455667788'
    if ($alloc.allocations.Count -ne 1 -or $alloc.allocations[0].requested_bytes -ne 12 -or
        $alloc.last_sample.utc -ne '1970-01-01T00:00:02Z' -or $alloc.last_sample.prefix_lookups -ne 2 -or
        $alloc.last_window_retention_bytes.too_recent -ne 2 -or $alloc.last_window_retention_bytes.shadow_owners -ne 8 -or
        $alloc.max_only_heap_range_pin_bytes -ne 9 -or $alloc.last_heap_range_pin_bytes.only_cache -ne 2 -or
        $alloc.before_consuming_draw_bytes.copies -ne 5 -or $alloc.before_consuming_draw_bytes.views -ne 18 -or
        $alloc.last_heap_range_pin_bytes.recorded_with_cache -ne 6 -or
        $null -ne $alloc.last_sample.gpu_shared_bytes) {
        throw 'Allocation report crossed a measurement boundary or invented an adapter sample.'
    }
    $afterDraw = & (Join-Path $PSScriptRoot 'Measure-SceneAllocations.ps1') $temp -AfterUtc '1970-01-01T00:00:02.5Z'
    if ($null -ne $afterDraw.before_consuming_draw_bytes -or $afterDraw.max_only_heap_range_pin_bytes -ne 3) {
        throw 'Pre-draw sample escaped its measurement interval.'
    }
    $allocationTrace.Replace('00:00:02Z INFO scene buffer ranges before','00:00:02.1Z INFO scene buffer ranges before') |
        Set-Content -LiteralPath (Join-Path $temp 'stderr.log')
    $cut = & (Join-Path $PSScriptRoot 'Measure-SceneAllocations.ps1') $temp -MeshShader '1122334455667788'
    if ($null -ne $cut.before_consuming_draw_bytes -or $cut.max_only_heap_range_pin_bytes -ne 2) {
        throw 'Asynchronous pre-draw sample escaped the mesh cutoff.'
    }
    Add-Type -AssemblyName System.Drawing
    $image = [Drawing.Bitmap]::new(12, 8)
    $canvas = [Drawing.Graphics]::FromImage($image)
    try {
        foreach ($n in 2, 10, 100) {
            $canvas.Clear([Drawing.Color]::FromArgb($n, 20, 40))
            $image.Save((Join-Path $temp "frame-$n.png"), [Drawing.Imaging.ImageFormat]::Png)
        }
    } finally { $canvas.Dispose(); $image.Dispose() }
    $matched = & (Join-Path $PSScriptRoot 'Find-SceneFrame.ps1') (Join-Path $temp 'frame-10.png') $temp -Best 1
    if ($matched.Frame -ne 10 -or $matched.MeanAbsRGB -ne 0) { throw 'Wrong image match.' }
    $sheet = & (Join-Path $PSScriptRoot 'Get-SceneSheet.ps1') $temp -FirstFrame 10 -Samples 12
    if ((Split-Path -Leaf $sheet) -ne 'sheet-10-100-2.jpg' -or !(Test-Path -LiteralPath $sheet)) {
        throw 'Wrong capture selection.'
    }
    $exposure = Join-Path $PSScriptRoot 'Measure-SceneExposure.ps1'
    $image = [Drawing.Bitmap]::new(100, 100)
    $canvas = [Drawing.Graphics]::FromImage($image)
    try {
        $canvas.Clear([Drawing.Color]::Black)
        $canvas.FillRectangle([Drawing.Brushes]::White, 0, 0, 100, 10)
        $canvas.FillRectangle([Drawing.Brushes]::White, 50, 10, 50, 80)
        $image.Save((Join-Path $temp 'frame-200.png'), [Drawing.Imaging.ImageFormat]::Png)
    } finally { $canvas.Dispose(); $image.Dispose() }
    $samples = @(& $exposure $temp 100 200)
    if ($samples.Count -ne 2 -or $samples[0].NearWhitePercent -ne 0 -or $samples[1].NearWhitePercent -ne 50) {
        throw 'Exposure sampling counted the border or measured the wrong area.'
    }
    'Scene tools passed.'
} finally {
    foreach ($file in [IO.Directory]::EnumerateFiles($temp)) { [IO.File]::Delete($file) }
    [IO.Directory]::Delete($temp)
}
