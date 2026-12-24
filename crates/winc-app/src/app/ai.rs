//! 行内 AI 编辑：`Ctrl+I` 输入指示，设置中的模型按「原文 → 替换」给出若干处修改，在只读的
//! 差异标签里预览，`Enter` 接受、`Esc` 拒绝。
//!
//! 上下文只发送当前文档：文件名、路径、语言、整篇内容（长文件则发送光标附近的窗口）、选中
//! 的文字和光标位置。AutoHotkey 文件还附带它 `#Include` 的库文件内容（只读参考，另有缓存）。
//! 没有打开工作区或文档未命名时同样可用。同一时间只保留一个请求或一份提案；文档在等待确认时
//! 被修改过则放弃提案，不把差异里没看到的改动写进文档。

use std::sync::mpsc::{Receiver, Sender, channel};

use winc_core::diff::line_changes;
use winc_core::{EditKind, Lines, Transaction};
use winc_editor::DocumentId;
use winc_editor::ai::{self, AiError, Endpoint, InlineContext, InlineEdit, InlineError};
use winc_editor::diff_view::{DiffSide, DiffView};
use winc_editor::http::SendError;
use winc_editor::shell::Cancel;
use winc_i18n::t;
use winc_layout::Setting;

use super::editor::PromptKind;
use super::{App, Focus, NoticeAction, NoticeKind, UserEvent};

pub(super) mod bridge;
mod includes;

/// 行内 AI 编辑与终端 AI 会话的状态。
pub(crate) struct AiState {
    /// 下一次请求的编号：取消或重新请求后，迟到的结果按编号丢弃。
    next: u64,
    /// 正在进行的请求或等待确认的提案。
    inline: Option<Inline>,
    /// 后台请求的结果通道：发送端交给工作线程，接收端由界面线程轮询。
    results: (Sender<Outcome>, Receiver<Outcome>),
    /// 与在内置终端中运行的 pi 交换上下文（见 `ai/bridge.rs`）。
    pub(super) bridge: bridge::Bridge,
    /// 引用文件（AutoHotkey 的 `#Include`）内容的缓存。
    includes: includes::Includes,
}

impl Default for AiState {
    fn default() -> Self {
        AiState {
            next: 0,
            inline: None,
            results: channel(),
            bridge: Default::default(),
            includes: Default::default(),
        }
    }
}

/// 行内编辑的进度。
enum Inline {
    /// 后台正在请求模型。
    Requesting {
        /// 请求编号；用于匹配迟到的结果。
        id: u64,
        /// 请求针对的文档。
        doc: DocumentId,
        /// 取消正在运行的 `curl`。
        cancel: Cancel,
        /// 用户提交的指示；回答不能用时要带回去让模型重答。
        instruction: String,
        /// 是第几次尝试（从 0 起）：第一次的回答不能用时带拒因重答一次。
        attempt: u8,
    },
    /// 已有提案，差异标签打开着等待确认。
    Proposal(Proposal),
}

/// 等待确认的提案。
pub(super) struct Proposal {
    /// 要修改的文档。
    pub(super) doc: DocumentId,
    /// 生成提案时文档的版本号；确认时版本不同则放弃提案。
    revision: u64,
    /// 模型给出的修改。
    edits: Vec<InlineEdit>,
    /// 差异标签的文档编号。
    view: DocumentId,
    /// 来自终端会话的提案的编号（结果写入会话目录的 `results/<编号>.json`）；模型直接生成的
    /// 提案为 `None`。
    bridge: Option<String>,
}

/// 后台行内编辑请求的结果。
enum Outcome {
    /// 请求 `id` 有了回答：回答文本，或失败原因及提示中是否给出证书设置的入口。
    Inline(u64, Result<String, (String, bool)>),
}

impl App {
    /// `Ctrl+I`：打开行内 AI 编辑的输入条。
    ///
    /// 正在请求时再按一次取消；已有提案时先丢弃旧提案再输入新的指示。没有可编辑的文本、
    /// 文档只读或文件太大时说明原因。
    pub(in crate::app) fn open_inline_ai(&mut self) {
        if let Some(Inline::Requesting { cancel, .. }) = &self.ai.inline {
            cancel.cancel();
            self.ai.inline = None;
            self.flash(t!("ai-inline-cancelled"));
            self.relayout();
            self.request_redraw();
            return;
        }
        if let Some(Inline::Proposal(proposal)) = self.ai.inline.take() {
            self.finish_proposal(&proposal, Rejection::Superseded);
        }
        let Some(doc) = self.editor.active() else {
            self.flash(t!("ai-inline-no-document"));
            return;
        };
        let id = doc.id;
        if let Some(reason) = doc.readonly_reason() {
            self.notify(
                NoticeKind::Warning,
                t!("ai-inline-readonly", reason = reason),
            );
            return;
        }
        if doc.text().rope().is_none() {
            self.notify(NoticeKind::Warning, t!("ai-inline-large"));
            return;
        }
        self.finish_name_input();
        let field = TextField::default();
        self.open_prompt(PromptKind::AiInline { doc: id }, field);
    }

    /// 提交输入条中的指示，开始请求模型。
    ///
    /// 没有填写指示、未设置模型或文档已不可编辑时说明原因，不发送请求。
    pub(in crate::app) fn start_inline_ai(&mut self, doc: DocumentId, instruction: &str) {
        let instruction = instruction.trim();
        if instruction.is_empty() {
            self.flash(t!("ai-inline-need-instruction"));
            return;
        }
        self.begin_inline_request(doc, instruction, None, 0);
    }

    /// 向模型发送一次行内编辑请求（`attempt` 为第几次尝试）。
    ///
    /// `repair` 是上一次回答及其不能用的原因：附在输入后面让模型重答一次。未设置模型、文档
    /// 已不可编辑或文档已关闭时说明原因并返回。
    fn begin_inline_request(
        &mut self,
        doc: DocumentId,
        instruction: &str,
        repair: Option<(&str, &str)>,
        attempt: u8,
    ) {
        let Some(endpoint) = Endpoint::from_config(&self.config) else {
            let action = NoticeAction::ShowSetting(Setting::AiModel);
            self.notify_with(NoticeKind::Warning, t!("ai-inline-unset"), action);
            return;
        };
        let Some(context) = self.inline_context(doc, instruction) else {
            return;
        };
        let (system, mut input) = ai::inline_request(&context);
        if let Some((reply, reason)) = repair {
            input = ai::inline_repair(&input, reply, reason);
        }
        let id = self.ai.next;
        self.ai.next += 1;
        let cancel = Cancel::default();
        self.ai.inline = Some(Inline::Requesting {
            id,
            doc,
            cancel: cancel.clone(),
            instruction: instruction.to_owned(),
            attempt,
        });
        let sender = self.ai.results.0.clone();
        // 会话标识用文档的完整路径（未命名文档用名字）：同一文件的稳定前缀（规则 + `#Include`
        // 的库文件）不变，标识也不变，网关按它把请求粘到同一个上游账号，上游缓存才能命中。
        let scope = context.path.clone().unwrap_or_else(|| context.name.clone());
        self.spawn_blocking_then(UserEvent::AiInline, move || {
            // 以本应用的名称和版本表明客户端；`ai.headers` 中的同名请求头优先。
            let mut curl = crate::web::ai_curl();
            curl.args(["--user-agent", &format!("Winc/{}", winc_version::VERSION)]);
            let empty = t!("ai-inline-empty-reply").to_owned();
            let result = ai::complete(&endpoint, &system, &input, &scope, curl, &cancel)
                .map_err(|error| describe(error, endpoint.verify_certificate, &empty));
            let _ = sender.send(Outcome::Inline(id, result));
        });
        self.relayout();
        self.request_redraw();
    }

    /// 收集本次行内编辑发给模型的上下文；文档已关闭、只读或文件太大时返回 `None`。
    fn inline_context(&mut self, doc: DocumentId, instruction: &str) -> Option<InlineContext> {
        let document = self.editor.document(doc)?;
        if document.readonly_reason().is_some() || document.text().rope().is_none() {
            return None;
        }
        let text = document.text();
        let (end, total_lines) = (text.end_pos(), text.line_count());
        let selection = document.selection;
        let (from, to) = (selection.from(), selection.to());
        let (cursor_line, cursor_col) = text.pos_to_line_col(selection.head);
        let selected = if from < to {
            let take = (to - from).min(ai::INLINE_SELECTION_LIMIT);
            let mut text = text.substring(from, from + take);
            if take < to - from {
                text.push_str("\n[selection truncated]");
            }
            // 发给模型的文字统一用 LF：模型在 JSON 里通常只写 `\n`。
            text.replace("\r\n", "\n")
        } else {
            String::new()
        };
        let selection_lines = (from < to).then(|| {
            let (first, _) = text.pos_to_line_col(from);
            let (last, _) = text.pos_to_line_col(to.saturating_sub(1).max(from));
            (first + 1, last + 1)
        });
        let normalize = |text: String| text.replace("\r\n", "\n");
        let (content, excerpt) = if end <= ai::INLINE_CONTENT_LIMIT {
            (normalize(text.substring(0, end)), None)
        } else {
            // 长文件只发送选区起点或光标附近的窗口。
            let anchor = selection_lines.map_or(cursor_line, |(first, _)| first - 1);
            let window = ai::INLINE_WINDOW_LINES;
            let first = anchor.saturating_sub(window / 2);
            let last = (first + window).min(total_lines);
            let first = last.saturating_sub(window);
            let start = text.line_start(first);
            let stop = if last >= total_lines {
                end
            } else {
                text.line_start(last)
            };
            (
                normalize(text.substring(start, stop)),
                Some((first + 1, last)),
            )
        };
        let language = document.highlighter.language().id.to_owned();
        // AutoHotkey 文件：把 `#Include` 的库文件连同内容一起发送，模型才能按真实 API 修改。
        let references = match (language.as_str(), document.path.as_deref()) {
            ("autohotkey", Some(path)) if !winc_backend::is_remote(path) => {
                self.ai.includes.collect(path, &text.substring(0, end))
            }
            _ => Vec::new(),
        };
        Some(InlineContext {
            name: document.name().into_owned(),
            path: document
                .path
                .as_ref()
                .map(|path| path.display().to_string()),
            language,
            content,
            excerpt,
            total_lines,
            selection: selected,
            selection_lines,
            cursor_line: cursor_line + 1,
            cursor_col: cursor_col + 1,
            instruction: instruction.to_owned(),
            references,
        })
    }

    /// 收取后台行内编辑请求的结果（[`UserEvent::AiInline`]）。
    pub(in crate::app) fn poll_ai(&mut self) {
        while let Ok(outcome) = self.ai.results.1.try_recv() {
            match outcome {
                Outcome::Inline(id, result) => self.inline_replied(id, result),
            }
        }
    }

    /// 处理第 `id` 次请求的回答：已取消或已有新请求时丢弃；回答不能用时带拒因重答一次；
    /// 否则打开差异标签等待确认。
    fn inline_replied(&mut self, id: u64, result: Result<String, (String, bool)>) {
        let (doc, instruction, attempt) = match &self.ai.inline {
            Some(Inline::Requesting {
                id: current,
                doc,
                instruction,
                attempt,
                ..
            }) if *current == id => (*doc, instruction.clone(), *attempt),
            _ => return,
        };
        self.ai.inline = None;
        let reply = match result {
            Ok(reply) => reply,
            Err((error, certificate)) => {
                let message = t!("ai-inline-failed", error = error.as_str());
                if certificate {
                    let action = NoticeAction::ShowSetting(Setting::AiVerifyCertificate);
                    self.notify_with(NoticeKind::Error, message, action);
                } else {
                    self.notify(NoticeKind::Error, message);
                }
                self.relayout();
                self.request_redraw();
                return;
            }
        };
        match self.propose_inline(doc, &reply) {
            Ok(()) => {}
            // 第一次的回答不能用：把回答和拒因告诉模型，让它重答一次。
            Err(message) if attempt == 0 => {
                self.begin_inline_request(doc, &instruction, Some((&reply, &message)), 1);
                return;
            }
            Err(message) => self.notify(NoticeKind::Warning, message),
        }
        self.relayout();
        self.request_redraw();
    }

    /// 把模型回答中的修改应用在当前文档文字上，打开差异标签并登记提案。
    ///
    /// 文档在请求期间被修改时以现在的文字为准：修改的原文仍能唯一找到才提出提案。
    fn propose_inline(&mut self, doc: DocumentId, reply: &str) -> Result<(), String> {
        self.propose_inline_for(doc, reply, None)
    }

    /// 同 [`App::propose_inline`]，`bridge` 是来自终端会话的提案的编号。
    pub(super) fn propose_inline_for(
        &mut self,
        doc: DocumentId,
        reply: &str,
        bridge: Option<String>,
    ) -> Result<(), String> {
        let edits = ai::parse_inline_edits(reply)
            .map_err(|error| t!("ai-inline-bad-reply", reason = describe_inline(error)))?;
        if edits.is_empty() {
            return Err(t!("ai-inline-empty-edits").to_owned());
        }
        let Some(document) = self.editor.document(doc) else {
            return Err(t!("ai-inline-document-closed").to_owned());
        };
        if let Some(reason) = document.readonly_reason() {
            return Err(t!("ai-inline-readonly", reason = reason));
        }
        let Some(rope) = document.text().rope() else {
            return Err(t!("ai-inline-large").to_owned());
        };
        let old = rope.to_string();
        let new = ai::apply_inline_edits(&old, &edits)
            .map_err(|error| t!("ai-inline-bad-reply", reason = describe_inline(error)))?;
        if new == old {
            return Err(t!("ai-inline-no-change").to_owned());
        }
        let (revision, language, name, path) = (
            document.revision,
            document.highlighter.language(),
            document.name().into_owned(),
            document.path.clone(),
        );
        let before = DiffSide::new(t!("ai-inline-side-before"), &old, None, language);
        // 右侧是收到的回答时的快照，不是工作区里的文件：`path` 必须为空，否则绘制时每帧的
        // `sync_diff_source` 会把右侧换成当前文档内容（显示成「无差异」），而确认时应用的仍是
        // 提案里的修改。`snapshot_path` 只用于标签图标与「打开文件」。
        let after = DiffSide::new(t!("ai-inline-side-after"), &new, None, language);
        let mut view = DiffView::new_with(before, after, self.editor.diff_indent_heuristic);
        // 提案不随文档的编辑重新比较。
        view.source = None;
        if path.is_some() {
            view.snapshot_path = path;
        }
        let title = t!("ai-inline-diff-title", name = name.as_str());
        let index = self.editor.show_diff(&title, view);
        let view_id = self.editor.documents[index].id;
        self.ai.inline = Some(Inline::Proposal(Proposal {
            doc,
            revision,
            edits,
            view: view_id,
            bridge,
        }));
        self.set_focus(Focus::Editor);
        self.relayout();
        self.show_first_hunk(index);
        self.request_redraw();
        Ok(())
    }

    /// 返回正在等待确认的提案；差异标签已经不在或当前没有提案时为 `None`。
    pub(in crate::app) fn inline_proposal_active(&self) -> bool {
        match &self.ai.inline {
            Some(Inline::Proposal(proposal)) => self.editor.document(proposal.view).is_some(),
            _ => false,
        }
    }

    /// 是否正在等待模型回答（状态栏据此显示进度）。
    pub(in crate::app) fn inline_requesting(&self) -> bool {
        matches!(self.ai.inline, Some(Inline::Requesting { .. }))
    }

    /// 返回正在等待确认的提案所在的差异标签编号；没有提案时为 `None`。
    pub(in crate::app) fn inline_proposal_view(&self) -> Option<DocumentId> {
        match &self.ai.inline {
            Some(Inline::Proposal(proposal)) if self.editor.document(proposal.view).is_some() => {
                Some(proposal.view)
            }
            _ => None,
        }
    }

    /// `Enter`：把提案作为一次可撤销的编辑应用到源文档，关闭差异标签。
    pub(in crate::app) fn accept_inline_ai(&mut self) {
        let Some(Inline::Proposal(proposal)) = self.ai.inline.take() else {
            return;
        };
        let verdict = match self.apply_proposal(&proposal) {
            Ok(count) => {
                self.flash(t!("ai-inline-applied", count = count));
                Rejection::Applied(count)
            }
            Err(message) => {
                self.notify(NoticeKind::Warning, message.clone());
                Rejection::Failed(message)
            }
        };
        self.finish_proposal(&proposal, verdict);
    }

    /// `Esc`：拒绝提案，关闭差异标签，不改动文档。
    pub(in crate::app) fn reject_inline_ai(&mut self) {
        let Some(Inline::Proposal(proposal)) = self.ai.inline.take() else {
            return;
        };
        self.flash(t!("ai-inline-rejected"));
        self.finish_proposal(&proposal, Rejection::Rejected);
    }

    /// 差异标签被用户关闭或提案作废时丢弃提案。
    pub(in crate::app) fn sync_inline_ai(&mut self) {
        let stale = match &self.ai.inline {
            Some(Inline::Proposal(proposal)) => self.editor.document(proposal.view).is_none(),
            _ => false,
        };
        if stale && let Some(Inline::Proposal(proposal)) = self.ai.inline.take() {
            self.finish_proposal(&proposal, Rejection::Rejected);
        }
    }

    /// 把提案中的修改应用到源文档，返回修改的处数；文档已关闭、只读或在等待确认时被修改过
    /// 则返回原因，不改动文档。
    fn apply_proposal(&mut self, proposal: &Proposal) -> Result<usize, String> {
        let Some(document) = self.editor.document_mut(proposal.doc) else {
            return Err(t!("ai-inline-document-closed").to_owned());
        };
        if let Some(reason) = document.readonly_reason() {
            return Err(t!("ai-inline-readonly", reason = reason));
        }
        if document.revision != proposal.revision {
            return Err(t!("ai-inline-changed").to_owned());
        }
        let (old, selection) = {
            let text = document.text();
            (text.substring(0, text.end_pos()), document.selection)
        };
        let new = ai::apply_inline_edits(&old, &proposal.edits)
            .map_err(|error| t!("ai-inline-bad-reply", reason = describe_inline(error)))?;
        let changes = line_changes(&old, &new);
        if !changes.is_empty() {
            document.apply(Transaction::new(
                changes,
                selection,
                selection,
                EditKind::Other,
            ));
        }
        Ok(proposal.edits.len())
    }

    /// 关闭提案的差异标签，回到要修改的文档；来自终端会话的提案把结果写回结果文件。
    fn finish_proposal(&mut self, proposal: &Proposal, verdict: Rejection) {
        self.close_inline_view(proposal);
        // 回到被修改的文档：`Editor::bring` 只把文档放进前台窗格的标签（返回标签序号），不切换
        // 活动标签；平着关闭排在最后的差异标签时，活动标签会先落到相邻的标签上。
        if let Some(index) = self
            .editor
            .documents
            .iter()
            .position(|doc| doc.id == proposal.doc)
        {
            self.activate_tab(index);
        }
        self.report_bridge(proposal, verdict);
        self.relayout();
        self.request_redraw();
    }

    /// 关闭提案的差异标签（已关闭时什么也不做）。
    fn close_inline_view(&mut self, proposal: &Proposal) {
        let Some(index) = self
            .editor
            .documents
            .iter()
            .position(|doc| doc.id == proposal.view)
        else {
            return;
        };
        self.editor.close(index);
    }
}

/// 提案的结果：应用了几处修改、被拒绝，或无法应用及原因。
pub(super) enum Rejection {
    /// 已应用，附修改的处数。
    Applied(usize),
    /// 用户拒绝，或差异标签已关闭。
    Rejected,
    /// 新的指示替换了旧提案。
    Superseded,
    /// 无法应用及原因。
    Failed(String),
}

/// 返回修改无法定位或应用的原因（用于提示条的文字）。
pub(super) fn describe_inline(error: InlineError) -> String {
    match error {
        InlineError::Format => t!("ai-inline-error-format").to_owned(),
        InlineError::Missing(n) => t!("ai-inline-error-missing", n = n),
        InlineError::EmptyFind(n) => t!("ai-inline-error-empty-find", n = n),
        InlineError::NotFound(n) => t!("ai-inline-error-not-found", n = n),
        InlineError::Ambiguous(n, count) => t!("ai-inline-error-ambiguous", n = n, count = count),
        InlineError::Overlap => t!("ai-inline-error-overlap").to_owned(),
    }
}

/// 返回调用模型失败的原因，以及提示中是否给出证书设置的入口。
///
/// `empty` 是响应中没有生成文本时的说明（各功能自己的措辞）。只在验证开着、失败于验证服务器
/// 证书时给出入口：`curl` 以退出码 60 报告证书无法验证，7.62 以前的版本对主机名不符报告 51。
pub(in crate::app) fn describe(error: AiError, verify: bool, empty: &str) -> (String, bool) {
    let certificate = verify
        && matches!(
            &error,
            AiError::Send(SendError::Curl {
                code: Some(51 | 60),
                ..
            })
        );
    let message = match error {
        AiError::Send(e) => super::editor::http::send_error(&e),
        AiError::Status(status, Some(message)) => format!("HTTP {status}: {message}"),
        AiError::Status(status, None) => format!("HTTP {status}"),
        AiError::Empty => empty.to_owned(),
    };
    (message, certificate)
}

/// 行内编辑输入条上提交的指示需要 `TextField` 与 `PromptKind`；此处导入以免模块头部再列一遍。
use crate::field::TextField;

#[cfg(test)]
mod tests;
