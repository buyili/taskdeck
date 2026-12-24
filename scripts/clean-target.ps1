#!/usr/bin/env pwsh
<#
.SYNOPSIS
  清理 target\ 里越积越多的构建暂存目录，保留最近一次构建的可复用缓存。

.DESCRIPTION
  cargo 每次构建都会在 target\<profile>\build\<包名>\<哈希>\ 下新开一份暂存目录，
  把 exe 和 pdb 复制进去（debug 下单个 taskdeck.pdb 就有 100 MB 出头）。
  源码一改指纹就变，旧哈希目录再也不会被复用，只占空间：
  一天下来几十个目录、几个 GB，而 target\debug 本身其实只有一个可用版本。

  本脚本按「保留最新 N 个」的规则删掉历史暂存目录，不动最新那份，
  所以删完仍然可以增量编译，只是对应那一步（链接 / 构建脚本）可能重跑一次。

.PARAMETER Keep
  每个包保留最新的几个哈希目录，默认 1。给 0 表示一个不留。

.PARAMETER Incremental
  连 target\<profile>\incremental 一起删。代价只是下次首编变慢，不影响正确性。

.PARAMETER All
  整个删掉 target\（等价 cargo clean）。换机器、换工具链、发版前想完全重来用这个。

.PARAMETER DryRun
  只统计和打印将删什么，一个文件都不动。第一次跑建议先来一遍。

.PARAMETER Force
  检测到 cargo / rustc 正在跑时默认拒绝执行，加这个强制继续（不推荐，文件可能被占用）。

.EXAMPLE
  pwsh -File scripts\clean-target.ps1 -DryRun
  先看看能省多少。

.EXAMPLE
  pwsh -File scripts\clean-target.ps1
  删掉历史暂存目录，保留最新 1 个。

.EXAMPLE
  pwsh -File scripts\clean-target.ps1 -Incremental
  顺手把增量缓存也清掉。

.EXAMPLE
  pwsh -File scripts\clean-target.ps1 -All
  整个 target 清空。
#>
param(
    [int]$Keep = 1,
    [switch]$Incremental,
    [switch]$All,
    [switch]$DryRun,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'

$Root = Split-Path -Parent $PSScriptRoot
$Target = Join-Path $Root 'target'

if (-not (Test-Path -LiteralPath $Target)) {
    Write-Host "没有 target\ 目录，不用清理：$Target"
    exit 0
}

if ($Keep -lt 0) {
    throw "-Keep 不能是负数"
}

$script:Freed = 0L

function Get-TreeSize {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return 0L }
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -File -Force -ErrorAction SilentlyContinue |
            Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return 0L }
    return [long]$sum
}

function Format-Size {
    param([long]$Bytes)
    if ($Bytes -ge 1GB) { return ('{0:N2} GB' -f ($Bytes / 1GB)) }
    return ('{0:N1} MB' -f ($Bytes / 1MB))
}

function Remove-Tree {
    param([string]$Path, [string]$Label)

    $size = Get-TreeSize -Path $Path
    if ($DryRun) {
        Write-Host ("  [dry-run] {0}  ({1})" -f $Label, (Format-Size $size))
        $script:Freed += $size
        return
    }

    try {
        Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Stop
        Write-Host ("  删除 {0}  ({1})" -f $Label, (Format-Size $size))
        $script:Freed += $size
    } catch {
        Write-Warning ("删不掉 {0}：{1}（可能有进程占用，先关掉从 target 启动的程序）" -f $Label, $_.Exception.Message)
    }
}

# 构建中删文件会留下半套状态，宁可不动
$busy = Get-Process -ErrorAction SilentlyContinue |
        Where-Object { $_.ProcessName -match '^(cargo|rustc|link|cl|rc)$' }
if ($busy -and -not $Force) {
    $names = ($busy | Select-Object -ExpandProperty ProcessName -Unique) -join ', '
    Write-Warning "检测到构建进程在跑（$names），先等它结束；确认要硬删请加 -Force。"
    exit 1
}

Write-Host ("target: {0}" -f $Target)
if ($DryRun) { Write-Host '模式: dry-run，只统计不删除' -ForegroundColor Yellow }

if ($All) {
    Write-Host ''
    Write-Host '清空整个 target\（等价 cargo clean）：'
    Remove-Tree -Path $Target -Label 'target\'
} else {
    # 每个 profile 目录（debug / release / 自定义 CARGO_TARGET_DIR 交叉产物）分开处理
    $profiles = Get-ChildItem -LiteralPath $Target -Directory -Force -ErrorAction SilentlyContinue |
                Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'build') }

    foreach ($profile in $profiles) {
        $buildRoot = Join-Path $profile.FullName 'build'
        Write-Host ''
        Write-Host ("[{0}]" -f $profile.Name)

        foreach ($pkg in Get-ChildItem -LiteralPath $buildRoot -Directory -Force -ErrorAction SilentlyContinue) {
            $hashDirs = @(Get-ChildItem -LiteralPath $pkg.FullName -Directory -Force -ErrorAction SilentlyContinue |
                          Sort-Object LastWriteTime -Descending)

            if ($hashDirs.Count -le $Keep) {
                Write-Host ("  {0}: {1} 个暂存目录，不用清" -f $pkg.Name, $hashDirs.Count)
                continue
            }

            $stale = @($hashDirs | Select-Object -Skip $Keep)
            Write-Host ("  {0}: 共 {1} 个，保留 {2}，删 {3}" -f $pkg.Name, $hashDirs.Count, $Keep, $stale.Count)

            foreach ($dir in $stale) {
                Remove-Tree -Path $dir.FullName -Label (Join-Path $pkg.Name $dir.Name)
            }
        }

        if ($Incremental) {
            $inc = Join-Path $profile.FullName 'incremental'
            if (Test-Path -LiteralPath $inc) {
                Remove-Tree -Path $inc -Label (Join-Path $profile.Name 'incremental')
            }
        }
    }
}

$rest = Get-TreeSize -Path $Target
Write-Host ''
Write-Host ("{0}：{1}，清理后 target 剩 {2}" -f ($(if ($DryRun) { '可释放' } else { '已释放' })), (Format-Size $script:Freed), (Format-Size $rest)) -ForegroundColor Green
