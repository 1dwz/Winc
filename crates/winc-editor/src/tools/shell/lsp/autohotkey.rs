//! AutoHotkey v2 语言服务器（thqby 的 vscode-autohotkey2-lsp 的 fork）：服务器是 Node.js 脚本。
//!
//! 用 `PATH` 中的 `node` 运行安装目录下的 `server/dist/server.js`，经标准输入输出通信。安装目录
//! 依次取 Winc 配置目录中的 `lsp/vscode-autohotkey2-lsp`，以及 VS Code 扩展目录（`.vscode`、
//! `.vscode-insiders`）中安装的扩展包，版本号高的优先。
//!
//! 安装方式：用 fork（`1dwz/vscode-autohotkey2-lsp`）里的源码构建 —— `npm ci && node esbuild.mjs`，
//! 再把 `server/dist/server.js`、`server/dist/ahkProvider.ahk` 与 `syntaxes/` 放进目标目录。
//! 也可以运行 thqby 的安装脚本安装上游版；fork 的改动见其 `FORK_NOTES.md`（`@returns {Object}` 不
//! 再挡住推断、方法内 `this.field := ...` 的类型并入字段、类调用以被调类为 `this`）。

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use winc_backend::fs;
use winc_config::plugin::Server;
use winc_i18n::t;

use super::Resolved;
use crate::tools::shell::Shell;

/// 语言服务器 fork 的仓库，供安装说明使用。
pub(super) const GUIDE: &str = "https://github.com/1dwz/vscode-autohotkey2-lsp";
/// 安装包解出的目录名（`<winc 配置目录>/lsp/vscode-autohotkey2-lsp`）。
const PACKAGE: &str = "vscode-autohotkey2-lsp";
/// 服务器脚本在安装目录中的位置。
const SCRIPT: &str = "server/dist/server.js";
/// VS Code 扩展目录中扩展包目录名的前缀。
const EXTENSION_PREFIX: &str = "thqby.vscode-autohotkey2-lsp-";
/// 运行服务器时给 `node` 的参数。V8 年轻代默认几 MB，`node` 本体 RSS 52 MB，服务器加载
/// 内置声明后到 82 MB；把年轻代限到 1 MB 降到 69 MB。补全（563 项）与诊断结果不变，
/// 请求延迟实测 0–3 ms 无差别。
const NODE_FLAGS: &[&str] = &["--max-semi-space-size=1"];

/// 返回在 Winc 配置目录中安装服务器时应放到的目录；目录不一定已经存在。
pub(super) fn install_dir() -> Option<PathBuf> {
    winc_config::files::config_dir().map(|dir| dir.join("lsp").join(PACKAGE))
}

/// 返回服务器脚本的路径：先看 Winc 配置目录中的安装，再看 VS Code 扩展目录中的扩展包。
fn script() -> Option<PathBuf> {
    let home = std::env::home_dir();
    script_in(install_dir().as_deref(), home.as_deref())
}

/// 在 Winc 的 `install` 目录与用户目录 `home` 的 VS Code 扩展目录中查找服务器脚本。
fn script_in(install: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(script) = install
        .map(|dir| dir.join(SCRIPT))
        .filter(|path| fs::is_file(path))
    {
        return Some(script);
    }
    let home = home?;
    for editor in [".vscode", ".vscode-insiders"] {
        let extensions = home.join(editor).join("extensions");
        let Ok(entries) = std::fs::read_dir(&extensions) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| fs::is_dir(entry.path()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with(EXTENSION_PREFIX))
            .collect();
        // 目录名以版本号结尾：倒序取第一个带服务器脚本的。
        names.sort_unstable_by(|a, b| b.cmp(a));
        if let Some(found) = names
            .into_iter()
            .map(|name| extensions.join(name).join(SCRIPT))
            .find(|script| fs::is_file(script))
        {
            return Some(found);
        }
    }
    None
}

/// 解析 AutoHotkey v2 语言服务器的命令：程序为 `PATH` 中的 `node`，参数为 [`NODE_FLAGS`]、
/// 服务器脚本与 `--stdio`。
pub(super) fn resolve(shell: &Shell, server: &Arc<Server>) -> std::io::Result<Resolved> {
    let Some(script) = script() else {
        let dir = install_dir().map_or_else(String::new, |dir| dir.display().to_string());
        return Err(Error::new(
            ErrorKind::NotFound,
            t!("lsp-autohotkey-missing", dir = dir, url = GUIDE),
        ));
    };
    let Some(node) = shell.find("node") else {
        return Err(Error::new(
            ErrorKind::NotFound,
            t!("lsp-autohotkey-node", url = GUIDE),
        ));
    };
    Ok(Resolved {
        program: node,
        args: NODE_FLAGS
            .iter()
            .map(|flag| (*flag).to_owned())
            .chain([script.display().to_string(), "--stdio".to_owned()])
            .collect(),
        server: Some(Arc::clone(server)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 在临时目录中创建服务器脚本，返回其路径。
    fn write_script(dir: &Path) -> PathBuf {
        let script = dir.join(SCRIPT);
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, b"// server").unwrap();
        script
    }

    #[test]
    fn script_is_found_in_the_winc_install_and_vscode_extensions() {
        let root = std::env::temp_dir().join(format!("winc-ahk2-lsp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install = root.join("winc-lsp").join(PACKAGE);
        let home = root.join("home");

        let installed = write_script(&install);
        assert_eq!(
            script_in(Some(&install), Some(&home)),
            Some(installed.clone())
        );
        // Winc 配置目录中的安装优先于 VS Code 扩展。
        let extension = write_script(
            &home
                .join(".vscode")
                .join("extensions")
                .join("thqby.vscode-autohotkey2-lsp-3.2.0"),
        );
        assert_eq!(script_in(Some(&install), Some(&home)), Some(installed));
        // 未安装到配置目录时用 VS Code 扩展，版本号高的优先。
        assert_eq!(script_in(None, Some(&home)), Some(extension.clone()));
        write_script(
            &home
                .join(".vscode")
                .join("extensions")
                .join("thqby.vscode-autohotkey2-lsp-3.10.0"),
        );
        assert_eq!(script_in(None, Some(&home)), Some(extension));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn script_is_missing_without_an_install() {
        let root = std::env::temp_dir().join(format!("winc-ahk2-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(script_in(Some(&root), Some(&root)), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// `lsp_command` 把 AutoHotkey v2 解析为：`PATH` 中的 `node` 带 [`NODE_FLAGS`] 运行安装目录下的
    /// 服务器脚本，参数以 `--stdio` 结尾。本机没有安装服务器时跳过。
    #[test]
    fn lsp_command_runs_the_installed_script_with_node() {
        let Some(script) = script() else {
            return;
        };
        let root = std::env::temp_dir().join(format!("winc-ahk2-node-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let node = bin.join(if cfg!(windows) { "node.exe" } else { "node" });
        winc_backend::testing::write_script(&node, "#!/bin/sh\nexit 0\n");
        let shell = Shell::with_vars(vec![("PATH".into(), bin.into_os_string())]);
        let servers = winc_config::plugin::Servers::new(winc_config::plugin::builtin_servers());
        let command = shell
            .lsp_command(&servers, "autohotkey", &root, None)
            .unwrap();
        assert_eq!(command.get_program(), node);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                NODE_FLAGS[0].to_owned(),
                script.display().to_string(),
                "--stdio".to_owned(),
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
