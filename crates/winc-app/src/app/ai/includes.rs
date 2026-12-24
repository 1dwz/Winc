//! 行内编辑的引用文件：AutoHotkey 脚本 `#Include` 的库文件连同内容一起发给模型。
//!
//! AutoHotkey 脚本通过 `#Include` 引入函数库（如 `json.ahk`、`exec.ahk`），模型只看到当前
//! 文件时只能猜库函数的签名和用法。这里从当前文件出发解析 `#Include`（包括被引用文件自己的
//! `#Include`），读取内容并放进系统指示（见 `winc_editor::ai::inline_request`）。
//!
//! 读到的内容有缓存：文件的大小与修改时间都没变时不再读盘。

use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};

use winc_backend::fs;
use winc_editor::ai::{self, InlineReference};

/// 引用文件内容合计最多发送的字符数；用完后不再添加其余文件，最后一个可能被截断。
pub(super) const REFERENCES_LIMIT: usize = 192 * 1024;

/// 最多展开的层数：当前文件直接引用的是第 1 层。
const MAX_DEPTH: usize = 4;

/// 最多发送的引用文件数。
const MAX_FILES: usize = 16;

/// 引用文件内容的缓存（每个窗口一份，见 [`crate::app::ai::AiState`]）。
#[derive(Default)]
pub(super) struct Includes {
    /// 已读过的文件：路径 → 读取时的文件戳与内容。
    files: HashMap<PathBuf, Cached>,
}

/// 缓存的一份文件内容。
struct Cached {
    /// 文件的大小与修改时间；与读取时不同就重新读取。
    stamp: (u64, Option<fs::Stamp>),
    /// 文件内容：去掉 BOM，换行统一为 LF。
    text: String,
}

impl Includes {
    /// 返回文档 `path`（内容为 `text`）引用的其他文件及内容，按引用顺序、含它们自己的引用。
    ///
    /// 相对路径按含指令的文件所在目录解析；读不到的文件（`*i` 可选的、找不到的库、目录）
    /// 跳过。合计超过 [`REFERENCES_LIMIT`] 字符或 [`MAX_FILES`] 个文件后停止。
    pub(super) fn collect(&mut self, path: &Path, text: &str) -> Vec<InlineReference> {
        let Some(script_dir) = path.parent() else {
            return Vec::new();
        };
        let mut seen: Vec<PathBuf> = vec![identify(path)];
        // 待展开的文件：（内容，文件路径，距当前文件的层数）。先当前文件，再它引用的文件。
        let mut pending: VecDeque<(String, PathBuf, usize)> =
            VecDeque::from([(text.to_owned(), path.to_path_buf(), 0)]);
        let mut out: Vec<InlineReference> = Vec::new();
        let mut budget = REFERENCES_LIMIT;
        while let Some((source, file, depth)) = pending.pop_front() {
            if depth >= MAX_DEPTH {
                continue;
            }
            let Some(line_dir) = file.parent().map(Path::to_path_buf) else {
                continue;
            };
            for spec in ai::ahk_includes(&source) {
                if out.len() >= MAX_FILES || budget == 0 {
                    return out;
                }
                let Some(resolved) = resolve(&spec, &file, &line_dir, script_dir) else {
                    continue;
                };
                let resolved = identify(&resolved);
                if seen.contains(&resolved) {
                    continue;
                }
                seen.push(resolved.clone());
                let Some(content) = self.read(&resolved) else {
                    continue;
                };
                let chars = content.chars().count();
                let (shown, truncated) = if chars <= budget {
                    budget -= chars;
                    (content.clone(), false)
                } else {
                    let shown: String = content.chars().take(budget).collect();
                    budget = 0;
                    (shown, true)
                };
                out.push(InlineReference {
                    name: file_name(&resolved),
                    path: resolved.display().to_string(),
                    content: shown,
                    truncated,
                });
                if depth + 1 < MAX_DEPTH && budget > 0 {
                    pending.push_back((content, resolved, depth + 1));
                }
            }
        }
        out
    }

    /// 读取 `path` 的内容（去掉 BOM、换行统一为 LF）；文件戳没变时用缓存的内容。
    fn read(&mut self, path: &Path) -> Option<String> {
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let stamp = (meta.len, meta.modified);
        if let Some(cached) = self.files.get(path)
            && cached.stamp == stamp
        {
            return Some(cached.text.clone());
        }
        let raw = fs::read_to_string(path).ok()?;
        let text = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(&raw)
            .replace("\r\n", "\n");
        self.files.insert(
            path.to_path_buf(),
            Cached {
                stamp,
                text: text.clone(),
            },
        );
        Some(text)
    }
}

/// 把一条 `#Include` 指令解析成磁盘上存在的文件路径。
///
/// 不是 `<库名>` 时先展开 `%A_...%` 变量，绝对路径直接用，相对路径先按含指令的文件所在目录、
/// 再按主脚本目录找；`<库名>` 在主脚本目录与含指令的文件所在目录的 `Lib` 下找。
/// 找不到文件时返回 `None`。
fn resolve(
    spec: &ai::AhkInclude,
    line_file: &Path,
    line_dir: &Path,
    script_dir: &Path,
) -> Option<PathBuf> {
    if spec.library {
        let name = &spec.path;
        for dir in [script_dir, line_dir] {
            let lib = dir.join("Lib");
            for candidate in [
                lib.join(format!("{name}.ahk")),
                lib.join(name).join(format!("{name}.ahk")),
            ] {
                if fs::is_file(&candidate) {
                    return Some(candidate);
                }
            }
        }
        return None;
    }
    let expanded = expand_vars(&spec.path, line_file, script_dir);
    let path = Path::new(&expanded);
    let candidates = match path.is_absolute() {
        true => vec![path.to_path_buf()],
        false => vec![line_dir.join(path), script_dir.join(path)],
    };
    candidates
        .into_iter()
        .map(|candidate| identify(&candidate))
        .find(|candidate| fs::is_file(candidate))
}

/// 展开 `#Include` 路径里的 `%A_...%` 变量：`A_LineFile`、`A_ScriptDir`、`A_MyDocuments`
/// 按含义取值，其余 `%名字%` 取环境变量；认不出的变量原样保留。
fn expand_vars(spec: &str, line_file: &Path, script_dir: &Path) -> String {
    let mut out = String::with_capacity(spec.len());
    let mut rest = spec;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        let value = match name.to_ascii_lowercase().as_str() {
            "a_scriptdir" => Some(script_dir.display().to_string()),
            "a_linefile" => Some(line_file.display().to_string()),
            "a_mydocuments" => std::env::var("USERPROFILE")
                .ok()
                .map(|home| Path::new(&home).join("Documents").display().to_string()),
            _ => std::env::var(name).ok(),
        };
        match value {
            Some(value) => out.push_str(&value),
            None => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 返回去掉 `.` 与 `..` 的路径（不访问文件系统）。
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 返回去重比较用的路径：能规范化时用规范化后的绝对路径（解开符号链接、统一大小写），否则
/// 用去掉 `.` 与 `..` 的写法。
fn identify(path: &Path) -> PathBuf {
    winc_config::files::canonicalize(path).unwrap_or_else(|_| clean(path))
}

/// 返回路径的文件名部分。
fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}
