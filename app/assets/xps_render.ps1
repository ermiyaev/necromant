param(
  [Parameter(Mandatory = $true)][string]$Package,
  [Parameter(Mandatory = $true)][string]$OutDir,
  [int]$Dpi = 600
)

# One job: turn the pages of an XPS package into PNG pictures at the printer's
# resolution. The capsule does this because the queue's CAPT 3 driver cannot
# print on a CAPT 1 machine: the page has to come out of the spool as a picture
# and go to the printer through the capsule's own stream.
#
# Everything here is Windows' own XPS reader and WPF renderer — no extra
# software, no internet, nothing written outside OutDir.
# The parameter is called Package, not Input: $Input is a PowerShell automatic
# variable and would shadow the path.

$ErrorActionPreference = 'Stop'

function Say([string]$text) { [Console]::Out.WriteLine('RENDER|' + $text) }

try {
  Add-Type -AssemblyName WindowsBase
  Add-Type -AssemblyName PresentationCore
  Add-Type -AssemblyName PresentationFramework

  # ReachFramework holds XpsDocument and is not found by a simple assembly name
  # on every Windows build; its GAC copy is loaded by path.
  $reach = Get-ChildItem -LiteralPath (Join-Path $env:WINDIR 'Microsoft.NET\assembly\GAC_MSIL\ReachFramework') -Recurse -Filter 'ReachFramework.dll' -ErrorAction SilentlyContinue | Select-Object -First 1
  if (-not $reach) { throw 'Компонент Windows для чтения XPS (ReachFramework) не найден.' }
  [void][System.Reflection.Assembly]::LoadFrom($reach.FullName)

  if (-not (Test-Path -LiteralPath $Package)) { throw ('Нет файла задания: ' + $Package) }
  if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }
  Get-ChildItem -LiteralPath $OutDir -Filter 'page-*.png' -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

  $doc = [System.Windows.Xps.Packaging.XpsDocument]::new($Package, [System.IO.FileAccess]::Read)
  try {
    $seq = $doc.GetFixedDocumentSequence()
    if ($null -eq $seq) { throw 'В задании нет ни одной страницы XPS.' }
    $pages = $seq.DocumentPaginator
    $count = [int]$pages.PageCount
    if ($count -le 0) { throw 'В задании ноль страниц.' }
    if ($count -gt 99) { $count = 99 }
    Say ('pages|' + $count)

    for ($i = 0; $i -lt $count; $i++) {
      $page = $pages.GetPage($i)
      if ($null -eq $page) { throw ('Страница ' + ($i + 1) + ' не открылась.') }
      $w = [int][Math]::Round([double]$page.Size.Width / 96.0 * $Dpi)
      $h = [int][Math]::Round([double]$page.Size.Height / 96.0 * $Dpi)
      if ($w -lt 8 -or $h -lt 8) { throw ('Страница ' + ($i + 1) + ' пустая.') }
      $bmp = New-Object System.Windows.Media.Imaging.RenderTargetBitmap($w, $h, $Dpi, $Dpi, [System.Windows.Media.PixelFormats]::Pbgra32)
      $bmp.Render($page.Visual)
      $encoder = New-Object System.Windows.Media.Imaging.PngBitmapEncoder
      $encoder.Frames.Add([System.Windows.Media.Imaging.BitmapFrame]::Create($bmp))
      $file = Join-Path $OutDir ('page-' + ($i + 1).ToString('000') + '.png')
      $stream = [System.IO.File]::Create($file)
      try { $encoder.Save($stream) } finally { $stream.Close() }
      Say ('page|' + ($i + 1) + '|' + $w + '|' + $h)
    }
    Say 'ok'
  } finally {
    $doc.Close()
  }
} catch {
  $message = $_.Exception.Message
  if ([string]::IsNullOrWhiteSpace($message)) { $message = $_.Exception.GetType().Name }
  Say ('err|' + ($message -replace "`r?`n", ' '))
  exit 2
}
