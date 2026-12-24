# 把上游最新源码装进 upstream-src/，并在上面逐个打 patches/*.patch（补丁集模式）。
#
# 用法（在仓库根目录）：
#   pwsh -File scripts/sync-upstream.ps1
#
# 做什么：
#   1. git fetch 上游（默认 upstream/dev）
#   2. 在 upstream-src/（自己的 git 仓库，已进 .gitignore）里把分支 upstream 指向本次拉到的提交
#   3. checkout -B patched upstream，然后按文件名顺序 git am --3way 每个 patches/*.patch
#   4. 全部打上后，upstream-src/ 的工作树就是「最新上游 + 本 fork 的补丁」
#
# 冲突时脚本停下并留好现场：在 upstream-src/ 里解冲突 → git add -A → git am --continue →
# pwsh -File scripts/export-patches.ps1（把解完的补丁写回 patches/）→ 重跑本脚本把剩余补丁打完。
param(
    [string]$Remote = 'upstream',
    [string]$UpstreamBranch = 'dev',
    [string]$SourceDir = 'upstream-src',
    [string]$PatchesDir = 'patches'
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path .git)) {
    Write-Error '请在仓库根目录运行'
    exit 1
}
if (-not (Test-Path $PatchesDir)) {
    Write-Error "找不到补丁目录 $PatchesDir"
    exit 1
}
$patches = @(Get-ChildItem $PatchesDir -Filter *.patch | Sort-Object Name)
if ($patches.Count -eq 0) {
    Write-Error "$PatchesDir 里没有 .patch 文件"
    exit 1
}

$main = (Get-Location).Path
git fetch $Remote $UpstreamBranch
if ($LASTEXITCODE -ne 0) {
    Write-Error "git fetch $Remote $UpstreamBranch 失败（需要网络与 remote $Remote）"
    exit 1
}
$base = (git rev-parse "$Remote/$UpstreamBranch").Trim()
Write-Host "上游 $Remote/$UpstreamBranch = $base"

$src = Join-Path $main $SourceDir
if (Test-Path $src) {
    if (-not (Test-Path (Join-Path $src '.git'))) {
        Write-Error "$SourceDir 已存在但不是 git 仓库，先自行处理"
        exit 1
    }
    $dirty = git -C $src status --porcelain
    if ($dirty) {
        Write-Error "$SourceDir 有未提交的改动：先 git -C $SourceDir add -A && git -C $SourceDir commit，或丢弃"
        exit 1
    }
} else {
    git init -b patched $src | Out-Null
    # 机器上 git 的系统配置是 core.autocrlf=true，会把检出改成 CRLF；本仓库要 LF。
    git -C $src config core.autocrlf false
}

# git am 需要 committer 身份
if (-not (git -C $src config user.email)) {
    git -C $src config user.email 'winc-patches@localhost'
    git -C $src config user.name 'winc patches'
}

git -C $src fetch $main "+refs/remotes/$Remote/$UpstreamBranch`:refs/heads/upstream" --force
if ($LASTEXITCODE -ne 0) {
    Write-Error "把 $Remote/$UpstreamBranch 抓到 $SourceDir 的 upstream 分支失败"
    exit 1
}
$old = (git -C $src rev-list --count upstream..patched 2>$null | Out-String).Trim()
if ([int]$old -gt 0) {
    Write-Host "注意：旧的 patched 上有 $old 个提交，会被 $PatchesDir 里的补丁取代（未导出的改动请先跑 export-patches.ps1）"
}
git -C $src checkout -B patched upstream 2>&1 | Out-Null
if ($LASTEXITCODE -ne 0) {
    Write-Error "checkout patched 失败"
    exit 1
}

$applied = 0
foreach ($patch in $patches) {
    $out = git -C $src am --3way --whitespace=nowarn $patch.FullName 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) {
        Write-Host ''
        Write-Host "补丁 $($patch.Name) 与上游冲突，已停在 $SourceDir：" -ForegroundColor Yellow
        Write-Host '  1) 在 upstream-src/ 里解决冲突（文件里带冲突标记）'
        Write-Host '  2) git -C upstream-src add -A && git -C upstream-src am --continue'
        Write-Host '  3) pwsh -File scripts/export-patches.ps1   # 把解完的提交写回 patches/'
        Write-Host '  4) 重跑本脚本                              # 剩余补丁接着打'
        exit 1
    }
    $applied++
}

$head = (git -C $src rev-parse --short patched).Trim()
Write-Host "完成：$applied/$($patches.Count) 个补丁已打到 $base，分支 patched = $head"
Write-Host "源码在 $SourceDir/（upstream-src/patched = 上游 + patches/）"
