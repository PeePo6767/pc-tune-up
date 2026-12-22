# Builds "PC Tune-Up.exe" with the C# compiler that ships with Windows. Nothing to install.
# Use -Test to build and run the checks instead, or -Screenshots to redraw the README pictures.
param([switch]$Test, [switch]$Screenshots, [string]$Output = (Join-Path $PSScriptRoot 'PC Tune-Up.exe'))
$ErrorActionPreference = 'Stop'
$framework = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319"
$src = Join-Path $PSScriptRoot 'src'
$icon = Join-Path $src 'app.ico'

if (-not (Test-Path $icon)) {
    # Draws the icon: a yellow gauge on a graphite tile.
    Add-Type -AssemblyName System.Drawing
    $images = foreach ($size in 16, 24, 32, 48, 256) {
        $bmp = New-Object System.Drawing.Bitmap $size, $size
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.SmoothingMode = 'AntiAlias'
        $s = $size / 32.0
        $tile = New-Object System.Drawing.Drawing2D.GraphicsPath
        $d = 14 * $s; $e = $size - 1 - $d
        $tile.AddArc(0, 0, $d, $d, 180, 90); $tile.AddArc($e, 0, $d, $d, 270, 90)
        $tile.AddArc($e, $e, $d, $d, 0, 90); $tile.AddArc(0, $e, $d, $d, 90, 90); $tile.CloseFigure()
        $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml('#2A2D31'))), $tile)
        $arc = New-Object System.Drawing.Pen ([System.Drawing.ColorTranslator]::FromHtml('#FFC61A')), (4 * $s)
        $g.DrawArc($arc, 6.5 * $s, 7.5 * $s, 19 * $s, 19 * $s, 160, 220)
        $needle = New-Object System.Drawing.Pen ([System.Drawing.Color]::White), (3 * $s)
        $needle.StartCap = 'Round'; $needle.EndCap = 'Round'
        $g.DrawLine($needle, 16 * $s, 18 * $s, 20.5 * $s, 13 * $s)
        $g.Dispose()
        $png = New-Object System.IO.MemoryStream
        $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
        [pscustomobject]@{ Size = $size; Bytes = $png.ToArray() }
    }
    $out = New-Object System.IO.MemoryStream
    $w = New-Object System.IO.BinaryWriter $out
    $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$images.Count)
    $offset = 6 + 16 * $images.Count
    foreach ($i in $images) {
        $w.Write([byte]($i.Size % 256)); $w.Write([byte]($i.Size % 256)); $w.Write([byte]0); $w.Write([byte]0)
        $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$i.Bytes.Length); $w.Write([uint32]$offset)
        $offset += $i.Bytes.Length
    }
    foreach ($i in $images) { $w.Write([byte[]]$i.Bytes) }
    [System.IO.File]::WriteAllBytes($icon, $out.ToArray())
}

$common = @(
    '/nologo', '/platform:x64', '/optimize+', '/warn:4', "/lib:$framework,$framework\WPF",
    '/r:System.dll', '/r:System.Core.dll', '/r:Microsoft.CSharp.dll', '/r:System.Xaml.dll',
    '/r:WindowsBase.dll', '/r:PresentationCore.dll', '/r:PresentationFramework.dll',
    '/r:UIAutomationProvider.dll', '/r:UIAutomationTypes.dll',
    "/resource:$src\MainWindow.xaml,MainWindow.xaml", "/resource:$icon,app.ico", "/win32manifest:$src\app.manifest"
)
$code = (Get-ChildItem $src -Filter *.cs).FullName

if ($Test -or $Screenshots) {
    $exe = Join-Path $PSScriptRoot 'tests\Tests.exe'
    & "$framework\csc.exe" $common '/target:exe' '/main:PCTuneUp.Tests' "/out:$exe" $code (Get-ChildItem (Join-Path $PSScriptRoot 'tests') -Filter *.cs).FullName
    if ($LASTEXITCODE) { throw 'Build failed.' }
    if ($Screenshots) { & $exe --screenshots (Join-Path $PSScriptRoot 'docs') } else { & $exe }
    exit $LASTEXITCODE
}

$exe = $Output
& "$framework\csc.exe" $common '/target:winexe' '/main:PCTuneUp.Program' "/win32icon:$icon" "/out:$exe" $code
if ($LASTEXITCODE) { throw 'Build failed.' }
"Built $exe"
