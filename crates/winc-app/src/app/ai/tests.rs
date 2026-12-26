//! 行内 AI 编辑与终端会话交换上下文的测试：上下文内容、长文件的窗口、提案的差异确认流程
//! （接受、拒绝、文档已改动时放弃），以及终端会话提出提案后的结果回传。

#![allow(clippy::disallowed_methods, reason = "测试的临时目录只在本机")]

use super::*;

use std::path::PathBuf;

use winc_config::{Config, Json};
use winc_core::Selection;
use winc_editor::Editor;
use winc_editor::format::Cancel;

/// 返回打开了未命名文档 `title`（内容为 `text`）的应用和文档编号。
fn app_with(title: &str, text: &str) -> (App, DocumentId) {
    let mut editor = Editor::default();
    let index = editor.open_untitled_with(title, text);
    let id = editor.documents[index].id;
    (App::for_test(editor, Config::default()), id)
}

/// 返回文档的全文。
fn text(app: &App, id: DocumentId) -> String {
    let doc = app.editor.document(id).unwrap();
    doc.text().substring(0, doc.text().end_pos())
}

/// 选中字符范围 `range`，返回文档编号。
fn select(app: &mut App, id: DocumentId, anchor: usize, head: usize) {
    app.editor.document_mut(id).unwrap().selection = Selection { anchor, head };
}

/// 把回答当成第 `id` 次请求的结果交给 `inline_replied`。
fn reply(app: &mut App, doc: DocumentId, reply: &str) {
    let id = app.ai.next;
    app.ai.next += 1;
    app.ai.inline = Some(Inline::Requesting {
        id,
        doc,
        cancel: Cancel::default(),
        instruction: "test".into(),
        attempt: 0,
    });
    app.inline_replied(id, Ok(reply.to_owned()));
}

const TWO_LINES: &str = "let a = 1;\nlet b = 2;\n";

#[test]
fn context_sends_the_whole_small_file_with_selection_and_cursor() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    select(&mut app, id, 11, 21);
    let context = app.inline_context(id, "  rename b  ").unwrap();
    assert_eq!(context.name, "main.rs");
    assert_eq!(context.path, None);
    assert_eq!(context.content, TWO_LINES);
    assert_eq!(context.excerpt, None);
    assert_eq!(context.total_lines, 3);
    assert_eq!(context.selection, "let b = 2;");
    assert_eq!(context.selection_lines, Some((2, 2)));
    assert_eq!((context.cursor_line, context.cursor_col), (2, 11));
    assert_eq!(context.instruction, "  rename b  ");
    assert!(context.references.is_empty());
    let (system, input) = ai::inline_request(&context);
    assert!(system.contains("\"edits\""), "{system}");
    assert!(
        input.contains("<selection>\nlet b = 2;\n</selection>"),
        "{input}"
    );
    assert!(input.contains("Instruction:\nrename b"), "{input}");
}

#[test]
fn context_window_keeps_the_window_around_the_selection_in_a_long_file() {
    // 2 万行、10 万个字符：超过整篇发送的上限。
    let text = "aaaa\n".repeat(20_000);
    let (mut app, id) = app_with("big.txt", &text);
    // 第 10000 行的行首（每行 5 个字符）。
    select(&mut app, id, 10_000 * 5, 10_000 * 5);
    let context = app.inline_context(id, "x").unwrap();
    assert_eq!(context.excerpt, Some((9901, 10100)));
    assert_eq!(context.content, "aaaa\n".repeat(200));
    assert_eq!(context.cursor_line, 10_001);
}

#[test]
fn proposal_opens_a_diff_tab_and_accept_applies_every_edit_at_once() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"},{"find":"let b = 2;","replace":"let b = 20;"}]}"#,
    );
    assert!(app.inline_proposal_active());
    let view = app.inline_proposal_view().unwrap();
    assert!(app.editor.document(view).unwrap().diff.is_some());
    // 确认之前文档不变。
    assert_eq!(text(&app, id), TWO_LINES);

    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\nlet b = 20;\n");
    assert!(app.editor.document(view).is_none(), "差异标签应已关闭");
    assert!(!app.inline_proposal_active());
    assert_eq!(
        app.editor.active().map(|doc| doc.id),
        Some(id),
        "应回到被修改的文档"
    );
}

/// 多标签时接受提案后应回到被修改的标签：差异标签排在最后，关闭它时活动标签会先落到相邻的
/// 标签上，不能把它留在那里。
#[test]
fn accepting_a_proposal_returns_to_the_edited_tab_among_others() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    app.editor.open_untitled_with("other.rs", "fn other() {}\n");
    app.editor.open_untitled_with("third.rs", "fn third() {}\n");
    // 用户回到要编辑的标签（第一个）再按 Ctrl+I。
    let target = app
        .editor
        .documents
        .iter()
        .position(|doc| doc.id == id)
        .unwrap();
    app.activate_tab(target);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    );
    assert!(app.inline_proposal_active());
    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\nlet b = 2;\n");
    assert_eq!(
        app.editor.active().map(|doc| doc.id),
        Some(id),
        "接受后应回到被修改的文档"
    );
}

/// 拒绝提案同样回到被修改的标签。
#[test]
fn rejecting_a_proposal_returns_to_the_edited_tab_among_others() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    app.editor.open_untitled_with("other.rs", "fn other() {}\n");
    let target = app
        .editor
        .documents
        .iter()
        .position(|doc| doc.id == id)
        .unwrap();
    app.activate_tab(target);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    );
    app.reject_inline_ai();
    assert_eq!(text(&app, id), TWO_LINES);
    assert_eq!(app.editor.active().map(|doc| doc.id), Some(id));
}

#[test]
fn acceptance_is_a_single_undoable_edit() {
    use winc_editor::Command;
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"},{"find":"let b = 2;","replace":"let b = 20;"}]}"#,
    );
    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\nlet b = 20;\n");
    app.run(Command::Undo);
    assert_eq!(text(&app, id), TWO_LINES, "一次撤销应回到两处修改之前");
}

#[test]
fn open_inline_ai_opens_the_prompt_for_editable_text_and_refuses_output_tabs() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    app.open_inline_ai();
    assert!(app.bars.goto_input.is_some());
    assert_eq!(app.bars.prompt_kind, PromptKind::AiInline { doc: id });

    let mut editor = Editor::default();
    editor.show_output("out", "hello");
    let mut app = App::for_test(editor, Config::default());
    app.open_inline_ai();
    assert!(app.bars.goto_input.is_none(), "只读的输出标签不开输入条");
}

#[test]
fn start_inline_ai_needs_an_instruction_and_a_configured_model() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    app.start_inline_ai(id, "   ");
    assert!(!app.inline_requesting());
    app.start_inline_ai(id, "rename a");
    // 默认配置没有设置模型：提示原因，不发送请求。
    assert!(!app.inline_requesting());
}

#[test]
fn proposal_rejects_without_touching_the_document() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    );
    let view = app.inline_proposal_view().unwrap();
    app.reject_inline_ai();
    assert_eq!(text(&app, id), TWO_LINES);
    assert!(app.editor.document(view).is_none());
    assert!(!app.inline_proposal_active());
}

#[test]
fn accept_discards_the_proposal_when_the_document_changed() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    );
    let view = app.inline_proposal_view().unwrap();
    // 用户切到原文档改了一个字符以后再来确认。
    {
        let doc = app.editor.document_mut(id).unwrap();
        let change = winc_core::Change {
            start: 0,
            removed: "l".into(),
            inserted: "L".into(),
        };
        doc.apply(Transaction::new(
            vec![change],
            Selection::point(0),
            Selection::point(0),
            EditKind::Other,
        ));
    }
    let changed = text(&app, id);
    assert_eq!(changed, "Let a = 1;\nlet b = 2;\n");
    app.accept_inline_ai();
    assert_eq!(text(&app, id), changed, "提案应被放弃，不改动文档");
    assert!(app.editor.document(view).is_none());
}

#[test]
fn ambiguous_find_reports_and_opens_no_diff() {
    let (mut app, id) = app_with("main.rs", "a\na\n");
    reply(&mut app, id, r#"{"edits":[{"find":"a","replace":"b"}]}"#);
    assert!(!app.inline_proposal_active());
    assert_eq!(text(&app, id), "a\na\n");
    // 界面上只留下一条提示；文档本身没有被改动。
    assert!(app.editor.documents.iter().all(|doc| doc.diff.is_none()));
}

#[test]
fn closing_the_diff_tab_discards_the_proposal() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    );
    let view = app.inline_proposal_view().unwrap();
    let index = app
        .editor
        .documents
        .iter()
        .position(|doc| doc.id == view)
        .unwrap();
    app.editor.close(index);
    app.sync_inline_ai();
    assert!(!app.inline_proposal_active());
    app.accept_inline_ai();
    assert_eq!(text(&app, id), TWO_LINES);
}

/// 文件是 CRLF、模型在 JSON 里写 LF（最常见的失败）：照样找到并应用，文档保持 CRLF；
/// 发给模型的上下文统一是 LF。
#[test]
fn crlf_document_accepts_lf_find_and_keeps_its_line_endings() {
    const CRLF: &str = "let a = 1;\r\nlet b = 2;\r\n";
    let (mut app, id) = app_with("main.rs", CRLF);
    let context = app.inline_context(id, "x").unwrap();
    assert!(!context.content.contains('\r'), "{:?}", context.content);
    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;\nlet b = 2;","replace":"let a = 10;\nlet b = 20;"}]}"#,
    );
    assert!(app.inline_proposal_active());
    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\r\nlet b = 20;\r\n");
}

/// 用本地假的 Chat Completions 服务器跑完整请求：第一次回答的原文找不到，Winc 把被拒的回答
/// 与拒因带回让模型重答一次，第二次可用的修改进入差异确认。
#[test]
fn unusable_reply_is_retried_once_with_the_reason() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    use winc_config::AiProtocol;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let replies = [
        r#"{"edits":[{"find":"NOT IN THE FILE","replace":"x"}]}"#,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    ];
    let server = std::thread::spawn(move || {
        let mut requests: Vec<String> = Vec::new();
        for reply in replies {
            let deadline = Instant::now() + Duration::from_secs(20);
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break Some(stream),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break None,
                }
            };
            let Some(mut stream) = stream else { break };
            stream.set_nonblocking(false).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0usize;
            let mut expect = false;
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                if lower.starts_with("expect:") {
                    expect = true;
                }
            }
            if expect {
                stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                stream.flush().unwrap();
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            requests.push(String::from_utf8_lossy(&body).into_owned());
            let payload = Json::object([(
                "choices",
                Json::Array(vec![Json::object([(
                    "message",
                    Json::object([("content", Json::String(reply.to_owned()))]),
                )])]),
            )])
            .compact();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
        requests
    });

    let config = Config {
        ai_protocol: Some(AiProtocol::ChatCompletions),
        ai_base_url: Some(format!("http://127.0.0.1:{port}")),
        ai_model: Some("m".into()),
        ai_timeout: Some(10),
        ..Config::default()
    };
    let mut editor = Editor::default();
    let index = editor.open_untitled_with("main.rs", TWO_LINES);
    let id = editor.documents[index].id;
    let mut app = App::for_test(editor, config);

    // 测试里后台任务同步执行：重答完成后提案已经打开。
    app.start_inline_ai(id, "rename a");
    assert!(app.inline_proposal_active(), "重答成功后应打开差异标签");
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2, "应发出两次请求");
    assert!(
        !requests[0].contains("rejected and NOT applied"),
        "第一次是原始请求：{}",
        requests[0]
    );
    assert!(
        requests[1].contains("rejected and NOT applied")
            && requests[1].contains("Reason: ")
            && requests[1].contains("NOT IN THE FILE"),
        "第二次应带上被拒的回答和拒因：{}",
        requests[1]
    );

    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\nlet b = 2;\n");
}

/// 在临时目录 `files` 里建一个项目，打开其中的 `main.ahk`；返回目录、文档编号与应用。
fn ahk_project(name: &str, files: &[(&str, &str)]) -> (PathBuf, DocumentId, App) {
    let dir = std::env::temp_dir().join(format!("winc-ai-includes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let mut editor = Editor::default();
    editor.open_folder(&dir).unwrap();
    let index = editor.open(&dir.join("main.ahk"));
    let id = editor.documents[index].id;
    (dir, id, App::for_test(editor, Config::default()))
}

/// AutoHotkey 文件：`#Include` 的库文件内容随系统指示一起发送；库文件在磁盘上变了，下一次
/// 请求发送新内容（缓存按文件戳失效）。
#[test]
fn ahk_document_sends_the_included_library_content_in_the_system_prompt() {
    let (dir, id, mut app) = ahk_project(
        "basic",
        &[
            ("lib.ahk", "class Json {\n  static Doc(text) => text\n}\n"),
            (
                "main.ahk",
                "#Include *i lib.ahk\n#Include missing.ahk\nMsgBox Json.Doc('x')\n",
            ),
        ],
    );
    let context = app.inline_context(id, "x").unwrap();
    assert_eq!(context.language, "autohotkey");
    assert_eq!(context.references.len(), 1, "{:?}", context.references);
    assert_eq!(context.references[0].name, "lib.ahk");
    assert!(context.references[0].path.ends_with("lib.ahk"));
    assert_eq!(
        context.references[0].content,
        "class Json {\n  static Doc(text) => text\n}\n"
    );
    let (system, _) = ai::inline_request(&context);
    assert!(
        system.contains("<included_file name=\"lib.ahk\""),
        "{system}"
    );
    assert!(system.contains("static Doc(text) => text"), "{system}");

    // 改了库文件（长度也变，不依赖修改时间的精度）：下一次请求发送新内容。
    std::fs::write(
        dir.join("lib.ahk"),
        "class Json {\n  static Doc(text) => text\n  static Parse() => 1\n}\n",
    )
    .unwrap();
    let context = app.inline_context(id, "x").unwrap();
    assert!(
        context.references[0].content.contains("static Parse"),
        "{:?}",
        context.references[0].content
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 引用文件自己的 `#Include` 也展开；循环引用不重复、不死循环，同一文件只发送一次。
#[test]
fn ahk_includes_are_followed_recursively_and_once() {
    let (dir, id, mut app) = ahk_project(
        "recursive",
        &[
            ("a.ahk", "#Include b.ahk\nexec_a()\n"),
            ("b.ahk", "#Include a.ahk\n#Include c.ahk\nexec_b()\n"),
            ("c.ahk", "exec_c()\n"),
            ("main.ahk", "#Include a.ahk\n#Include c.ahk\nmain()\n"),
        ],
    );
    let context = app.inline_context(id, "x").unwrap();
    let names: Vec<&str> = context
        .references
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["a.ahk", "c.ahk", "b.ahk"], "{names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 非 AutoHotkey 文件不会因为正文里有 `#Include` 字样就去读那些文件。
#[test]
fn non_ahk_documents_do_not_resolve_includes() {
    let (dir, id, mut app) = ahk_project("other", &[("main.ahk", "x\n"), ("lib.ahk", "y\n")]);
    // 同一个目录里打开一个 .rs 文件，正文写着 `#Include lib.ahk`。
    std::fs::write(dir.join("other.rs"), "#Include lib.ahk\n").unwrap();
    let index = app.editor.open(&dir.join("other.rs"));
    let rust = app.editor.documents[index].id;
    let _ = id;
    let context = app.inline_context(rust, "x").unwrap();
    assert_eq!(context.language, "rust");
    assert!(context.references.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 有路径的文件：绘制差异时每帧都会调用 `sync_diff_source`，右侧是提案快照，不能被当成工作区
/// 文件换成当前内容（否则界面显示「无差异」，确认后却真地改了文档）。
#[test]
fn proposal_diff_keeps_the_change_for_a_file_on_disk() {
    let dir = std::env::temp_dir().join(format!("winc-ai-diff-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.rs");
    std::fs::write(&file, TWO_LINES).unwrap();
    let mut editor = Editor::default();
    editor.open_folder(&dir).unwrap();
    let index = editor.open(&file);
    let id = editor.documents[index].id;
    let mut app = App::for_test(editor, Config::default());

    reply(
        &mut app,
        id,
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    );
    let view = app.inline_proposal_view().unwrap();
    let index = app
        .editor
        .documents
        .iter()
        .position(|doc| doc.id == view)
        .unwrap();
    app.sync_diff_source(index);

    {
        let doc = app.editor.document(view).unwrap();
        let diff = doc.diff.as_deref().unwrap();
        assert!(!diff.is_identical(), "提案的修改应仍在差异里");
        assert_eq!(diff.new.title, "AI 建议");
        assert_eq!(diff.new.path, None);
        assert!(diff.new.text.to_string().contains("let a = 10;"));
    }

    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\nlet b = 2;\n");
    let _ = std::fs::remove_dir_all(&dir);
}
