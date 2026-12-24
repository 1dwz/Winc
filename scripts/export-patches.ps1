# 把 upstream-src 里 patched 分支上超出 upstream 的提交导出成 patches/*.patch。
#
# 用法（在仓库根目录）：
#   pwsh -File scripts/export-patches.ps1
#
# 什么时候用：在 upstream-src/ 里解完冲突并 git am --continue，或在 upstream-src/ 里改了代码并提交到
# patched 分支之后。导出会把旧的 patches/*.patch 整个替换掉（文件名按序 0001-…），补丁集以这里为准。
param(
    [string]$SourceDir = 'upstream-src',
    [string]$PatchesDir = 'patches'
)

$ErrorActionPreference = 'Stop'

$main = (Get-Location).Path
$src = Join-Path $main $SourceDir
if (-not (Test-Path (Join-Path $src '.git'))) {
    Write-Error "找不到 $SourceDir（先跑 pwsh -File scripts/sync-upstream.ps1）"
    exit 1
}
$dirty = git -C $src status --porcelain
if ($dirty) {
    Write-Error "$SourceDir 有未提交的改动：先 git -C $SourceDir add -A && git -C $SourceDir commit"
    exit 1
}

$count = (git -C $src rev-list --count upstream..patched | Out-String).Trim()
if ([int]$count -eq 0) {
    Write-Error 'patched 分支没有超出 upstream 的提交，没有可导出的补丁'
    exit 1
}

New-Item -ItemType Directory -Force $PatchesDir | Out-Null
$target = (Resolve-Path $PatchesDir).Path
Get-ChildItem $target -Filter *.patch | Remove-Item -Force

git -C $src format-patch --no-signature -o $target upstream..patched
if ($LASTEXITCODE -ne 0) {
    Write-Error 'git format-patch 失败'
    exit 1
}
$written = (Get-ChildItem $target -Filter *.patch | Measure-Object).Count
Write-Host "已导出 $written 个补丁到 $PatchesDir/（upstream..patched 共 $count 个提交）"
