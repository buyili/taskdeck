# 从 assets/icon-source.png 生成图标产物：
#   assets/icon.png   512×512 透明底，窗口图标（cpui Options::icon）
#   assets/app.ico    16/24/32/48/64/128/256 多尺寸，exe 资源与安装包图标
#
# 源图是透明底的圆角方形图标，这里只做「裁掉多余透明边 → 等比缩放 → 拼 ICO」，
# 纯 PowerShell + System.Drawing，不依赖编译器或第三方图像库。

param(
    [string]$Source = "$PSScriptRoot\..\assets\icon-source.png",
    [string]$OutDir = "$PSScriptRoot\..\assets"
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$PngFormat = [System.Drawing.Imaging.ImageFormat]::Png
$PixelFmt = [System.Drawing.Imaging.PixelFormat]::Format32bppArgb
$LockRead = [System.Drawing.Imaging.ImageLockMode]::ReadOnly

function Get-ScaledBitmap([System.Drawing.Bitmap]$Bitmap, [int]$Size) {
    $dst = New-Object System.Drawing.Bitmap($Size, $Size, $PixelFmt)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.DrawImage($Bitmap, 0, 0, $Size, $Size)
    $g.Dispose()
    return $dst
}

# 裁掉四周透明边，保留少量呼吸位，输出正方形。
function Get-Trimmed([System.Drawing.Bitmap]$Bitmap, [int]$PaddingPercent) {
    $w = $Bitmap.Width
    $h = $Bitmap.Height
    $rect = New-Object System.Drawing.Rectangle(0, 0, $w, $h)
    $data = $Bitmap.LockBits($rect, $LockRead, $PixelFmt)
    $stride = $data.Stride
    $buf = New-Object byte[] ($stride * $h)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $buf, 0, $buf.Length)
    $Bitmap.UnlockBits($data)

    $minX = $w; $minY = $h; $maxX = -1; $maxY = -1
    for ($y = 0; $y -lt $h; $y++) {
        $row = $y * $stride
        for ($x = 0; $x -lt $w; $x++) {
            if ($buf[$row + $x * 4 + 3] -gt 8) {
                if ($x -lt $minX) { $minX = $x }
                if ($x -gt $maxX) { $maxX = $x }
                if ($y -lt $minY) { $minY = $y }
                if ($y -gt $maxY) { $maxY = $y }
            }
        }
    }
    if ($maxX -lt 0) { return $Bitmap }

    $side = [math]::Max($maxX - $minX + 1, $maxY - $minY + 1)
    $pad = [int][math]::Round($side * $PaddingPercent / 100.0)
    $box = $side + $pad * 2
    $ox = $pad + ($side - ($maxX - $minX + 1)) / 2.0
    $oy = $pad + ($side - ($maxY - $minY + 1)) / 2.0

    $dst = New-Object System.Drawing.Bitmap($box, $box, $PixelFmt)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)
    $dest = New-Object System.Drawing.RectangleF(($ox - $minX), ($oy - $minY), $w, $h)
    $g.DrawImage($Bitmap, $dest)
    $g.Dispose()
    return $dst
}

$sourcePath = (Resolve-Path $Source).Path
$original = New-Object System.Drawing.Bitmap($sourcePath)
$trimmed = Get-Trimmed $original 6

$iconPng = Join-Path $OutDir 'icon.png'
$final = Get-ScaledBitmap $trimmed 512
$final.Save($iconPng, $PngFormat)
$final.Dispose()
"wrote $iconPng"
if (-not [object]::ReferenceEquals($trimmed, $original)) { $trimmed.Dispose() }
$original.Dispose()

# 多尺寸 ICO，每个条目存 PNG（Windows Vista 起支持）
$sizes = 16, 24, 32, 48, 64, 128, 256
$baseImage = New-Object System.Drawing.Bitmap($iconPng)
$blobs = @()
foreach ($size in $sizes) {
    $scaled = Get-ScaledBitmap $baseImage $size
    $ms = New-Object System.IO.MemoryStream
    $scaled.Save($ms, $PngFormat)
    $blobs += , $ms.ToArray()
    $ms.Dispose()
    $scaled.Dispose()
}
$baseImage.Dispose()

$icoPath = Join-Path $OutDir 'app.ico'
$fs = [System.IO.File]::Create($icoPath)
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $size = $sizes[$i]
    $dim = if ($size -ge 256) { [byte]0 } else { [byte]$size }
    $bw.Write($dim); $bw.Write($dim)
    $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([uint16]1); $bw.Write([uint16]32)
    $bw.Write([uint32]$blobs[$i].Length)
    $bw.Write([uint32]$offset)
    $offset += $blobs[$i].Length
}
foreach ($blob in $blobs) { $bw.Write($blob) }
$bw.Flush(); $bw.Dispose(); $fs.Dispose()
"wrote $icoPath ($((Get-Item $icoPath).Length) bytes)"
