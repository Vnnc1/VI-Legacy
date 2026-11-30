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
    foreach ($invalid in @('2,30000', '4,30000', '3,0')) {
        'frame,interval_us', '1,1', '2,10000', $invalid | Set-Content $trace
        $rejected = $false
        try { $null = & $measure $trace 1 3 } catch { $rejected = $true }
        if (!$rejected) { throw "Accepted a damaged trace ($invalid)." }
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
    'Scene tools passed.'
} finally {
    foreach ($file in [IO.Directory]::EnumerateFiles($temp)) { [IO.File]::Delete($file) }
    [IO.Directory]::Delete($temp)
}
