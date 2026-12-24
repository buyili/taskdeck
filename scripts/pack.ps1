#!/usr/bin/env pwsh
<#
.SYNOPSIS
  出 TaskDeck 的两个发布产物：绿色 zip 与 NSIS 安装包，统一放进 dist\。

.DESCRIPTION
  产物只有两种：
    - TaskDeck-<版本>-x64.zip         绿色版，解压即用（含 exe、图标、README）
    - TaskDeck-<版本>-x64-setup.exe   NSIS 安装包（packaging\windows\installer.nsi）

  版本号只认 Cargo.toml 顶部 [package] 的 version。每个产物旁边写一份 .sha256。

.PARAMETER SkipBuild
  跳过 cargo build --release，直接用 target\release\taskdeck.exe。

.PARAMETER SkipInstaller
  只出绿色 zip，不调 makensis（没装 NSIS 时用）。

.PARAMETER Nsis
  makensis.exe 的路径。不给时依次找 PATH、Program Files\NSIS、%USERPROFILE%\.nsis。

.EXAMPLE
  pwsh -File scripts\pack.ps1
  pwsh -File scripts\pack.ps1 -SkipBuild -SkipInstaller
#>
param(
    [switch]$SkipBuild,
    [switch]$SkipInstaller,
    [string]$Nsis
)

$ErrorActionPreference = 'Stop'

# 把 0.1.0 补成 VIProductVersion 要的四段数字，预发布后缀按 0 处理
function Get-FourPartVersion {
    param([string]$Version)
    $nums = @()
    foreach ($p in @($Version -split '\.')) {
        if ($p -match '^(\d+)') { $nums += $Matches[1] } else { $nums += '0' }
        if ($nums.Count -eq 4) { break }
    }
    while ($nums.Count -lt 4) { $nums += '0' }
    return ($nums -join '.')
}

# 依次找 makensis：显式传入 > PATH > 常见安装位置
function Find-Makensis {
    param([string]$Hint)
    if ($Hint) {
        if (-not (Test-Path $Hint)) { throw "-Nsis 指向的路径不存在：$Hint" }
        return (Get-Item $Hint).FullName
    }
    $cmd = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $candidates = @()
    if (${env:ProgramFiles(x86)}) { $candidates += (Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe') }
    if ($env:ProgramFiles) { $candidates += (Join-Path $env:ProgramFiles 'NSIS\makensis.exe') }
    $candidates += (Join-Path $env:USERPROFILE '.nsis\makensis.exe')
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    return $null
}

function Write-Checksum {
    param([string]$File, [string]$Name)
    $hash = (Get-FileHash $File -Algorithm SHA256).Hash.ToLower()
    Set-Content -Path "$File.sha256" -Value "$hash *$Name" -NoNewline
}

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    # 1. 版本号
    $cargo = Get-Content "Cargo.toml" -Raw
    if ($cargo -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw "Cargo.toml 里没找到 version" }
    $version = $Matches[1]
    Write-Host "TaskDeck $version" -ForegroundColor Cyan

    # 2. 图标产物（缺了就现生成，避免 exe 没图标）
    #    Release / Debug 各一套：安装包只用 release 那套，但 debug 那套跟着一起生成，
    #    免得 cargo build 时 build.rs 找不到 app-debug.ico。
    $iconFiles = 'assets\app.ico', 'assets\icon.png', 'assets\app-debug.ico', 'assets\icon-debug.png'
    if ($iconFiles | Where-Object { -not (Test-Path $_) }) {
        Write-Host "生成图标产物…" -ForegroundColor DarkGray
        & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'make-icon.ps1')
        if ($LASTEXITCODE -ne 0) { throw "生成图标失败（$LASTEXITCODE）" }
    }

    # 3. 构建
    if ($SkipBuild) {
        Write-Host "跳过构建（-SkipBuild）" -ForegroundColor DarkGray
    } else {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build 失败（$LASTEXITCODE）" }
    }
    $exe = (Resolve-Path 'target\release\taskdeck.exe').Path

    # 4. 绿色版目录 + zip
    $out = Join-Path $root 'dist'
    if (-not (Test-Path $out)) { New-Item -ItemType Directory $out | Out-Null }
    $greenName = "TaskDeck-$version"
    $green = Join-Path $out $greenName
    if (Test-Path $green) { Remove-Item $green -Recurse -Force }
    New-Item -ItemType Directory $green | Out-Null
    Copy-Item $exe (Join-Path $green 'taskdeck.exe')
    Copy-Item 'assets\app.ico' (Join-Path $green 'app.ico')
    Copy-Item 'README.md' (Join-Path $green 'README.md')

    $zipName = "TaskDeck-$version-x64.zip"
    $zipPath = Join-Path $out $zipName
    if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
    Compress-Archive -Path (Join-Path $green '*') -DestinationPath $zipPath -CompressionLevel Optimal
    Write-Checksum $zipPath $zipName
    Write-Host "绿色版 $zipName" -ForegroundColor Green

    # 5. NSIS 安装包
    if ($SkipInstaller) {
        Write-Host "跳过 setup.exe（-SkipInstaller）" -ForegroundColor DarkGray
    } else {
        $makensis = Find-Makensis -Hint $Nsis
        if (-not $makensis) {
            Write-Warning @"
没找到 makensis.exe，跳过 setup.exe。装 NSIS 3 后可重跑：
  winget install --id NSIS.NSIS -e
  pwsh -File scripts\pack.ps1 -SkipBuild
也可以用 -Nsis 指定 makensis.exe 的路径，或 -SkipInstaller 明确跳过。
"@
        } else {
            $setupName = "TaskDeck-$version-x64-setup.exe"
            $setupPath = Join-Path $out $setupName
            if (Test-Path $setupPath) { Remove-Item $setupPath -Force }

            # 安装包装的是绿色版里的同一个 exe，保证两边二进制一致
            & $makensis /V2 /NOCD `
                "/DVERSION=$version" `
                "/DVER4=$(Get-FourPartVersion $version)" `
                "/DAPPEXE=$(Join-Path $green 'taskdeck.exe')" `
                "/DOUTNAME=$setupPath" `
                "/DICON=$((Resolve-Path 'assets\app.ico').Path)" `
                ((Resolve-Path 'packaging\windows\installer.nsi').Path)
            if ($LASTEXITCODE -ne 0) { throw "makensis 失败（$LASTEXITCODE）" }
            if (-not (Test-Path $setupPath)) { throw "makensis 说成功了，但 $setupPath 不存在" }

            Write-Checksum $setupPath $setupName
            Write-Host "安装包 $setupName" -ForegroundColor Green
        }
    }

    # 6. 汇总
    Write-Host ""
    Write-Host "版本 $version 打包完成：" -ForegroundColor Green
    Get-ChildItem $out -File | Where-Object { $_.Name -like "*$version*" } | ForEach-Object {
        $size = if ($_.Name.EndsWith('.sha256')) { '' } else { '{0:N1} MB' -f ($_.Length / 1MB) }
        '  {0,-40} {1}' -f $_.Name, $size
    }
    '  {0,-40} {1}' -f "$greenName\", '绿色版目录'
} finally {
    Pop-Location
}
