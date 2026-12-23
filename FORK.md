# 自定义分支：AutoHotkey 支持（fork 工作流）

本仓库是 [DEEIX-AI/Winc](https://github.com/DEEIX-AI/Winc) 的 fork。自定义改动只放在 `ahk-support`
分支上，**只通过 rebase 跟随上游**（不 merge 上游，历史保持线性，方便直接向上游提 PR）。

## 分支与 remote

| remote | 指向 | 用途 |
| --- | --- | --- |
| `upstream` | `https://github.com/DEEIX-AI/Winc.git` | 上游，只读：拉 `dev`、`main` |
| `origin` | 自己的 fork | 推 `ahk-support`，在 fork 上跑 GitHub Actions 构建 |

- 基线分支是上游的 `dev`（上游的发布流向是 `dev` → `main`，功能都先进 `dev`）。
- `ahk-support` 上的每个提交都只做一件事，便于 rebase 时单独取舍或改写。

## 自定义提交

| 提交 | 内容 | 主要文件 |
| --- | --- | --- |
| `feat(syntax): add AutoHotkey language highlighting` | 新增 `autohotkey` 语言（`.ahk` / `.ah2` / `.ahk2`）、limn `ahk` 着色、图标与高亮快照 | `crates/winc-syntax/languages/autohotkey.syntax`、`languages/order.txt`、`src/lang/generated*`、`languages/tests/autohotkey/`、`crates/winc-theme/src/kinds.rs` |
| `feat(lsp): add AutoHotkey v2 language server support` | 接入 thqby/vscode-autohotkey2-lsp：补全、诊断（语法检查）、悬停等；找不到时的安装提示 | `crates/winc-lsp/src/{server,lib}.rs`、`crates/winc-editor/src/tools/shell/lsp.rs`、`.../lsp/autohotkey.rs`、`crates/winc-config/src/files.rs`、`locales/*/lsp.ftl` |
| `feat: remove the in-app update mechanism` | 删掉应用自更新（检查、下载、安装、Sparkle、状态栏提示、设置页、`update.autoCheck` 配置项）；插件更新保留 | `crates/winc-app/src/updates*`（删除）、`macos/updates.rs`（删除）、`winc-app` 的设置/状态栏/winc.rs、`winc-layout/src/settings/*`、`winc-config/src/config*`、`locales/*/{settings,workspace}.ftl` |
| `build: add the cloud build workflow` | GitHub Actions 云端编译 Windows 可执行文件 | `.github/workflows/ahk-build.yml` |
| `docs: document the fork workflow` | 本文件与 rebase 脚本 | `FORK.md`、`scripts/upstream-rebase.ps1` |

## 跟随上游

```powershell
# 在仓库根目录：fetch upstream、记录备份分支、rebase 到 upstream/dev
pwsh -File scripts/upstream-rebase.ps1

# rebase 干净且要推回 fork 时加 -Push（force-with-lease）
pwsh -File scripts/upstream-rebase.ps1 -Push
```

手工等价命令：

```powershell
git fetch upstream
git branch backup/ahk-support-<时间>          # 出问题时可 git reset --hard 回去
git rebase upstream/dev
git push --force-with-lease origin ahk-support
```

### 冲突时

仓库已开启 `rerere`（`rerere.enabled`、`rerere.autoupdate`）、`merge.conflictStyle=zdiff3`、
`pull.rebase=true`，同一种冲突解决一次之后会被记住。

1. `git status` 看冲突文件 → 编辑 → `git add <文件>` → `git rebase --continue`。
2. 想放弃：`git rebase --abort`，再 `git reset --hard backup/ahk-support-<时间>`。
3. 预计容易冲突的是「移除更新机制」那个提交：上游若改了同一批设置页 / 状态栏 / i18n 文件，
   通常取上游新逻辑再删掉更新相关部分即可。语法、LSP、workflow、本文档这几处上游很少碰。

rebase 完成后在云端验证（见下）：`Format` 与 `Build` 两个 job 就是回归测试。

## 云端编译（GitHub Actions）

本机不编译，用 fork 上的 `.github/workflows/ahk-build.yml`（`workflow_dispatch` 手动触发）：

```powershell
$env:GH_TOKEN = $env:GITHUB_PAT
gh workflow run ahk-build.yml -R <owner>/Winc --ref ahk-support -f profile=release
gh run watch -R <owner>/Winc <run-id> --exit-status
gh run download -R <owner>/Winc <run-id> -n winc-windows-x64-release -D ..\cloudbuild-downloads\winc
```

产物：`winc.exe`、`winc-pty.exe`（`debug` 配置产物带 `-debug` 后缀的 artifact 名）。

- 工具链由 `rust-toolchain.toml` 决定（`rustup toolchain install` 安装）；依赖缓存由
  `Swatinem/rust-cache@v2` 恢复，第二次跑明显更快。
- 不需要上游的 release 密钥：不上传发布包、不签名，只出可执行文件。
- 不要把上游的 `ci.yml` / `release*.yml` 当成本 fork 的构建入口：前者只在 `dev`/PR 触发，
  后者依赖 release environment 的私钥。
- **fork 的 `dev` 上多一个只含 `ahk-build.yml` 的提交**：`workflow_dispatch` 只认默认分支上已注册的
  workflow，而 `ahk-build.yml` 在 `ahk-support` 上。这个提交是用 Contents API 写进 fork 的 `dev` 的
  （顺带让 `actions/workflows` 列出全部 workflow）。`ahk-support` 的内容没有被改；
  如果以后在 fork 上重建仓库或删了这个文件，重复这一步即可（只改 fork，不动 `upstream`）。

## 本地依赖（AHK 语言服务器）

编译不需要任何额外东西；**运行时**的补全与语法检查来自 thqby 的语言服务器，需自行安装到：

- `%APPDATA%\winc\lsp\vscode-autohotkey2-lsp`（Winc 配置目录下的 `lsp/vscode-autohotkey2-lsp`），
  或 VS Code 扩展目录中的 `thqby.vscode-autohotkey2-lsp-*` 扩展包。

安装方式（官方仓库 `tools/install.js`）：

```powershell
mkdir "$env:APPDATA\winc\lsp\vscode-autohotkey2-lsp"
cd "$env:APPDATA\winc\lsp\vscode-autohotkey2-lsp"
curl.exe -L -o install.js https://raw.githubusercontent.com/thqby/vscode-autohotkey2-lsp/main/tools/install.js
node install.js
```

服务器由 `PATH` 中的 `node` 运行（`server/dist/server.js --stdio`），需要 Node.js 和 AutoHotkey v2
（默认从 `C:\Program Files\AutoHotkey\v2\AutoHotkey.exe` 取解释器）。
