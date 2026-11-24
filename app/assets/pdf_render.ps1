# Draws every page of a PDF as a PNG at the asked resolution, using the PDF
# reader that ships with Windows (Windows.Data.Pdf). No extra program has to
# be installed: this is the same renderer the built-in PDF viewer uses.
#
# Marker lines on stdout are read by the capsule:
#   RENDER|pages|N
#   RENDER|page|i|width|height
#   RENDER|err|text
#   RENDER|ok
#
# Why the size is not simply "dpi / 96 × page width": DestinationWidth is given
# in device-independent units, and Windows multiplies it by the screen scale
# (100 %, 125 %, 150 %). So the scale is measured once with the first page and
# every page is divided by it: a sheet of A4 becomes 4960 × 7015 dots at 600 dpi
# on any screen setting.

param(
    [Parameter(Mandatory = $true)][string]$Pdf,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [int]$Dpi = 600,
    [int]$MaxPages = 99
)

$ErrorActionPreference = 'Stop'
function Line([string]$text) { [Console]::Out.WriteLine($text) }

Add-Type -AssemblyName System.Runtime.WindowsRuntime

$asTaskOp = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
        $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
    })[0]
$asTaskAct = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
        $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction'
    })[0]

function AwaitOp($op, $type) {
    $task = $asTaskOp.MakeGenericMethod($type).Invoke($null, @($op))
    $task.Wait(-1) | Out-Null
    return $task.Result
}
function AwaitAct($action) {
    $task = $asTaskAct.Invoke($null, @($action))
    $task.Wait(-1) | Out-Null
}

# The size of a PNG straight from its header: no image library, and no file
# left open, which is what made the second page fail at first.
function Get-PngSize([string]$path) {
    $stream = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
        $reader = New-Object System.IO.BinaryReader($stream)
        $null = $reader.ReadBytes(16)   # signature, IHDR length and type
        $bytes = $reader.ReadBytes(8)   # width and height, big-endian
        $width = ([int]$bytes[0] -shl 24) -bor ([int]$bytes[1] -shl 16) -bor ([int]$bytes[2] -shl 8) -bor [int]$bytes[3]
        $height = ([int]$bytes[4] -shl 24) -bor ([int]$bytes[5] -shl 16) -bor ([int]$bytes[6] -shl 8) -bor [int]$bytes[7]
        return @($width, $height)
    } finally {
        $stream.Close()
    }
}

$scale = 1.0

function Draw-Page($page, [string]$path, [int]$dipWidth, [int]$dipHeight) {
    $options = New-Object Windows.Data.Pdf.PdfPageRenderOptions
    $options.DestinationWidth = [uint32]$dipWidth
    $options.DestinationHeight = [uint32]$dipHeight
    $stream = [System.IO.File]::Create($path)
    try {
        $ras = [System.IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($stream)
        AwaitAct ($page.RenderToStreamAsync($ras, $options))
        AwaitOp ($ras.FlushAsync()) ([bool]) | Out-Null
    } finally {
        $stream.Flush()
        $stream.Close()
    }
    return (Get-PngSize $path)
}

try {
    [Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType = WindowsRuntime] | Out-Null
    [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime] | Out-Null

    if (-not (Test-Path -LiteralPath $Pdf)) {
        Line 'RENDER|err|файла задания нет на диске'
        exit 1
    }
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

    $file = AwaitOp ([Windows.Storage.StorageFile]::GetFileFromPathAsync($Pdf)) ([Windows.Storage.StorageFile])
    $doc = AwaitOp ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])
    $count = [int]$doc.PageCount
    if ($count -le 0) {
        Line 'RENDER|err|в задании нет ни одной страницы'
        exit 1
    }
    if ($count -gt $MaxPages) { $count = $MaxPages }
    Line "RENDER|pages|$count"

    # One probe tells how many pixels Windows gives for one unit on this screen.
    $first = $doc.GetPage([uint32]0)
    $probeWidth = [int][Math]::Round($first.Size.Width)
    if ($probeWidth -lt 1) { $probeWidth = 1 }
    $probe = Join-Path $OutDir 'probe.png'
    try {
        $probeSize = Draw-Page $first $probe $probeWidth ([int][Math]::Round($first.Size.Height))
        if ($probeSize[0] -gt 0) { $scale = $probeSize[0] / $probeWidth }
    } catch {
        $scale = 1.0
    }
    if ($scale -le 0) { $scale = 1.0 }
    Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue

    for ($index = 0; $index -lt $count; $index++) {
        $page = $doc.GetPage([uint32]$index)
        $destW = [int][Math]::Round($page.Size.Width * $Dpi / 96.0 / $scale)
        $destH = [int][Math]::Round($page.Size.Height * $Dpi / 96.0 / $scale)
        if ($destW -lt 1) { $destW = 1 }
        if ($destH -lt 1) { $destH = 1 }
        $path = Join-Path $OutDir ("page-{0:d3}.png" -f ($index + 1))
        $size = Draw-Page $page $path $destW $destH
        Line ("RENDER|page|" + ($index + 1) + "|" + $size[0] + "|" + $size[1])
    }
    Line 'RENDER|ok'
} catch {
    Line ('RENDER|err|' + $_.Exception.Message)
    exit 1
}
