# 把自定义分支 rebase 到上游的最新 dev 上，并把结果推回自己的 fork。
#
# 用法（在仓库根目录）：
#   pwsh -File scripts/upstream-rebase.ps1          # fetch + rebase，不推送
#   pwsh -File scripts/upstream-rebase.ps1 -Push    # 成功后 force-with-lease 推回 origin
#
# 冲突时脚本会停下并说明下一步：解决冲突 → git add → git rebase --continue。
param(
    [string]$Remote = 'upstream',
    [string]$UpstreamBranch = 'dev',
    [switch]$Push
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path .git)) {
    Write-Error '请在仓库根目录运行'
    exit 1
}

$branch = (git rev-parse --abbrev-ref HEAD).Trim()
if ($branch -eq $UpstreamBranch -or $branch -eq 'main') {
    Write-Error "当前分支是 $branch，这不是自定义分支"
    exit 1
}

$dirty = git status --porcelain
if ($dirty) {
    Write-Error '工作区有未提交的改动，先提交或 git stash'
    exit 1
}

git fetch $Remote
if ($LASTEXITCODE -ne 0) {
    Write-Error "git fetch $Remote 失败"
    exit 1
}

$behind = (git rev-list --count "HEAD..$Remote/$UpstreamBranch").Trim()
$ahead = (git rev-list --count "$Remote/$UpstreamBranch..HEAD").Trim()
Write-Host "分支 $branch：上游 $Remote/$UpstreamBranch 多出 $behind 个提交，本地自定义提交 $ahead 个"

$backup = "backup/$branch-$(Get-Date -Format yyyyMMdd-HHmmss)"
git branch $backup
Write-Host "已把当前提交记为 $backup（rebase 失败时可 git reset --hard $backup）"

git rebase "$Remote/$UpstreamBranch"
if ($LASTEXITCODE -ne 0) {
    Write-Host 'rebase 停在冲突处：'
    Write-Host '  1) 解决冲突后：git add <文件> && git rebase --continue（或 git rebase --skip 跳过某个提交）'
    Write-Host "  2) 想放弃并回到原样：git rebase --abort && git reset --hard $backup"
    exit 1
}
Write-Host "rebase 完成：$ahead 个自定义提交现在位于 $Remote/$UpstreamBranch 之上"

if ($Push) {
    git push --force-with-lease origin $branch
    if ($LASTEXITCODE -ne 0) {
        Write-Warning '推送失败：先确认 origin 指向你的 fork，并已登录（GH_TOKEN）'
        exit 1
    }
}
