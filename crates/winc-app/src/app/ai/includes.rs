//! 行内编辑的引用文件：AutoHotkey 脚本 `#Include` 的库文件发给模型作只读参考。
//!
//! AutoHotkey 脚本通过 `#Include` 引入函数库（如 `json.ahk`、`exec.ahk`），模型只看到当前
//! 文件时只能猜库函数的签名和用法。这里从当前文件出发解析 `#Include`（包括被引用文件自己的
//! `#Include`），路径与变量的规则按 AutoHotkey v2.0 的装载器（见 `winc_editor::ai::ahk`）。
//!
//! 发给模型的内容分两级：这次指示用到的库（当前文件里出现 `名字.` / `名字(`，或指示里提到
//! 声明过的名字）发完整内容；其余库只发声明骨架（`winc_editor::ai::ahk_skeleton`），省掉
//! 函数体与长注释。读到的内容有缓存：文件的大小与修改时间都没变时不再读盘、重新提取。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use winc_backend::fs;
use winc_editor::ai::{self, InlineReference, ReferenceKind};

/// 完整内容的引用文件合计最多发送的字符数。
pub(super) const REFERENCES_LIMIT: usize = 192 * 1024;

/// 单个引用文件的完整内容最多发送的字符数。
const FULL_FILE_LIMIT: usize = 64 * 1024;

/// 声明骨架合计最多发送的字符数。
const SKELETON_LIMIT: usize = 16 * 1024;

/// 最多展开的层数：当前文件直接引用的是第 1 层。
const MAX_DEPTH: usize = 4;

/// 最多发送的引用文件数。
const MAX_FILES: usize = 16;

/// 引用文件内容的缓存（每个窗口一份，见 [`crate::app::ai::AiState`]）。
#[derive(Default)]
pub(super) struct Includes {
    /// 已读过的文件：路径 → 读取时的文件戳、内容与提取结果。
    files: HashMap<PathBuf, Cached>,
}

/// 缓存的一份文件内容。
struct Cached {
    /// 文件的大小与修改时间；与读取时不同就重新读取。
    stamp: (u64, Option<fs::Stamp>),
    /// 文件内容：去掉 BOM，换行统一为 LF。
    text: String,
    /// 声明骨架。
    skeleton: String,
    /// 顶层声明的名字（类名与顶层函数名）。
    names: Vec<String>,
}

/// 读到的一份引用文件。
struct Loaded {
    text: String,
    skeleton: String,
    names: Vec<String>,
}

impl Includes {
    /// 返回文档 `path`（内容为 `text`）引用的其他文件，按引用顺序、含它们自己的引用。
    ///
    /// `instruction` 是用户的指示：用来判断哪些库这次会用到（发完整内容），其余只发声明骨架。
    /// 相对路径按当前基准目录解析（刚打开一个文件时是它所在的目录；`#Include <目录>` 改变
    /// 同一文件后续指令的基准）；读不到的文件（`*i` 可选的、找不到的库、重复引用的）跳过。
    /// 完整内容与骨架各按自己的预算截断。
    pub(super) fn collect(
        &mut self,
        path: &Path,
        text: &str,
        instruction: &str,
    ) -> Vec<InlineReference> {
        if path.parent().is_none() {
            return Vec::new();
        }
        let script_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let used = used_roots(text, instruction);
        let mut seen: Vec<PathBuf> = vec![identify(path)];
        // 待展开的文件：（内容，文件路径，距当前文件的层数）。先当前文件，再它引用的文件。
        let mut pending: VecDeque<(String, PathBuf, usize)> =
            VecDeque::from([(text.to_owned(), path.to_path_buf(), 0)]);
        let mut out: Vec<InlineReference> = Vec::new();
        let mut full_budget = REFERENCES_LIMIT;
        let mut skeleton_budget = SKELETON_LIMIT;
        while let Some((source, file, depth)) = pending.pop_front() {
            if depth >= MAX_DEPTH {
                continue;
            }
            let Some(own_dir) = file.parent().map(Path::to_path_buf) else {
                continue;
            };
            // 装载器在解析每个文件时把工作目录切到该文件所在目录：相对路径以它为基准，
            // `#Include <目录>` 会改这个基准，回到上一个文件时恢复。
            let mut base_dir = own_dir;
            for spec in ai::ahk_includes(&source) {
                if out.len() >= MAX_FILES || (full_budget == 0 && skeleton_budget == 0) {
                    return out;
                }
                let resolved = match resolve(&spec, &file, &base_dir, &script_dir) {
                    Some(Target::Dir(dir)) => {
                        base_dir = dir;
                        continue;
                    }
                    Some(Target::File(resolved)) => resolved,
                    None => continue,
                };
                // 同一个文件只在上下文里出现一次（`#IncludeAgain` 只解析，不重复发送）。
                if seen.contains(&resolved) {
                    continue;
                }
                seen.push(resolved.clone());
                let Some(loaded) = self.load(&resolved) else {
                    continue;
                };
                let kind = if loaded
                    .names
                    .iter()
                    .any(|name| used.contains(&name.to_lowercase()))
                {
                    ReferenceKind::Full
                } else {
                    ReferenceKind::Skeleton
                };
                let (content, truncated) = match kind {
                    ReferenceKind::Full => take(&loaded.text, &mut full_budget, FULL_FILE_LIMIT),
                    ReferenceKind::Skeleton => {
                        take(&loaded.skeleton, &mut skeleton_budget, SKELETON_LIMIT)
                    }
                };
                if !content.is_empty() {
                    out.push(InlineReference {
                        name: file_name(&resolved),
                        path: resolved.display().to_string(),
                        kind,
                        content,
                        truncated,
                    });
                }
                if depth + 1 < MAX_DEPTH {
                    pending.push_back((loaded.text, resolved, depth + 1));
                }
            }
        }
        out
    }

    /// 读取 `path` 的内容、骨架与顶层声明的名字；文件戳没变时用缓存。
    fn load(&mut self, path: &Path) -> Option<Loaded> {
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let stamp = (meta.len, meta.modified);
        if let Some(cached) = self.files.get(path)
            && cached.stamp == stamp
        {
            return Some(Loaded {
                text: cached.text.clone(),
                skeleton: cached.skeleton.clone(),
                names: cached.names.clone(),
            });
        }
        let raw = fs::read_to_string(path).ok()?;
        let text = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(&raw)
            .replace("\r\n", "\n");
        let skeleton = ai::ahk_skeleton(&text);
        let names = ai::ahk_declared_names(&text);
        self.files.insert(
            path.to_path_buf(),
            Cached {
                stamp,
                text: text.clone(),
                skeleton: skeleton.clone(),
                names: names.clone(),
            },
        );
        Some(Loaded {
            text,
            skeleton,
            names,
        })
    }
}

/// 从 `text` 取至多 `min(budget, limit)` 个字符，扣掉预算，返回（内容，是否截断）。
fn take(text: &str, budget: &mut usize, limit: usize) -> (String, bool) {
    let chars = text.chars().count();
    let available = (*budget).min(limit);
    if chars <= available {
        *budget -= chars;
        return (text.to_owned(), false);
    }
    let shown: String = text.chars().take(available).collect();
    *budget -= available;
    (shown, true)
}

/// 返回这次编辑可能用到的名字（小写）：当前文件里后面跟着 `.` 或 `(` 的标识符（跳过
/// `#Include` 行），加上指示里出现的所有标识符。
fn used_roots(text: &str, instruction: &str) -> HashSet<String> {
    let mut roots = HashSet::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        // 跳过 `#Include` 行：它里面的 `foo.ahk` 不是对 `foo` 的引用。
        if trimmed
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("#include"))
        {
            continue;
        }
        let mut chars = line.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if !is_identifier_start(c) {
                continue;
            }
            let mut end = i + c.len_utf8();
            while let Some(&(j, next)) = chars.peek() {
                if is_identifier_char(next) {
                    end = j + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let rest = line[end..].trim_start();
            if rest.starts_with('.') || rest.starts_with('(') {
                roots.insert(line[i..end].to_lowercase());
            }
        }
    }
    for word in instruction.split(|c: char| !is_identifier_char(c)) {
        if !word.is_empty() {
            roots.insert(word.to_lowercase());
        }
    }
    roots
}

/// 标识符的首字符。
fn is_identifier_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

/// 标识符的后续字符。
fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 一条 `#Include` 解析出的目标。
enum Target {
    /// 磁盘上的文件（已规范化）。
    File(PathBuf),
    /// 目录：`#Include <目录>` 只改变后续指令的基准目录，不装载文件。
    Dir(PathBuf),
}

/// 把一条 `#Include` 指令解析成目标。
fn resolve(
    spec: &ai::AhkInclude,
    line_file: &Path,
    base_dir: &Path,
    script_dir: &Path,
) -> Option<Target> {
    if spec.library {
        return resolve_library(&spec.path, script_dir).map(Target::File);
    }
    let expanded = expand_vars(&spec.path, line_file, script_dir);
    let path = Path::new(&expanded);
    let full = match path.is_absolute() {
        true => path.to_path_buf(),
        false => base_dir.join(path),
    };
    let full = identify(&full);
    if fs::is_dir(&full) {
        return Some(Target::Dir(full));
    }
    fs::is_file(&full).then_some(Target::File(full))
}

/// 在 `Lib` 目录里找库文件：顺序同装载器——脚本所在目录的 `Lib`、文档目录的
/// `AutoHotkey\Lib`（`AutoHotkey` 安装目录的 `Lib` 未查）；先找 `<库名>.ahk`，名字含 `_` 时
/// 再找第一个 `_` 之前的 `<前缀>.ahk`。
fn resolve_library(name: &str, script_dir: &Path) -> Option<PathBuf> {
    let mut dirs = vec![script_dir.join("Lib")];
    if let Some(docs) = documents_dir() {
        dirs.push(docs.join("AutoHotkey").join("Lib"));
    }
    let mut candidates = vec![name.to_owned()];
    if let Some((prefix, _)) = name.split_once('_')
        && !prefix.is_empty()
    {
        candidates.push(prefix.to_owned());
    }
    for candidate in candidates {
        for dir in &dirs {
            let path = dir.join(format!("{candidate}.ahk"));
            if fs::is_file(&path) {
                return Some(identify(&path));
            }
        }
    }
    None
}

/// 用户的文档目录：`AutoHotkey` 的用户库在 `文档\AutoHotkey\Lib` 下。
fn documents_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("Documents"))
}

/// 展开 `#Include` 路径里的内建变量（装载器的 `DerefInclude` 只展开内建变量）：`A_ScriptDir`、
/// `A_LineFile`、`A_MyDocuments`、`A_Temp`、`A_AppData`、`A_WorkingDir`；其它 `%名字%` 原样
/// 保留，不查环境变量。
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
            "a_mydocuments" => documents_dir().map(|dir| dir.display().to_string()),
            "a_temp" => Some(std::env::temp_dir().display().to_string()),
            "a_appdata" => {
                std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).display().to_string())
            }
            "a_workingdir" => std::env::current_dir()
                .ok()
                .map(|dir| dir.display().to_string()),
            _ => None,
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
