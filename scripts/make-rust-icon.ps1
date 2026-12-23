# 生成 Rust 类型图标 assets/icons/rust.png（64×64）。
#
# 样式跟其它类型图标一致：圆角方形底色 + 白色字形。Rust 用砖橙色渐变底，
# 白色齿轮圈住字母 R。先在 256×256 上画，再双三次缩到 64×64，
# 小尺寸下边缘更干净。纯 PowerShell + System.Drawing，不依赖第三方图像库。

param(
    [string]$Out = "$PSScriptRoot\..\assets\icons\rust.png"
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$PngFormat = [System.Drawing.Imaging.ImageFormat]::Png
$PixelFmt = [System.Drawing.Imaging.PixelFormat]::Format32bppArgb

$master = New-Object System.Drawing.Bitmap(256, 256, $PixelFmt)
$g = [System.Drawing.Graphics]::FromImage($master)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g.Clear([System.Drawing.Color]::Transparent)

# 圆角方形底：跟 dotnet 图标一样的竖向渐变，上浅下深。
$box = New-Object System.Drawing.RectangleF(6, 6, 244, 244)
$radius = 46
$diameter = $radius * 2
$base = New-Object System.Drawing.Drawing2D.GraphicsPath
$base.AddArc($box.X, $box.Y, $diameter, $diameter, 180, 90)
$base.AddArc($box.Right - $diameter, $box.Y, $diameter, $diameter, 270, 90)
$base.AddArc($box.Right - $diameter, $box.Bottom - $diameter, $diameter, $diameter, 0, 90)
$base.AddArc($box.X, $box.Bottom - $diameter, $diameter, $diameter, 90, 90)
$base.CloseFigure()
$fill = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    $box,
    [System.Drawing.Color]::FromArgb(255, 214, 80, 48),
    [System.Drawing.Color]::FromArgb(255, 160, 43, 22),
    90.0
)
$g.FillPath($fill, $base)

# 齿轮：外轮廓一条多边形，中间挖一个圆孔（Alternate 填充即挖空），白色。
$gear = New-Object System.Drawing.Drawing2D.GraphicsPath
$gear.FillMode = [System.Drawing.Drawing2D.FillMode]::Alternate
$cx = 128.0
$cy = 128.0
$teeth = 9
$outer = 97.0
$root = 82.0
$steps = $teeth * 4
$points = New-Object 'System.Collections.Generic.List[System.Drawing.PointF]'
for ($i = 0; $i -lt $steps; $i++) {
    $angle = ($i * 2 * [math]::PI / $steps) - [math]::PI / 2
    $r = if (($i % 4) -lt 2) { $outer } else { $root }
    $points.Add([System.Drawing.PointF]::new(
        [float]($cx + $r * [math]::Cos($angle)),
        [float]($cy + $r * [math]::Sin($angle))
    ))
}
$gear.AddPolygon($points.ToArray())
$gear.AddEllipse($cx - 58, $cy - 58, 116, 116)
$white = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::White)
$g.FillPath($white, $gear)

# 圆孔里的 R：字号控制在孔径 116 以内，缩到 64 后仍看得出是字母。
$font = New-Object System.Drawing.Font(
    'Segoe UI',
    84,
    [System.Drawing.FontStyle]::Bold,
    [System.Drawing.GraphicsUnit]::Pixel
)
$format = New-Object System.Drawing.StringFormat
$format.Alignment = [System.Drawing.StringAlignment]::Center
$format.LineAlignment = [System.Drawing.StringAlignment]::Center
$textBox = New-Object System.Drawing.RectangleF(0, -4, 256, 256)
$g.DrawString('R', $font, $white, $textBox, $format)

# 缩到 64×64，保留透明边。
$small = New-Object System.Drawing.Bitmap(64, 64, $PixelFmt)
$g2 = [System.Drawing.Graphics]::FromImage($small)
$g2.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g2.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g2.Clear([System.Drawing.Color]::Transparent)
$g2.DrawImage($master, 0, 0, 64, 64)

$small.Save($Out, $PngFormat)
$g2.Dispose()
$small.Dispose()
$g.Dispose()
$master.Dispose()
$font.Dispose()
"wrote $Out"
