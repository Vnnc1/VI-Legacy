# Rank captures by colour layout. Check the surrounding shots before using an interval.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Reference,
    [Parameter(Mandatory)][string]$Frames,
    [long]$FirstFrame = 1,
    [long]$LastFrame = [long]::MaxValue,
    [ValidateRange(1, 20)][int]$Best = 3
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
function Read-Thumbnail([string]$path) {
    $image = [Drawing.Image]::FromFile($path)
    try {
        $small = [Drawing.Bitmap]::new($image, 16, 10)
        try {
            # Leave the top/bottom rows out of the score (letterboxing and subtitles).
            $samples = [int[]]::new(16 * 8 * 3)
            $i = 0
            foreach ($y in 1..8) {
                foreach ($x in 0..15) {
                    $pixel = $small.GetPixel($x,$y)
                    $samples[$i++] = $pixel.R
                    $samples[$i++] = $pixel.G
                    $samples[$i++] = $pixel.B
                }
            }
            return ,$samples
        } finally { $small.Dispose() }
    } finally { $image.Dispose() }
}
$ref = Read-Thumbnail (Get-Item -LiteralPath $Reference).FullName
Get-ChildItem -LiteralPath $Frames -File -Filter 'frame-*.png' | ForEach-Object {
    if ($_.BaseName -match '^frame-(\d+)$') {
        $n = [long]$Matches[1]
        if ($n -ge $FirstFrame -and $n -le $LastFrame) {
            $candidate = Read-Thumbnail $_.FullName
            $sum = 0
            for ($i = 0; $i -lt $ref.Length; $i++) { $sum += [Math]::Abs($ref[$i] - $candidate[$i]) }
            [pscustomobject]@{ Frame = $n; MeanAbsRGB = [Math]::Round($sum / $ref.Length, 3) }
        }
    }
} | Sort-Object MeanAbsRGB,Frame | Select-Object -First $Best
