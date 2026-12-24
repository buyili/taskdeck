# 从 assets/icon-source.png 生成图标产物，Release / Debug 各一套：
#   assets/icon.png         512×512 透明底，窗口图标（cpui Options::icon）
#   assets/app.ico          16/24/32/48/64/128/256 多尺寸，exe 资源与安装包图标
#   assets/icon-debug.png   同一张图换成橙色底，窗口图标（Debug 构建）
#   assets/app-debug.ico    多尺寸，Debug 构建的 exe 资源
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

# 把底图换成橙色底，产出 Debug 构建专用的那张。
#
# 只换底、字形不动：按亮度查一张「深橙 → 亮橙」的色表重写上色，
# 原图的明暗关系（左上偏亮、右下偏暗、顶部那道高光）原样保留，
# 所以看上去仍是同一枚图标，只是配色从蓝紫换成橙色。
# 白字形（`>_`）连同它和底色之间的抗锯齿边缘一起归到「亮橙 → 白」那一段，
# 字不会跟着变橙，边上也不会出现一圈脏描边。alpha 完全不改，圆角和投影都留着。
function Get-OrangeVariant([System.Drawing.Bitmap]$Base) {
    $w = $Base.Width
    $h = $Base.Height
    $rect = New-Object System.Drawing.Rectangle(0, 0, $w, $h)

    $data = $Base.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadWrite, $PixelFmt)
    $stride = $data.Stride
    $buf = New-Object byte[] ($stride * $h)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $buf, 0, $buf.Length)

    # 1. 先量背景能亮到哪儿：排除白字形（三通道都高）后取最大亮度，
    #    这张色表的分段点就定在这儿，换源图也自适应。
    $maxLum = 0
    for ($y = 0; $y -lt $h; $y++) {
        $row = $y * $stride
        for ($x = 0; $x -lt $w; $x++) {
            $i = $row + $x * 4
            if ($buf[$i + 3] -lt 200) { continue }
            $b = [int]$buf[$i]
            $g = [int]$buf[$i + 1]
            $r = [int]$buf[$i + 2]
            if ([math]::Min($r, [math]::Min($g, $b)) -gt 150) { continue } # 白字形
            $lum = [int](($r * 299 + $g * 587 + $b * 114) / 1000)
            if ($lum -gt $maxLum) { $maxLum = $lum }
        }
    }
    if ($maxLum -lt 40) { $maxLum = 40 }

    # 2. 亮度 → 颜色 的查找表：0..maxLum 走深橙 → 亮橙，再往上过渡到白。
    $darkR = 194; $darkG = 65; $darkB = 12      # #C2410C
    $liteR = 251; $liteG = 146; $liteB = 60     # #FB923C
    $lutR = New-Object int[] 256
    $lutG = New-Object int[] 256
    $lutB = New-Object int[] 256
    for ($i = 0; $i -lt 256; $i++) {
        if ($i -le $maxLum) {
            $t = $i / [double]$maxLum
            $lutR[$i] = [int][math]::Round($darkR + ($liteR - $darkR) * $t)
            $lutG[$i] = [int][math]::Round($darkG + ($liteG - $darkG) * $t)
            $lutB[$i] = [int][math]::Round($darkB + ($liteB - $darkB) * $t)
        } else {
            $t = [math]::Pow(($i - $maxLum) / [double](255 - $maxLum), 0.85)
            $lutR[$i] = [int][math]::Round($liteR + (255 - $liteR) * $t)
            $lutG[$i] = [int][math]::Round($liteG + (255 - $liteG) * $t)
            $lutB[$i] = [int][math]::Round($liteB + (255 - $liteB) * $t)
        }
    }

    # 3. 按亮度查表重写 RGB，alpha 原样写回
    for ($y = 0; $y -lt $h; $y++) {
        $row = $y * $stride
        for ($x = 0; $x -lt $w; $x++) {
            $i = $row + $x * 4
            if ($buf[$i + 3] -eq 0) { continue }
            $lum = [int](($buf[$i + 2] * 299 + $buf[$i + 1] * 587 + $buf[$i] * 114) / 1000)
            $buf[$i] = [byte]$lutB[$lum]
            $buf[$i + 1] = [byte]$lutG[$lum]
            $buf[$i + 2] = [byte]$lutR[$lum]
        }
    }
    [System.Runtime.InteropServices.Marshal]::Copy($buf, 0, $data.Scan0, $buf.Length)
    $Base.UnlockBits($data)
}

# 小尺寸必须存 32 位 DIB（BMP），只有 256 才用 PNG：
# 资源管理器右键菜单这类位置取小图标只认 DIB 条目，
# 全 PNG 的 ico 在菜单里会显示成空白（0.3.18 之前的坑）。
function Get-DibBlob([System.Drawing.Bitmap]$Bitmap) {
    $w = $Bitmap.Width
    $h = $Bitmap.Height
    $rect = New-Object System.Drawing.Rectangle(0, 0, $w, $h)
    $data = $Bitmap.LockBits($rect, $LockRead, $PixelFmt)
    $stride = $data.Stride
    $pixels = New-Object byte[] ($stride * $h)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $pixels, 0, $pixels.Length)
    $Bitmap.UnlockBits($data)

    $maskStride = [int]([math]::Ceiling($w / 32.0) * 4)
    $maskSize = $maskStride * $h

    # BITMAPINFOHEADER，高度写两倍（XOR 位图 + AND 掩码）
    $header = New-Object byte[] 40
    [Array]::Copy([BitConverter]::GetBytes([uint32]40), 0, $header, 0, 4)
    [Array]::Copy([BitConverter]::GetBytes([int32]$w), 0, $header, 4, 4)
    [Array]::Copy([BitConverter]::GetBytes([int32]($h * 2)), 0, $header, 8, 4)
    [Array]::Copy([BitConverter]::GetBytes([uint16]1), 0, $header, 12, 2)
    [Array]::Copy([BitConverter]::GetBytes([uint16]32), 0, $header, 14, 2)
    [Array]::Copy([BitConverter]::GetBytes([uint32]0), 0, $header, 16, 4)
    [Array]::Copy([BitConverter]::GetBytes([uint32]($w * $h * 4 + $maskSize)), 0, $header, 20, 4)

    $blob = New-Object byte[] (40 + $w * $h * 4 + $maskSize)
    [Array]::Copy($header, 0, $blob, 0, 40)
    $pos = 40
    for ($y = $h - 1; $y -ge 0; $y--) {
        [Array]::Copy($pixels, $y * $stride, $blob, $pos, $w * 4)
        $pos += $w * 4
    }
    # AND 掩码全 0，不透明由 alpha 决定
    return $blob
}

# 一张 512 的 PNG → 多尺寸 ICO。
function Write-Ico([string]$PngPath, [string]$IcoPath) {
    $sizes = 16, 24, 32, 48, 64, 128, 256
    $baseImage = New-Object System.Drawing.Bitmap($PngPath)
    $blobs = @()
    foreach ($size in $sizes) {
        $scaled = Get-ScaledBitmap $baseImage $size
        if ($size -ge 256) {
            $ms = New-Object System.IO.MemoryStream
            $scaled.Save($ms, $PngFormat)
            $blobs += , ([byte[]]$ms.ToArray())
            $ms.Dispose()
        } else {
            $blobs += , ([byte[]](Get-DibBlob $scaled))
        }
        $scaled.Dispose()
    }
    $baseImage.Dispose()

    $ms = New-Object System.IO.MemoryStream
    # ICONDIR
    $ms.Write([BitConverter]::GetBytes([uint16]0), 0, 2)
    $ms.Write([BitConverter]::GetBytes([uint16]1), 0, 2)
    $ms.Write([BitConverter]::GetBytes([uint16]$sizes.Count), 0, 2)
    # ICONDIRENTRY × n
    $offset = 6 + 16 * $sizes.Count
    for ($i = 0; $i -lt $sizes.Count; $i++) {
        $size = $sizes[$i]
        $dim = if ($size -ge 256) { [byte]0 } else { [byte]$size }
        $entry = New-Object byte[] 16
        $entry[0] = $dim
        $entry[1] = $dim
        $entry[2] = 0
        $entry[3] = 0
        [Array]::Copy([BitConverter]::GetBytes([uint16]1), 0, $entry, 4, 2)
        [Array]::Copy([BitConverter]::GetBytes([uint16]32), 0, $entry, 6, 2)
        [Array]::Copy([BitConverter]::GetBytes([uint32]$blobs[$i].Length), 0, $entry, 8, 4)
        [Array]::Copy([BitConverter]::GetBytes([uint32]$offset), 0, $entry, 12, 4)
        $ms.Write($entry, 0, 16)
        $offset += $blobs[$i].Length
    }
    foreach ($blob in $blobs) { $ms.Write($blob, 0, $blob.Length) }
    [System.IO.File]::WriteAllBytes($IcoPath, $ms.ToArray())
    $ms.Dispose()
    "wrote $IcoPath ($((Get-Item $IcoPath).Length) bytes)"
}

$sourcePath = (Resolve-Path $Source).Path
$original = New-Object System.Drawing.Bitmap($sourcePath)
$trimmed = Get-Trimmed $original 6

$iconPng = Join-Path $OutDir 'icon.png'
$final = Get-ScaledBitmap $trimmed 512
$final.Save($iconPng, $PngFormat)
"wrote $iconPng"

# Debug 变体：同一张 512 底图换橙色底，窗口图标签走它。
$debugPng = Join-Path $OutDir 'icon-debug.png'
$debugFinal = Get-ScaledBitmap $final 512
Get-OrangeVariant $debugFinal
$debugFinal.Save($debugPng, $PngFormat)
"wrote $debugPng"

$debugFinal.Dispose()
$final.Dispose()
if (-not [object]::ReferenceEquals($trimmed, $original)) { $trimmed.Dispose() }
$original.Dispose()

Write-Ico $iconPng (Join-Path $OutDir 'app.ico')
Write-Ico $debugPng (Join-Path $OutDir 'app-debug.ico')
