# Fraction of near-white RGB samples in each saved capture of a matched shot.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Frames,
    [Parameter(Mandatory)][long]$FirstFrame,
    [Parameter(Mandatory)][long]$LastFrame
)
$ErrorActionPreference = 'Stop'
if ($FirstFrame -lt 1 -or $LastFrame -lt $FirstFrame) { throw 'Invalid frame range.' }
Add-Type -AssemblyName System.Drawing
$found = @(Get-ChildItem -LiteralPath $Frames -File -Filter 'frame-*.png' | ForEach-Object {
    if ($_.BaseName -match '^frame-(\d+)$') {
        $n = [long]$Matches[1]
        if ($n -ge $FirstFrame -and $n -le $LastFrame) {
            [pscustomobject]@{ Frame = $n; File = $_.FullName }
        }
    }
} | Sort-Object Frame)
if (!$found.Count) { throw 'No captures in the requested frame interval.' }
foreach ($capture in $found) {
    $image = [Drawing.Bitmap]::new($capture.File)
    try {
        # Fixed sample centres across the central 90% of width and 80% of height.
        # Exclude most letterboxing, subtitles and the extreme edges of the viewport.
        $bright = 0
        for ($y = 0; $y -lt 48; $y++) {
            $pixelY = [int][Math]::Floor($image.Height * (0.1 + 0.8 * ($y + 0.5) / 48))
            for ($x = 0; $x -lt 80; $x++) {
                $pixelX = [int][Math]::Floor($image.Width * (0.05 + 0.9 * ($x + 0.5) / 80))
                $c = $image.GetPixel($pixelX, $pixelY)
                if ($c.R -ge 230 -and $c.G -ge 230 -and $c.B -ge 230) { $bright++ }
            }
        }
        [pscustomobject]@{ Frame = $capture.Frame; NearWhitePercent = [Math]::Round(100 * $bright / 3840, 2) }
    } finally { $image.Dispose() }
}
