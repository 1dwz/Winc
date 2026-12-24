# 补丁集：AutoHotkey 支持（fork 工作流）

本仓库是 [DEEIX-AI/Winc](https://github.com/DEEIX-AI/Winc) 的 fork。自定义改动以**补丁集**维护：
`patches/` 是有序的 `git format-patch` 序列（唯一的真源），`upstream-src/` 是上游最新源码加上这套补丁
的工作树。跟随上游不再是 rebase 分支，而是把补丁集重放到上游最新的提交上（见「跟随上游」）。

## 两个目录

| 目录 / 文件 | 内容 |
| --- | --- |
| `patches/*.patch` | 补丁集，按文件名 `0001`… 顺序应用；一个补丁 = 一个提交 |
| `upstream-src/` | 自己的 git 仓库，**不进版本库**：分支 `upstream` = 上游最新 `dev`，分支 `patched` = `upstream` + 逐个 `git am --3way` 打上的补丁，工作树检出在 `patched` |
| `scripts/sync-upstream.ps1` | 拉上游最新 → 重建 `upstream-src/`（`upstream` 与 `patched` 分支）→ 按序打补丁 |
| `scripts/export-patches.ps1` | 把 `upstream-src/patched` 超出 `upstream` 的提交导出回 `patches/` |

- 基线是上游的 `dev`（上游发布流向 `dev` → `main`，功能都先进 `dev`）。
- remote：`upstream` = `https://github.com/DEEIX-AI/Winc.git`（只读），`origin` = 自己的 fork（推 `ahk-support`、跑云端构建）。
- `ahk-support` 分支只承载 `patches/`、`scripts/` 与本文件；分支早先的 19 个源码提交保留作历史，
  之后的源码以 `upstream-src/patched` 为准。

## 补丁

| 补丁 | 内容 | 主要文件 |
| --- | --- | --- |
| 0001 `feat(syntax): add AutoHotkey language highlighting` | 新增 `autohotkey` 语言（`.ahk` / `.ah2` / `.ahk2`）、limn `ahk` 着色、图标与高亮快照 | `crates/winc-syntax/languages/autohotkey.syntax`、`languages/order.txt`、`src/lang/generated*`、`languages/tests/autohotkey/`、`crates/winc-theme/src/kinds.rs` |
| 0002 `feat(lsp): add AutoHotkey v2 language server support` | 接入 thqby/vscode-autohotkey2-lsp：补全、诊断（语法检查）、悬停等；找不到时的安装提示 | `crates/winc-lsp/src/{server,lib}.rs`、`crates/winc-editor/src/tools/shell/lsp.rs`、`.../lsp/autohotkey.rs`、`crates/winc-config/src/files.rs`、`locales/*/lsp.ftl` |
| 0003 `feat: remove the in-app update mechanism` | 删掉应用自更新（检查、下载、安装、Sparkle、状态栏提示、设置页、`update.autoCheck` 配置项）；插件更新保留 | `crates/winc-app/src/updates*`（删除）、`macos/updates.rs`（删除）、`winc-app` 的设置/状态栏/winc.rs、`winc-layout/src/settings/*`、`winc-config/src/config*`、`locales/*/{settings,workspace}.ftl` |
| 0004 `build: add the cloud build workflow` | GitHub Actions 云端编译 Windows 可执行文件 | `.github/workflows/ahk-build.yml` |
| 0005 `docs: document the fork workflow` | 本文件与脚本 | `FORK.md`、`scripts/*.ps1` |
| 0006 `build: package NSIS and MSI installers in the cloud build` | 云端同时产出未签名的 NSIS 安装包与 MSI | `.github/workflows/ahk-build.yml` |
| 0007 `docs: describe the installer artifacts and how to install them` | 安装包产物与安装/回滚说明 | `FORK.md` |
| 0008 `perf(lsp): cap the AutoHotkey server's V8 young generation` | 给 `node` 加 `--max-semi-space-size=1`，AHK 服务器进程 82MB → 69MB | `crates/winc-editor/src/tools/shell/lsp/autohotkey.rs` |
| 0009 `docs: note the AutoHotkey language server memory profile` | 记录语言服务器的内存实测 | `FORK.md` |
| 0010 `feat(lsp): build the AutoHotkey language server from our own fork` | `GUIDE` 指向 `1dwz/vscode-autohotkey2-lsp`，注释写明构建与安装方式 | `crates/winc-editor/src/tools/shell/lsp/autohotkey.rs`、`FORK.md` |
| 0011 `docs: build and install the AutoHotkey language server from the fork` | 语言服务器 fork 的构建/安装步骤 | `FORK.md` |
| 0012 `docs: mention how the AutoHotkey language-server fork follows upstream` | 语言服务器 fork 的跟进方式 | `FORK.md` |
| 0013 `feat(ai): inline AI edit (Ctrl+I) and pi bridge in the built-in terminal` | 行内 AI 编辑（`Ctrl+I`，差异确认）与在内置终端中运行 pi 的上下文通道 | `crates/winc-editor/src/tools/ai.rs`、`crates/winc-app/src/app/ai*`、`crates/winc-pty/src/helper.rs`、`crates/winc-keymap/src/{action*,presets.rs}`、`crates/winc-i18n/locales/*/ai.ftl` |
| 0014 `fix(ai): match inline edits across line endings and retry unusable replies` | 行内编辑容错：模型把 CRLF 写成 LF（反之亦然）也能匹配并把替换文字统一成文档风格；发给模型的上下文统一用 LF；回答不能用时带拒因让模型重答一次 | `crates/winc-editor/src/tools/ai.rs`、`crates/winc-app/src/app/ai.rs` |
| 0015 `fix(ai): keep the proposal diff a snapshot instead of syncing the worktree` | 提案差异右侧不再带文件路径（否则每帧 sync_diff_source 把它换成当前文档内容，显示「无差异」而接受后却改动文档）；只留 snapshot_path 给图标 | `crates/winc-app/src/app/ai.rs` |
| 0016 `feat(ai): send AutoHotkey #Include files as reference context` | 行内 AI 编辑对 `.ahk` 文件自动解析 `#Include`（递归、去重、变量展开），把库文件完整内容放在系统提示里；读到的内容按文件戳缓存；长系统提示在 Messages（Anthropic）协议下标记 `cache_control`，其余协议靠稳定前缀自动命中缓存；`context.json` 的 `active` 多了 `includes` 路径列表 | `crates/winc-editor/src/tools/ai.rs`、`crates/winc-app/src/app/ai.rs`、`crates/winc-app/src/app/ai/includes.rs`（新）、`crates/winc-app/src/app/ai/bridge.rs` |
| 0017 `feat(ai): send a stable session-id header so the context cache can hit` | 行内编辑与提交信息的请求都带 `session-id` 请求头（`winc-` + FNV-1a(接口地址, 模型, 会话作用域, 系统指示) 的 16 位十六进制）；行内编辑的作用域是文档完整路径（未命名用名字），提交信息是仓库根；`winc_editor::ai::session_id` 单独成函数可测；`ai.headers` 同名头优先 | `crates/winc-editor/src/tools/ai.rs`、`crates/winc-editor/src/tools/ai/tests.rs`、`crates/winc-app/src/app/ai.rs`、`crates/winc-app/src/app/git/commit/generate.rs` |
| 0018 `fix(ai): return to the edited tab when a proposal finishes` | 接受/拒绝/丢弃提案后切回被修改的文档：`Editor::bring` 只把文档放进前台窗格的标签、不切换活动标签（多标签时关闭排在最后的差异标签会把活动标签留在相邻文档上），改用 `activate_tab` | `crates/winc-app/src/app/ai.rs`、`crates/winc-app/src/app/ai/tests.rs` |
| 0019 `fix(ai): give every terminal tab the bridge environment` | 内置终端的每个标签都带 `WINC_AI_DIR` / `WINC_AI_ROOT`（此前只有 `openAiTerminal` 打开的标签带，普通终端里启动的 pi 拿不到上下文）：`bridge_env` 在 `new_terminal_tab_with` 里统一注入，`openAiTerminal` 只负责自动输入 `pi` 回车 | `crates/winc-app/src/app/ai/bridge.rs`、`crates/winc-app/src/app/terminal.rs`、`crates/winc-app/src/app/ai/tests.rs` |
| 0020 `fix(keymap): give the inline AI actions their pinyin labels` | 上游新增的 `pinyin.rs` 命令拼音表按穷举 match 检查，要列出新增的 `InlineAi` / `OpenAiTerminal`，否则 `winc-keymap` 编译不过 | `crates/winc-keymap/src/action/pinyin.rs` |

移植过的冲突（已折进对应补丁）：0003 在新上游的状态栏 / 启动器代码上重新摘掉更新按钮与 `UpdateTick`；
0013 保留上游新增的 `page_key` 入口；0017 保留钥匙串读取那一行；0020 给上游新增的 `pinyin.rs` 补两个动作。

## AI：行内编辑与内置终端中的 pi

### 行内 AI 编辑（`Ctrl+I`，macOS 为 `⌘I`）

- 在编辑区按下 `Ctrl+I` 打开输入条，写要怎么改（Enter 发送、Esc 取消）。设置里需已在「AI」页选好模型（沿用提交信息生成的 `ai.*` 配置）。
- 发给模型的上下文（`winc_editor::ai::inline_request`）：文件名 / 路径 / 语言 / 整篇内容（超 `INLINE_CONTENT_LIMIT` 时只发选区或光标附近 `INLINE_WINDOW_LINES` 行的窗口，并注明总行数与窗口行号）、选中文字（截断时注明）、光标行列、用户指示。不依赖工作区根：没有打开目录、目录外的单个文件、未命名文档都可用。只读文档 / 输出标签 / 大文件（未读入内存）会被拒绝并说明原因。
- 回答格式：一个 JSON 对象 `{"edits":[{"find":"…","replace":"…"}]}`（允许代码块包装）。每处 `find` 必须在当前全文里**恰好出现一次**，范围不得重叠；`winc_editor::ai::parse_inline_edits` / `apply_inline_edits` 负责解析与应用，失败给出第几处、找不到 / 重复出现 / 重叠的中文原因。一次回答可改多处，全部写进**一个** `Transaction`（一次撤销回退全部修改）。
- 收到回答后以当前文档为准生成提案：在只读差异标签（标题「AI 编辑：文件名」）里展示「当前 / AI 建议」。状态栏提示「Enter 接受 · Esc 拒绝」。Enter 应用并回到原文档；Esc 丢弃。关闭差异标签、文档在等待确认时被改过（revision 变了）、或再次按 `Ctrl+I`，都会丢弃提案且不动文档。请求进行中再按 `Ctrl+I` 取消。
- 实现：`crates/winc-editor/src/tools/ai.rs`（上下文、解析、应用，纯函数 + 测试）、`crates/winc-app/src/app/ai.rs`（状态机、请求、确认）、`app/ai/bridge.rs`（下节）。
- 请求头 `session-id`（命中上游缓存用）：每次请求按 `winc-` + FNV-1a（接口地址、模型、会话作用域、系统指示）的 16 位十六进制算一个会话标识（`winc_editor::ai::session_id`）。行内编辑的作用域是文档完整路径（未命名用名字），提交信息是仓库根；同一文件改正文、换选区、换指示都不改变它。网关（manifold 透传、sensenova-gateway 的 `resolveSessionID` 认这个头）据此把请求粘到同一个上游账号，而上游的上下文缓存以（账号, 会话）为作用域，所以稳定前缀（规则 + `#Include` 的库文件全文）能命中。`ai.headers` 里配了同名头则以配置的为准。
- AutoHotkey 上下文增强（`crates/winc-app/src/app/ai/includes.rs`）：当前文档是 `autohotkey` 且有磁盘路径时，解析正文的 `#Include` / `#IncludeAgain`（跳过 `;` 行注释与 `/* */` 块注释，去掉行尾注释；支持 `*i` 可选、`<库名>` 在 `Lib/` 下找；展开 `%A_ScriptDir%` / `%A_LineFile%` / `%A_MyDocuments%` 与环境变量），递归读取（最多 4 层、16 个文件、合计 192 Ki 字符，超出截断并注 `[rest of this file omitted]`），去重（规范化路径），读不到的文件跳过。内容以 `<included_file name="…" path="…">` 形式放在**系统指示**的规则后面（只读参考、不得修改它们）；同一文件反复请求时这一段逐字节不变，服务端的上下文前缀缓存可命中。读取按（大小, 修改时间）缓存，文件变了才重新读盘；不依赖工作区，未命名文档自然没有引用。OpenAI 系协议自动缓存前缀；Anthropic（Messages）协议的 `system` 达到 2048 字符时发成带 `cache_control: {"type":"ephemeral"}` 的内容块。
- `context.json` 的 `active` 多了 `includes`：当前 AHK 文件 `#Include` 的路径原文（其他语言为空数组），pi 插件在上下文文字里列出这些文件，需要时自行读取。
- 键位变动：三个预设（IDEA / VS Code / Eclipse）里 `Ctrl+I` / `⌘I` 都改为 `inlineAi`。原先占用它的 `LspComplete` 只保留 `Ctrl+Space`，`MarkdownItalic` 的默认键被移除（仍可在命令面板或自定义键位里绑定）。`winc-keymap` 测试 `ctrl_i_runs_inline_ai_in_every_preset_and_never_completion` 验证 3 预设 × 3 系统。

### 在终端中运行 pi（`openAiTerminal` 命令）

- 内置终端的**每个**标签都带环境变量 `WINC_AI_DIR`（本窗口的会话目录）与 `WINC_AI_ROOT`（工作区根，若存在），所以在任意内置终端里启动的 `pi` 都能读到上下文。命令面板的「在内置终端中打开 AI（pi）」（`openAiTerminal`；无默认快捷键）只是额外在新标签里自动输入 `pi` 回车（工作目录取工作区根或当前文件目录）。`winc-pty` 的白名单放行 `WINC_AI_*` 前缀（其余 `WINC_*` 仍过滤）。
- 会话目录：`%TEMP%/winc-ai/<pid>-<序号>/`（每个窗口一个）。Winc 在后台每 ≥200ms 检查一次上下文指纹，变化时写 `context.json`（临时文件 + 改名）：`workspace`（无目录时为 `null`）、`folders`、`active`（`path` / `name` / `language` / `dirty` / `revision` / `cursor{line,column}` / `selection{text,start,end}|null`，都从 1 起）、`open`（打开的文本文件 / 未命名标签，含 `dirty`、`active`）。
- 提案通道：pi 插件往 `proposals/<id>.json` 写 `{"id":…, "file":"可选，绝对路径或相对工作区根", "edits":[{"find","replace"}]}`；Winc 扫描（≥200ms 一次）后走与行内编辑**同一条**确认流程（`file` 省略则用当前文档，未打开的文档报错），并把结果写入 `results/<id>.json`：`previewing` → `applied` / `rejected` / `error`（含说明）。同一时刻只允许一份提案，冲突时报 `ai-inline-busy`。
- pi 端插件在 `~/.pi/agent/extensions/winc-bridge.ts`（全局扩展；由 pi 的会话插件机制加载）。**没有 `WINC_AI_DIR` 时不注册任何东西**（Winc 之外的终端里的 pi 行为不变）。功能：`before_agent_start` 把上下文快照附到系统提示，并提供 `winc_context`（实时读 `context.json`）与 `winc_propose_edits`（写提案并等待确认结果，最长等 60 秒）两个工具，以及 `/winc` 命令显示上下文。
- 边界情况：没有打开工作区（`workspace: null`，终端 cwd 取当前文件所在目录，否则主目录）；未命名文档（`path: null`）；目录外的单个文件照常工作；远端主机上的目录不做 AI 终端的 cwd（回退到本机目录）。

## 跟随上游

```powershell
# 在仓库根目录：fetch 上游 → 重建 upstream-src → 按序打补丁
pwsh -File scripts/sync-upstream.ps1

# 在 upstream-src/ 里改了代码（或解完冲突）之后：导出回 patches/
pwsh -File scripts/export-patches.ps1
```

`sync-upstream.ps1` 会把 `upstream-src/` 的 `patched` 分支重置为「上游最新 + `patches/` 全量重放」，
所以要保留 `upstream-src/` 里的改动，先 `git -C upstream-src add -A && git -C upstream-src commit`，
再 `export-patches.ps1`，然后才重跑。`upstream-src/` 有未提交改动时脚本会拒绝覆盖。
（机器上 git 的系统配置是 `core.autocrlf=true`，脚本在 `upstream-src/` 里设了 `core.autocrlf false`，工作树保持 LF。）

### 冲突时

补丁和上游改了同一处时，`git am` 停下并把冲突标记留在 `upstream-src/` 里：

1. 在 `upstream-src/` 里解决冲突（文件里是普通冲突标记）。
2. `git -C upstream-src add -A && git -C upstream-src am --continue`（`git am` 的会话只剩这一个补丁；
   后面的补丁还没打）。
3. `pwsh -File scripts/export-patches.ps1`：把解完的提交写回 `patches/`，该补丁被更新。
4. 重跑 `pwsh -File scripts/sync-upstream.ps1`，剩余补丁接着打，直到全绿。

预计容易冲突的是 0003（移除更新机制）：上游若改了同一批设置页 / 状态栏 / 启动器文件，取上游新逻辑
再摘掉更新相关部分即可；语法、LSP、workflow、本文档这几处上游很少碰。

验证：云端 `Format` 与 `Build` 两个 job 就是回归测试（见下，它们构建的是上游最新 + 补丁集）。本地没有
MSVC 链接器，可用 `cargo +stable-x86_64-pc-windows-gnu check -p winc-app --all-targets`
（MinGW 在 `C:\mingw64\bin`，`PATH` 里带上它；只做类型检查，不产出安装包）。
## 云端编译（GitHub Actions）

本机不编译，用 fork（`1dwz/Winc`）上的 `.github/workflows/ahk-build.yml`（`workflow_dispatch` 手动触发）。两个 job 在 checkout 之后都会先拉上游最新的 `dev`、检出它、再把 `patches/*.patch` 逐个 `git am` 上去——云端构建的永远是「上游最新 + 补丁集」，补丁冲突时构建在开头那一步停下并报出是哪个补丁：

```powershell
$env:GH_TOKEN = $env:GITHUB_PAT
gh workflow run ahk-build.yml -R 1dwz/Winc --ref ahk-support -f profile=release
gh run watch -R 1dwz/Winc <run-id> --exit-status
gh run download -R 1dwz/Winc <run-id> -n winc-windows-x64-release -D ..\cloudbuild-downloads\winc-installer
```

产物（`profile=release` 时）：

| 文件 | 说明 |
| --- | --- |
| `Winc-<版本>-windows-x64-setup.exe` | NSIS 安装包（与上游同名，**未签名**） |
| `Winc-<版本>-windows-x64.msi` | MSI（未签名） |
| `winc.exe`、`winc-pty.exe` | 未打包的可执行文件 |

`profile=debug` 只出 `winc.exe`/`winc-pty.exe`（artifact 名 `winc-windows-x64-debug`）。
版本号沿用上游 `VERSION`（当前 0.3.1030，与上游同名，区分靠哈希）：云端产物 `winc.exe` 的 SHA-256
在 run 日志里（`Stage the artifacts` 步）。

### 安装 / 替换已装的原版

安装包与上游原版同一套 NSIS 脚本，默认目录就是上游的 `%LOCALAPPDATA%\Programs\winc`（读
`HKCU\Software\DEEIX\winc\InstallDir`），静默安装会直接覆盖原有文件并保留用户之前选择的
右键菜单 / 文件类型选项，并写入 `winc-installation` = `nsis`：

```powershell
# 装前先关掉正在运行的 winc；确认要覆盖的"原版"已备份（可选）
Start-Process .\Winc-0.3.1030-windows-x64-setup.exe -ArgumentList '/S' -Wait -PassThru   # ExitCode 0
Get-FileHash "$env:LOCALAPPDATA\Programs\winc\winc.exe" -Algorithm SHA256   # 应等于 dist/winc.exe 的哈希
```

- 未签名：双击会有 SmartScreen 提示（“仍要运行”），静默 `/S` 不受影响；官方签名版与官方更新源
  与此 fork 无关。
- 回滚：备份原安装目录（例如 `cloudbuild-downloads/winc-original-0.3.1030`）后覆盖回去，或直接重装
  上游 `Winc-0.3.1030-windows-x64-setup.exe`（运行 `uninstall.exe /S` 可卸载）。

### 说明

- 工具链由 `rust-toolchain.toml` 决定（`rustup toolchain install` 安装）；依赖缓存由
  `Swatinem/rust-cache@v2` 恢复，第二次跑明显更快。
- 打包直接跑上游 `release/windows/package.ps1 -Phase installers`：没有配置签名证书，`sign.ps1`
  直接返回（所以未签名）；WSL 离线支持用的 `winc-server-Linux-x86_64` 取自上游同版本（未发布时取
  latest）release 资产；`conpty.dll`/`OpenConsole.exe` 由 `release/windows/conpty.ps1` 从 NuGet 取；
  `build-config.json` 只写 `version`/`msiVersion`（上游 `config.mjs` 还要求更新签名私钥，fork 没有也不需要）。
- 不要把上游的 `ci.yml` / `release*.yml` 当成本 fork 的构建入口：前者只在 `dev`/PR 触发，
  后者依赖 release environment 的私钥。
- **fork 的 `dev` 上多一个只含 `ahk-build.yml` 的提交**：`workflow_dispatch` 只认默认分支上已注册的
  workflow，而 `ahk-build.yml` 在 `ahk-support` 上。这个提交是用 Contents API 写进 fork 的 `dev` 的
  （顺带让 `actions/workflows` 列出全部 workflow）。`ahk-support` 的内容没有被改；
  如果以后在 fork 上重建仓库或删了这个文件，重复这一步即可（只改 fork，不动 `upstream`）。

## 本地依赖（AHK 语言服务器）

编译不需要任何额外东西；**运行时**的补全与语法检查来自 AutoHotkey v2 语言服务器
（thqby/vscode-autohotkey2-lsp 的 fork：**`1dwz/vscode-autohotkey2-lsp`**），需自行安装到：

- `%APPDATA%\winc\lsp\vscode-autohotkey2-lsp`（Winc 配置目录下的 `lsp/vscode-autohotkey2-lsp`），
  或 VS Code 扩展目录中的 `thqby.vscode-autohotkey2-lsp-*` 扩展包。

安装（用 fork 的源码构建；fork 的改动与说明在其 `FORK_NOTES.md`）：

```powershell
# 克隆（或 git pull）1dwz/vscode-autohotkey2-lsp 到任意工作目录
cd <fork 目录>
npm ci
node esbuild.mjs                       # 产出 server/dist/server.js、ahkProvider.ahk
$dst = "$env:APPDATA\winc\lsp\vscode-autohotkey2-lsp"
Copy-Item server\dist\server.js, server\dist\ahkProvider.ahk "$dst\server\dist\" -Force
Copy-Item syntaxes\* "$dst\syntaxes\" -Recurse -Force
node test-inference/verify.js "$dst\server\dist\server.js"   # 17/17，原版 v3.1.3 会挂 12 条
```

fork 在 v3.1.3 上修了三处类型推断（都是上游问题）：

1. `@returns {Object}` / `{Any}` 不再遮住函数体推断 —— `function` 返回 `{stdout: ...}` 时字段不再丢。
2. 方法里 `this.result := {...}` 的类型并入类字段的声明类型（原来只看 `result := ""` 的初始值）。
3. 类调用（`D()`、`C.Static()`）以被调类为 `this`，不再用外层调用方的类 —— 静态方法返回另一个类的
   实例时能推对。

例：`exec.ahk` 里 `r := Exec.run('ipconfig /all')` 后 `r.st` 现在能补全 `stdout`/`stderr`
（修之前只有 `HasMethod`）。

跟随上游：语言服务器 fork 自己有一套更新流程（见其 `FORK_NOTES.md`）：在其仓库根目录跑
`pwsh -File tools/upstream-rebase.ps1`（加 `-Push` 推回），会把三个补丁 rebase 到上游 `main`、
重新构建并跑 17 项回归探针；`upstream-watch.yml` 每周检查一次，上游有新提交就开 issue，追平自动关。

服务器由 `PATH` 中的 `node` 运行（`server/dist/server.js --stdio`），需要 Node.js 和 AutoHotkey v2
（默认从 `C:\Program Files\AutoHotkey\v2\AutoHotkey.exe` 取解释器）。

内存：这 60–80MB 里绝大部分是 `node` 本身——本机实测空跑 `node`（v26）RSS 52MB，thqby 服务器加载
自带声明后 82MB。本 fork 给 `node` 加了 `--max-semi-space-size=1`（年轻代 1MB），服务器降到 69MB；
补全（563 项）与诊断结果不变，请求延迟 0–3ms 无差别。换运行时省不掉（`--jitless`/`--single-threaded`
只省 2MB；deno/bun 同为 V8 系不会更小）。其它已由 Winc 本身保证：只有为项目启用/批准时才启动，
且最后一个 AHK 文档关掉、无待处理请求后 5 分钟自动优雅退出（`IDLE_SHUTDOWN_AFTER`，
见 `crates/winc-app/src/app/lsp/hub.rs::stop_idle`）。
