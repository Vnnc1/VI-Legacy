# Build a contact sheet beside a local trace. No captures belong in the repository.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Frames,
    [long]$FirstFrame = 1,
    [long]$LastFrame = [long]::MaxValue,
    [ValidateRange(2, 80)][int]$Samples = 24
)
$ErrorActionPreference = 'Stop'
$dir = (Get-Item -LiteralPath $Frames).FullName
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '../..')).FullName
if ($dir.Equals($root, [StringComparison]::OrdinalIgnoreCase) -or
    $dir.StartsWith($root + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Use a capture directory outside the repository.'
}
$files = @(Get-ChildItem -LiteralPath $dir -Filter 'frame-*.png' -File | ForEach-Object {
    if ($_.BaseName -match '^frame-(\d+)$') {
        $n = [long]$Matches[1]
        if ($n -ge $FirstFrame -and $n -le $LastFrame) {
            [pscustomobject]@{ Frame = $n; Path = $_.FullName }
        }
    }
} | Sort-Object Frame)
if (!$files.Count) { throw 'No capture in the requested range.' }
Add-Type -AssemblyName System.Drawing
$count = [Math]::Min($Samples, $files.Count)
$cols = [Math]::Min(4, $count)
$sheet = [Drawing.Bitmap]::new($cols * 240, [int][Math]::Ceiling($count / $cols) * 157)
$graphics = [Drawing.Graphics]::FromImage($sheet)
try {
    $graphics.Clear([Drawing.Color]::Black)
    for ($i = 0; $i -lt $count; $i++) {
        $index = [int][Math]::Round($i * ($files.Count - 1) / [Math]::Max(1, $count - 1))
        $file = $files[$index]
        $x = ($i % $cols) * 240
        $y = [int][Math]::Floor($i / $cols) * 157
        $image = [Drawing.Image]::FromFile($file.Path)
        try {
            $scale = [Math]::Min(240 / $image.Width, 135 / $image.Height)
            $graphics.DrawImage($image, $x, $y, [int]($scale * $image.Width), [int]($scale * $image.Height))
        } finally { $image.Dispose() }
        $graphics.DrawString([string]$file.Frame, [Drawing.SystemFonts]::DefaultFont, [Drawing.Brushes]::White, $x, $y + 136)
    }
    $path = Join-Path $dir ('sheet-{0}-{1}-{2}.jpg' -f $files[0].Frame, $files[-1].Frame, $count)
    $sheet.Save($path, [Drawing.Imaging.ImageFormat]::Jpeg)
    $path
} finally {
    $graphics.Dispose()
    $sheet.Dispose()
}
