//! 与在内置终端中运行的 pi 会话交换上下文。
//!
//! 第一次打开 AI 终端时在系统临时目录下建一个会话目录（`winc-ai/<pid>-<序号>/`），通过环境
//! 变量 `WINC_AI_DIR` 告诉终端里的 pi 插件它在哪里。窗口随后在后台定时：
//!
//! - 把当前上下文（工作区根、打开的标签、当前文件的路径、光标、选区和未保存状态）写入
//!   `context.json`，内容不变时不重写；
//! - 扫描 `proposals/*.json`：pi 插件提出的修改（与行内编辑同一种 `find`/`replace` 格式，可带
//!   `file` 指定文件）走同一套差异确认流程，结果写回 `results/<编号>.json`（`previewing`、
//!   `applied`、`rejected`、`error` 及说明）。
//!
//! 没有打开工作区、只打开了目录外的单个文件或未命名的文档时同样工作：`workspace` 为 `null`，
//! 文件与光标按当前文档给出。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use winc_config::Json;
use winc_core::Lines;
use winc_editor::Document;
use winc_editor::ai;
use winc_i18n::t;

use super::super::terminal::os_bytes;
use super::{App, Proposal, Rejection};

/// 内容变化后，两次写入 `context.json` 之间至少隔这么久。
const WRITE_INTERVAL: Duration = Duration::from_millis(200);
/// 扫描提案目录的间隔。
const SCAN_INTERVAL: Duration = Duration::from_millis(200);
/// 上下文里选区文字最多保留的字符数。
const SELECTION_LIMIT: usize = 32 * 1024;

/// 每个窗口的会话目录序号。
static NEXT: AtomicUsize = AtomicUsize::new(1);

/// 与会话目录有关的窗口状态。
#[derive(Default)]
pub(in crate::app) struct Bridge {
    /// 会话目录；打开过 AI 终端后为 `Some`。
    pub(super) dir: Option<PathBuf>,
    /// 上次写入的上下文指纹：指纹不变时不重算、不重写。
    fingerprint: String,
    /// 上次写入的上下文全文：与这次相同时不重写文件。
    last: String,
    /// 上次写入上下文的时刻。
    wrote: Option<Instant>,
    /// 上次扫描提案目录的时刻。
    scanned: Option<Instant>,
    /// 已处理过的提案文件名（不含扩展名）。
    handled: HashSet<String>,
}

impl App {
    /// 打开内置终端并运行 pi：在新标签里自动输入 `pi` 回车。
    ///
    /// 会话目录的环境变量由每个终端标签都带上（见 [`App::bridge_env`]），这个命令只是额外
    /// 把 `pi` 敲进去。没有打开目录时在新标签的默认目录中运行；有当前文件时以它所在的目录
    /// 为工作目录。
    pub(in crate::app) fn open_ai_terminal(&mut self) {
        if !self.terminal_enabled() {
            self.flash(t!("terminal-module-disabled"));
            return;
        }
        let dir = self.bridge_dir();
        let cwd = self.ai_terminal_cwd(&dir);
        // 标签起来以后先写给它的输入：运行 `pi` 并回车。
        self.terminal.pending_input = Some(b"pi\r".to_vec());
        self.new_terminal_tab_in(os_bytes(cwd.as_os_str()));
    }

    /// 返回新终端标签要带的会话环境变量：确保窗口的会话目录存在，并设好 `WINC_AI_DIR`（打开的
    /// 目录在本机时还有 `WINC_AI_ROOT`）。
    ///
    /// 每个内置终端标签都带上它：无论在哪个终端里启动 pi，扩展都能读到上下文并提出修改；
    /// 没有运行 pi 的终端只是多了两个环境变量。
    pub(in crate::app) fn bridge_env(&mut self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let dir = self.bridge_dir();
        self.write_bridge_context();
        let mut env = vec![(b"WINC_AI_DIR".to_vec(), os_bytes(dir.as_os_str()))];
        if let Some(root) = self
            .editor
            .root()
            .filter(|root| !winc_backend::is_remote(root))
        {
            env.push((b"WINC_AI_ROOT".to_vec(), os_bytes(root.as_os_str())));
        }
        env
    }

    /// 返回窗口的会话目录，没有时创建（连同 `proposals/` 与 `results/`）。
    pub(super) fn bridge_dir(&mut self) -> PathBuf {
        if let Some(dir) = &self.ai.bridge.dir {
            return dir.clone();
        }
        let dir = std::env::temp_dir().join("winc-ai").join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        self.ensure_bridge_dirs(&dir);
        self.ai.bridge.dir = Some(dir.clone());
        dir
    }

    /// 建好会话目录及两个子目录；已经存在时什么也不做。
    #[allow(
        clippy::disallowed_methods,
        reason = "会话目录在系统临时目录中，存放本窗口的临时交换文件"
    )]
    fn ensure_bridge_dirs(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir.join("proposals"));
        let _ = std::fs::create_dir_all(dir.join("results"));
    }

    /// 返回 AI 终端的工作目录：打开的目录，否则当前文件所在的目录，否则主目录、当前目录。
    pub(super) fn ai_terminal_cwd(&self, dir: &Path) -> PathBuf {
        if let Some(root) = self
            .editor
            .root()
            .filter(|root| !winc_backend::is_remote(root))
        {
            return root.to_path_buf();
        }
        if let Some(parent) = self
            .editor
            .active()
            .and_then(|doc| doc.path.as_deref())
            .and_then(Path::parent)
            .filter(|parent| !winc_backend::is_remote(parent))
        {
            return parent.to_path_buf();
        }
        super::super::workspace::picker::home_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| dir.to_path_buf())
    }

    /// 定时检查：写上下文、收提案、丢弃差异标签已关闭的提案。返回下次需要唤醒的时刻。
    ///
    /// 没有打开过 AI 终端时只检查提案的状态，返回 `None`。
    pub(in crate::app) fn bridge_tick(&mut self, now: Instant) -> Option<Instant> {
        self.sync_inline_ai();
        self.ai.bridge.dir.as_ref()?;
        let due_write = match self.bridge_fingerprint() != self.ai.bridge.fingerprint {
            true => Some(self.ai.bridge.wrote.map_or(now, |at| at + WRITE_INTERVAL)),
            false => None,
        };
        let due_scan = self.ai.bridge.scanned.map_or(now, |at| at + SCAN_INTERVAL);
        let mut wake: Option<Instant> = None;
        let sooner = |at: Option<Instant>, wake: &mut Option<Instant>| {
            if let Some(at) = at {
                *wake = Some(wake.map_or(at, |current| current.min(at)));
            }
        };
        if let Some(at) = due_write {
            if now >= at {
                self.write_bridge_context();
            } else {
                sooner(Some(at), &mut wake);
            }
        }
        if now >= due_scan {
            self.ai.bridge.scanned = Some(now);
            self.scan_bridge();
        } else {
            sooner(Some(due_scan), &mut wake);
        }
        if wake.is_none() {
            sooner(Some(due_scan), &mut wake);
        }
        wake
    }

    /// 返回上下文中会变化的部分的指纹：活动标签、各文档的版本与未保存状态、选区。
    fn bridge_fingerprint(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let active = self.editor.active();
        let _ = write!(out, "{}|", active.map_or(u64::MAX, |doc| doc.id.0));
        for doc in &self.editor.documents {
            let _ = write!(
                out,
                "{}:{}:{:?}:{},",
                doc.id.0,
                doc.revision,
                doc.title.as_deref(),
                doc.is_dirty()
            );
        }
        if let Some(doc) = active {
            let _ = write!(out, "{}:{}", doc.selection.anchor, doc.selection.head);
        }
        if let Some(root) = self.editor.root() {
            let _ = write!(out, "|{}", root.display());
        }
        out
    }

    /// 把当前上下文写入会话目录的 `context.json`；内容没变时不写。
    #[allow(
        clippy::disallowed_methods,
        reason = "会话目录在系统临时目录中，存放本窗口的临时交换文件"
    )]
    pub(super) fn write_bridge_context(&mut self) {
        let Some(dir) = self.ai.bridge.dir.clone() else {
            return;
        };
        let fingerprint = self.bridge_fingerprint();
        let text = self.bridge_context().write(2);
        self.ai.bridge.wrote = Some(Instant::now());
        if text == self.ai.bridge.last {
            self.ai.bridge.fingerprint = fingerprint;
            return;
        }
        // 先写临时文件再改名：pi 读到的一半不会是残缺的 JSON。
        self.ensure_bridge_dirs(&dir);
        let path = dir.join("context.json");
        let temp = dir.join("context.json.tmp");
        if std::fs::write(&temp, &text).is_ok() && std::fs::rename(&temp, &path).is_ok() {
            // 写不进去时指纹不变，下个间隔再试。
            self.ai.bridge.last = text;
            self.ai.bridge.fingerprint = fingerprint;
        }
    }

    /// 返回该写入 `context.json` 的上下文。
    pub(super) fn bridge_context(&self) -> Json {
        let text = |value: String| Json::String(value);
        let root = self
            .editor
            .root()
            .map(|path| text(path.display().to_string()));
        let folders: Vec<Json> = self.editor.workspace.as_ref().map_or_else(Vec::new, |ws| {
            ws.folders()
                .map(|path| text(path.display().to_string()))
                .collect()
        });
        let active_id = self.editor.active().map(|doc| doc.id);
        let open: Vec<Json> = self
            .editor
            .documents
            .iter()
            .filter(|doc| listed(doc))
            .map(|doc| {
                Json::object([
                    (
                        "path",
                        doc.path
                            .as_ref()
                            .map_or(Json::Null, |p| text(p.display().to_string())),
                    ),
                    ("name", text(doc.name().into_owned())),
                    ("dirty", Json::Bool(doc.is_dirty())),
                    ("active", Json::Bool(Some(doc.id) == active_id)),
                ])
            })
            .collect();
        let active = self.editor.active().map(|doc| self.active_context(doc));
        let updated = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        Json::object([
            ("version", Json::Number(1.0)),
            ("workspace", root.unwrap_or(Json::Null)),
            ("folders", Json::Array(folders)),
            ("active", active.unwrap_or(Json::Null)),
            ("open", Json::Array(open)),
            ("updated", Json::Number(updated as f64)),
        ])
    }

    /// 返回当前文档的上下文：路径、语言、未保存状态、光标和选中的文字。
    fn active_context(&self, doc: &Document) -> Json {
        let text = doc.text();
        let (cursor_line, cursor_col) = text.pos_to_line_col(doc.selection.head);
        let (from, to) = (doc.selection.from(), doc.selection.to());
        let selection = if from < to {
            let take = (to - from).min(SELECTION_LIMIT);
            let mut selected = text.substring(from, from + take);
            if take < to - from {
                selected.push_str("\n[selection truncated]");
            }
            let (first, first_col) = text.pos_to_line_col(from);
            let (last, last_col) = text.pos_to_line_col(to.saturating_sub(1).max(from));
            Json::object([
                ("text", Json::String(selected)),
                ("start", position(first, first_col)),
                ("end", position(last, last_col + 1)),
            ])
        } else {
            Json::Null
        };
        let language = doc.highlighter.language().id;
        // AutoHotkey 的 `#Include` 指令：原样的路径，pi 需要时自己读取。
        let includes: Vec<Json> = match language == "autohotkey" {
            true => ai::ahk_includes(&text.substring(0, text.end_pos()))
                .into_iter()
                .map(|include| Json::String(include.path))
                .collect(),
            false => Vec::new(),
        };
        Json::object([
            (
                "path",
                doc.path
                    .as_ref()
                    .map_or(Json::Null, |p| Json::String(p.display().to_string())),
            ),
            ("name", Json::String(doc.name().into_owned())),
            ("language", Json::String(language.to_owned())),
            ("dirty", Json::Bool(doc.is_dirty())),
            ("revision", Json::Number(doc.revision as f64)),
            (
                "cursor",
                Json::object([
                    ("line", Json::Number((cursor_line + 1) as f64)),
                    ("column", Json::Number((cursor_col + 1) as f64)),
                ]),
            ),
            ("selection", selection),
            ("includes", Json::Array(includes)),
        ])
    }

    /// 扫描提案目录，处理还没见过的文件。
    #[allow(
        clippy::disallowed_methods,
        reason = "会话目录在系统临时目录中，存放本窗口的临时交换文件"
    )]
    pub(super) fn scan_bridge(&mut self) {
        let Some(dir) = self.ai.bridge.dir.clone() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(dir.join("proposals")) else {
            return;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        files.sort();
        for path in files {
            let Some(id) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            if !self.ai.bridge.handled.insert(id.clone()) {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    self.write_bridge_result(&id, "error", &error.to_string());
                    continue;
                }
            };
            self.bridge_propose(&id, &text);
        }
    }

    /// 处理终端会话提出的提案 `id`：找到要改的文档，走与行内编辑相同的确认流程。
    fn bridge_propose(&mut self, id: &str, text: &str) {
        if self.ai.inline.is_some() {
            self.write_bridge_result(id, "error", t!("ai-inline-busy"));
            return;
        }
        let Some(json) = Json::parse(text) else {
            self.write_bridge_result(id, "error", t!("ai-inline-error-format"));
            return;
        };
        let doc = match json.get("file").and_then(Json::as_str) {
            Some(file) => {
                let path = self.bridge_target_path(file);
                self.editor
                    .documents
                    .iter()
                    .find(|doc| {
                        doc.path
                            .as_deref()
                            .is_some_and(|p| p == path || winc_editor::same_folder(p, &path))
                    })
                    .map(|doc| doc.id)
            }
            None => self.editor.active().map(|doc| doc.id),
        };
        let Some(doc) = doc else {
            self.write_bridge_result(id, "error", t!("ai-inline-not-open"));
            return;
        };
        let result = self.propose_inline_for(doc, text, Some(id.to_owned()));
        match result {
            Ok(()) => {
                self.write_bridge_result(id, "previewing", "");
                self.relayout();
                self.request_redraw();
            }
            Err(message) => self.notify(super::NoticeKind::Warning, message),
        }
    }

    /// 把提案里的文件路径换成完整路径：相对路径接在工作区根目录之后。
    pub(super) fn bridge_target_path(&self, file: &str) -> PathBuf {
        let path = PathBuf::from(file);
        if path.is_absolute() {
            return path;
        }
        match self.editor.root() {
            Some(root) => root.join(path),
            None => path,
        }
    }

    /// 把提案 `id` 的处理结果写入 `results/<id>.json`；写不进去时忽略（会话可能已经结束）。
    #[allow(
        clippy::disallowed_methods,
        reason = "会话目录在系统临时目录中，存放本窗口的临时交换文件"
    )]
    fn write_bridge_result(&self, id: &str, status: &str, message: &str) {
        let Some(dir) = &self.ai.bridge.dir else {
            return;
        };
        self.ensure_bridge_dirs(dir);
        let json = Json::object([
            ("id", Json::String(id.to_owned())),
            ("status", Json::String(status.to_owned())),
            ("message", Json::String(message.to_owned())),
        ]);
        let _ = std::fs::write(
            dir.join("results").join(format!("{id}.json")),
            json.write(2),
        );
    }

    /// 提案结束（接受、拒绝、作废或无法应用）时，把结果写回终端会话。
    pub(super) fn report_bridge(&self, proposal: &Proposal, verdict: Rejection) {
        let Some(id) = &proposal.bridge else {
            return;
        };
        let (status, message) = match verdict {
            Rejection::Applied(count) => ("applied", t!("ai-inline-applied", count = count)),
            Rejection::Rejected => ("rejected", t!("ai-inline-rejected").to_owned()),
            Rejection::Superseded => ("rejected", t!("ai-inline-superseded").to_owned()),
            Rejection::Failed(message) => ("error", message),
        };
        self.write_bridge_result(id, status, &message);
    }
}

/// 文档是否列进上下文的 `open`：用户打开的文本文件或未命名文档，不含差异、日志、阅读、图片
/// 和终端标签。
fn listed(doc: &Document) -> bool {
    !doc.terminal
        && doc.diff.is_none()
        && doc.log.is_none()
        && doc.reading.is_none()
        && doc.picture.is_none()
        && doc.holds_file_text()
        && (doc.path.is_some() || doc.untitled_name.is_some())
}

/// 返回行 `line` 与列 `col`（都从 0 起）在上下文中的写法（都从 1 起）。
fn position(line: usize, col: usize) -> Json {
    Json::object([
        ("line", Json::Number((line + 1) as f64)),
        ("column", Json::Number((col + 1) as f64)),
    ])
}
