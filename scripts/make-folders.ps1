# 生成分组行的两张 64x64 图标：合上的文件夹 / 打开的文件夹。
#
# 只用「琥珀圆角底 + 白色剪影」这一个套路，和 android/flutter/dotnet/unknown 保持一致。
# 两张图在 18 逻辑像素下的区分靠轮廓走向而不是细节：
#   合上 —— 横着一条缝（盖子水平压住）；
#   打开 —— 盖子右端上扬约 20°，留出左侧三角缺口。
#
# 用法：pwsh -File scripts\make-folders.ps1

Add-Type -AssemblyName System.Drawing.Common

$out = Join-Path $PSScriptRoot '..\assets\icons'
$out = [System.IO.Path]::GetFullPath($out)
New-Item -ItemType Directory -Force $out | Out-Null

function New-RoundPath([double]$x, [double]$y, [double]$w, [double]$h, [double]$r) {
    $p = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d = $r * 2
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

function New-Folder([string]$name, [bool]$open) {
    $bmp = [System.Drawing.Bitmap]::new(64, 64, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)

    # 底：琥珀方块，圆角 14
    $g.FillPath(
        [System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(255, 240, 180, 41)),
        (New-RoundPath 0 0 64 64 14)
    )

    # 纯白剪影：靠轮廓而不是内部层次表达状态，缩到 18 逻辑像素也分得开
    $front = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::White)
    if ($open) {
        # 主体与合上时等宽，只在右上角加一块斜着翘起来的盖板
        $body = [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(14, 20),
            [System.Drawing.PointF]::new(30, 20),
            [System.Drawing.PointF]::new(30, 25),
            [System.Drawing.PointF]::new(50, 25),
            [System.Drawing.PointF]::new(50, 44),
            [System.Drawing.PointF]::new(14, 44)
        )
        $g.FillPolygon($front, $body)
        # 整体轮廓从「方块」变成「方块 + 翘角」
        $lid = [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(47, 26),
            [System.Drawing.PointF]::new(58, 14),
            [System.Drawing.PointF]::new(58, 21),
            [System.Drawing.PointF]::new(47, 33)
        )
        $g.FillPolygon($front, $lid)
    } else {
        $body = [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(14, 20),
            [System.Drawing.PointF]::new(30, 20),
            [System.Drawing.PointF]::new(30, 25),
            [System.Drawing.PointF]::new(50, 25),
            [System.Drawing.PointF]::new(50, 44),
            [System.Drawing.PointF]::new(14, 44)
        )
        $g.FillPolygon($front, $body)
    }

    $g.Dispose()
    $bmp.Save((Join-Path $out $name), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    "{0}  ({1} B)" -f $name, (Get-Item (Join-Path $out $name)).Length
}

New-Folder 'folder-closed.png' $false
New-Folder 'folder-open.png' $true

# 预览拼版：64 / 24 / 16 三档，确认小尺寸下分得开
$names = @('folder-closed.png', 'folder-open.png')
$bmp = [System.Drawing.Bitmap]::new(420, 130)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.Clear([System.Drawing.Color]::FromArgb(255, 250, 250, 250))
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$y = 8
foreach ($n in $names) {
    $src = [System.Drawing.Image]::FromFile((Join-Path $out $n))
    $x = 8
    foreach ($s in @(64, 24, 18, 16)) {
        $g.DrawImage($src, $x, $y, $s, $s)
        $x += $s + 12
    }
    $src.Dispose()
    $y += 64
}
$g.Dispose()
$preview = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\target\folders-preview.png'))
$bmp.Save($preview, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
"preview -> $preview"
