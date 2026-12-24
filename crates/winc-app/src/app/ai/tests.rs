//! 行内 AI 编辑与终端会话交换上下文的测试：上下文内容、长文件的窗口、提案的差异确认流程
//! （接受、拒绝、文档已改动时放弃），以及终端会话提出提案后的结果回传。

#![allow(clippy::disallowed_methods, reason = "测试的临时目录只在本机")]

use super::*;

use std::path::PathBuf;

use winc_config::{Config, Json};
use winc_core::Selection;
use winc_editor::Editor;
use winc_editor::ai::ReferenceKind;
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

#[test]
fn context_json_has_null_workspace_and_reports_the_selection() {
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    select(&mut app, id, 11, 21);
    let context = app.bridge_context();
    assert_eq!(context.get("workspace"), Some(&Json::Null));
    assert_eq!(
        context
            .get("folders")
            .and_then(Json::as_array)
            .map(<[Json]>::len),
        Some(0)
    );
    let active = context.get("active").unwrap();
    assert_eq!(active.get("path"), Some(&Json::Null));
    assert_eq!(active.get("name"), Some(&Json::String("main.rs".into())));
    assert_eq!(active.get("dirty"), Some(&Json::Bool(false)));
    let selection = active.get("selection").unwrap();
    assert_eq!(
        selection.get("text").and_then(Json::as_str),
        Some("let b = 2;")
    );
    let start = selection.get("start").unwrap();
    assert_eq!(start.get("line").and_then(Json::as_number), Some(2.0));
    assert_eq!(start.get("column").and_then(Json::as_number), Some(1.0));
    let cursor = active.get("cursor").unwrap();
    assert_eq!(cursor.get("line").and_then(Json::as_number), Some(2.0));
    assert_eq!(cursor.get("column").and_then(Json::as_number), Some(11.0));
    let open = context.get("open").and_then(Json::as_array).unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].get("active"), Some(&Json::Bool(true)));
}

#[test]
fn no_selection_is_written_as_null() {
    let (app, _) = app_with("main.rs", TWO_LINES);
    let context = app.bridge_context();
    let active = context.get("active").unwrap();
    assert_eq!(active.get("selection"), Some(&Json::Null));
}

#[test]
fn context_json_names_the_workspace_and_resolves_relative_paths() {
    let dir = std::env::temp_dir().join(format!("winc-ai-workspace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let file = dir.join("src").join("main.rs");
    std::fs::write(&file, TWO_LINES).unwrap();

    let mut editor = Editor::default();
    editor.open_folder(&dir).unwrap();
    let index = editor.open(&file);
    let id = editor.documents[index].id;
    let app = App::for_test(editor, Config::default());

    let context = app.bridge_context();
    let root = context.get("workspace").and_then(Json::as_str).unwrap();
    assert_eq!(
        std::path::Path::new(root).file_name(),
        dir.file_name(),
        "workspace = {root}"
    );
    let folders = context.get("folders").and_then(Json::as_array).unwrap();
    assert_eq!(folders.len(), 1);
    let active = context.get("active").unwrap();
    let path = active.get("path").and_then(Json::as_str).unwrap();
    assert!(path.ends_with("main.rs"), "path = {path}");
    assert_eq!(active.get("language").and_then(Json::as_str), Some("rust"));

    // 相对路径的提案按工作区根目录解析；AI 终端的工作目录就是工作区根。
    assert_eq!(app.bridge_target_path("src/main.rs"), PathBuf::from(path));
    assert_eq!(app.ai_terminal_cwd(&dir), PathBuf::from(root));
    // 打开的文档有真正的路径，与未命名文档区分开。
    assert_eq!(app.editor.active().map(|doc| doc.id), Some(id));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 创建本测试专用的会话目录（已有的先清空）。
fn bridge_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("winc-ai-bridge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("proposals")).unwrap();
    std::fs::create_dir_all(dir.join("results")).unwrap();
    dir
}

#[test]
fn bridge_context_file_is_written_when_it_changes_and_left_alone_otherwise() {
    let dir = bridge_dir("context");
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    app.ai.bridge.dir = Some(dir.clone());
    app.write_bridge_context();
    let path = dir.join("context.json");
    let first = std::fs::read_to_string(&path).unwrap();
    assert!(first.contains("\"name\": \"main.rs\""), "{first}");

    // 手动加上标记：状态不变时再次调用不得重写文件（标记应保留）。
    std::fs::write(&path, format!("{first}MARK")).unwrap();
    app.write_bridge_context();
    assert!(std::fs::read_to_string(&path).unwrap().ends_with("MARK"));

    // 改变了选区：指纹变了，重新写入完整内容，标记消失。
    select(&mut app, id, 0, 3);
    app.write_bridge_context();
    let updated = std::fs::read_to_string(&path).unwrap();
    assert!(updated.contains("\"text\": \"let\""), "{updated}");
    assert!(!updated.ends_with("MARK"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 读取结果文件中的 `status`。
fn result_status(dir: &std::path::Path, id: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("results").join(format!("{id}.json"))).ok()?;
    Json::parse(&text)?
        .get("status")
        .and_then(Json::as_str)
        .map(str::to_owned)
}

#[test]
fn terminal_proposal_goes_through_the_same_confirmation_and_writes_the_result() {
    let dir = bridge_dir("apply");
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    app.ai.bridge.dir = Some(dir.clone());
    std::fs::write(
        dir.join("proposals").join("p1.json"),
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    )
    .unwrap();

    app.scan_bridge();
    assert!(app.inline_proposal_active());
    assert_eq!(result_status(&dir, "p1").as_deref(), Some("previewing"));

    app.accept_inline_ai();
    assert_eq!(text(&app, id), "let a = 10;\nlet b = 2;\n");
    assert_eq!(result_status(&dir, "p1").as_deref(), Some("applied"));

    // 同一个文件不再处理第二遍。
    app.scan_bridge();
    assert!(!app.inline_proposal_active());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn terminal_proposal_rejected_and_unknown_file_report_their_result() {
    let dir = bridge_dir("reject");
    let (mut app, _id) = app_with("main.rs", TWO_LINES);
    app.ai.bridge.dir = Some(dir.clone());
    std::fs::write(
        dir.join("proposals").join("p2.json"),
        r#"{"edits":[{"find":"let a = 1;","replace":"let a = 10;"}]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("proposals").join("p3.json"),
        r#"{"file":"other.rs","edits":[{"find":"a","replace":"b"}]}"#,
    )
    .unwrap();

    app.scan_bridge();
    // p3 指定的文件没有打开：直接报错；p2 打开差异等待确认。
    assert_eq!(result_status(&dir, "p3").as_deref(), Some("error"));
    assert!(app.inline_proposal_active());
    app.reject_inline_ai();
    assert_eq!(result_status(&dir, "p2").as_deref(), Some("rejected"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn context_json_wire_shape_matches_the_pi_extension() {
    // pi 端的 `winc-bridge.ts` 读的就是这些键名与层级；两边各自对着同一份形状断言。
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    select(&mut app, id, 11, 21);
    let text = app.bridge_context().write(2);
    for expected in [
        "\"workspace\": null",
        "\"folders\": []",
        "\"name\": \"main.rs\"",
        "\"path\": null",
        "\"revision\": 0",
        "\"cursor\": {",
        "\"column\": 11",
        "\"line\": 2",
        "\"selection\": {",
        "\"text\": \"let b = 2;\"",
        "\"open\": [",
        "\"active\": true",
        "\"version\": 1",
        "\"includes\": []",
    ] {
        assert!(text.contains(expected), "{expected} 不在 {text} 中");
    }
}

/// 两个窗口各有一个会话目录，目录里有 `proposals/` 与 `results/`；同一窗口重复取到的是同一个目录。
#[test]
fn each_window_gets_its_own_session_directory() {
    let (mut first, _) = app_with("a.rs", TWO_LINES);
    let (mut second, _) = app_with("b.rs", TWO_LINES);
    let a = first.bridge_dir();
    let b = second.bridge_dir();
    assert_ne!(a, b, "不同窗口不共用会话目录");
    assert_eq!(first.bridge_dir(), a, "同一窗口复用同一目录");
    assert!(a.join("proposals").is_dir() && a.join("results").is_dir());
    assert!(b.join("proposals").is_dir() && b.join("results").is_dir());
    assert!(a.to_string_lossy().contains("winc-ai"), "{}", a.display());
    assert!(a.starts_with(std::env::temp_dir()));
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// 端到端：Winc 写出的 context.json 交给真实的 pi 扩展 `winc-bridge.ts`（经 jiti 加载），
/// 扩展从注入的选区里取原文提出修改，Winc 扫描提案、在差异里确认后写入结果，扩展的工具读回
/// `applied`。
///
/// 需要本机有 `node` 且装了 pi 的全局扩展；两者缺一时跳过（CI 上没有这个扩展）。
#[test]
fn pi_extension_and_winc_apply_an_edit_end_to_end() {
    let Some((extension, loader)) = pi_extension() else {
        eprintln!("跳过：本机没有 node 或 pi 的 winc-bridge 扩展");
        return;
    };
    let dir = bridge_dir("e2e");
    let (mut app, id) = app_with("main.rs", TWO_LINES);
    select(&mut app, id, 11, 21);
    app.ai.bridge.dir = Some(dir.clone());
    app.write_bridge_context();

    let driver = dir.join("driver.cjs");
    std::fs::write(&driver, DRIVER_JS).unwrap();
    let mut child = match std::process::Command::new("node")
        .arg(&driver)
        .arg(&extension)
        .arg(&loader)
        .env("WINC_AI_DIR", &dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            eprintln!("跳过：无法运行 node：{error}");
            return;
        }
    };

    // pi 扩展写入提案：Winc 扫描到以后出现在差异里等待确认。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.inline_proposal_active() {
        app.scan_bridge();
        assert!(
            std::time::Instant::now() < deadline,
            "等不到 pi 扩展的提案（stderr: {:?}）",
            child.stderr.take().map(|mut e| {
                let mut text = String::new();
                let _ = std::io::Read::read_to_string(&mut e, &mut text);
                text
            })
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    app.accept_inline_ai();

    let output = child.wait_with_output().expect("等 node 结束");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stderr: {stderr}");
    eprintln!("pi e2e: {stdout}");
    assert!(
        stdout.contains("\"find\":\"let b = 2;\""),
        "stdout: {stdout}"
    );
    assert!(
        stdout.contains("\"status\":\"applied\""),
        "stdout: {stdout}"
    );
    assert_eq!(text(&app, id), "let a = 1;\nlet b = 20;\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 驱动 pi 扩展的 node 脚本：加载 `winc-bridge.ts`，从注入的系统提示里取选区，用它提出修改，
/// 等 Winc 写回结果后把状态打印成一行 JSON。
const DRIVER_JS: &str = r#"
const [extension, loader] = process.argv.slice(2);
const jiti = require(loader);
const mod = jiti(extension);
const factory = mod.default ?? mod;
const handlers = new Map();
const tools = new Map();
factory({
  on: (event, handler) => handlers.set(event, handler),
  registerTool: (def) => tools.set(def.name, def),
  registerCommand: () => {},
});
(async () => {
  const ui = { setStatus() {}, notify() {} };
  const before = await handlers.get("before_agent_start")({ systemPrompt: "SYS" }, { ui });
  const prompt = before.systemPrompt;
  if (!prompt.includes("<winc_context>")) throw new Error("no context injected");
  const match = prompt.match(/<selection>\n([\s\S]*?)\n<\/selection>/);
  if (!match) throw new Error("no selection in prompt: " + prompt);
  const find = match[1];
  const result = await tools.get("winc_propose_edits").execute(
    "call",
    { edits: [{ find, replace: find.replace("2", "20") }] },
    new AbortController().signal,
  );
  console.log(JSON.stringify({ find, status: result.details.status, text: result.content[0].text }));
})().catch((error) => {
  console.error(error && error.stack ? error.stack : error);
  process.exit(1);
});
"#;

/// 返回本机 pi 全局扩展 `winc-bridge.ts` 与加载它用的 jiti 路径；没有时返回 `None`。
fn pi_extension() -> Option<(PathBuf, PathBuf)> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let dir = std::path::PathBuf::from(home)
        .join(".pi")
        .join("agent")
        .join("extensions");
    let extension = dir.join("winc-bridge.ts");
    let loader = dir.join("_jiti.cjs");
    (extension.is_file() && loader.is_file()).then_some((extension, loader))
}

/// 在内置终端中打开 AI 会话：`want_env` 与 `want` 一一对应，只有 AI 那个标签的位置带
/// `WINC_AI_DIR` / `WINC_AI_ROOT`，并且它起来以后先输入 `pi` 回车；先前排队或之后新建的普通
/// 标签都没有这些变量（注入只作用于这一个标签）。
#[test]
fn ai_terminal_env_is_queued_for_its_own_tab_only() {
    // 有工作区时：终端进入工作区根，并注入 WINC_AI_ROOT。
    let dir = std::env::temp_dir().join(format!("winc-ai-terminal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.rs");
    std::fs::write(&file, TWO_LINES).unwrap();
    let mut editor = Editor::default();
    editor.open_folder(&dir).unwrap();
    editor.open(&file);
    let root = editor.root().unwrap().to_path_buf();

    let mut app = App::for_test(editor, Config::default());
    app.config.terminal_enabled = Some(true);
    // 先有一个普通的待建标签（例如恢复现场时排队的）。
    app.terminal.want.push(Vec::new());

    app.open_ai_terminal();
    let has = |env: &[(Vec<u8>, Vec<u8>)], key: &[u8]| env.iter().any(|(k, _)| k == key);
    {
        let t = &app.terminal;
        assert_eq!(t.want.len(), 2);
        assert_eq!(t.want_env.len(), 2, "want_env 与 want 一一对应");
        assert!(t.want_env[0].is_empty(), "先排队的普通标签没有 AI 变量");
        let env = &t.want_env[1];
        let dir = env
            .iter()
            .find(|(k, _)| k == b"WINC_AI_DIR")
            .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
            .expect("AI 标签应带 WINC_AI_DIR");
        assert!(dir.contains("winc-ai"), "{dir}");
        assert_eq!(
            env.iter()
                .find(|(k, _)| k == b"WINC_AI_ROOT")
                .map(|(_, v)| v.clone()),
            Some(root.to_str().unwrap().as_bytes().to_vec()),
            "WINC_AI_ROOT 应是工作区根"
        );
        assert_eq!(
            t.want[1],
            root.to_str().unwrap().as_bytes(),
            "cwd 是工作区根"
        );
        assert_eq!(t.pending_input.as_deref(), Some(&b"pi\r"[..]));
    }

    // 再新建一个普通标签：want_env 补空，AI 变量仍只在第 2 个位置。
    app.new_terminal_tab();
    let t = &app.terminal;
    assert_eq!(t.want_env.len(), 3);
    assert!(t.want_env[2].is_empty(), "之后新建的普通标签没有 AI 变量");
    assert!(has(&t.want_env[1], b"WINC_AI_DIR"));
    assert!(
        t.want_env
            .iter()
            .filter(|env| has(env, b"WINC_AI_DIR"))
            .count()
            == 1
    );
    let _ = std::fs::remove_dir_all(&dir);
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
        let path = dir.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, text).unwrap();
    }
    let mut editor = Editor::default();
    editor.open_folder(&dir).unwrap();
    let index = editor.open(&dir.join("main.ahk"));
    let id = editor.documents[index].id;
    (dir, id, App::for_test(editor, Config::default()))
}

/// AutoHotkey 文件：正文用到的库（出现 `Json.`）发完整内容并放在用户消息里，没用到的库只发
/// 声明骨架并放在系统指示里（`mode="signature"`）；库文件在磁盘上变了，下一次请求发送新
/// 内容（缓存按文件戳失效）。
#[test]
fn ahk_document_sends_the_used_library_in_full_and_others_as_signatures() {
    let (dir, id, mut app) = ahk_project(
        "basic",
        &[
            ("json.ahk", "class Json {\n  static Doc(text) => text\n}\n"),
            (
                "other.ahk",
                "class Other {\n  static Big() {\n    return 1\n  }\n}\n",
            ),
            (
                "main.ahk",
                "; 中文注释：Json.Doc 的用法\n#Include *i json.ahk\n#Include other.ahk\n#Include missing.ahk\nMsgBox Json.Doc('x')\n",
            ),
        ],
    );
    let context = app.inline_context(id, "x").unwrap();
    assert_eq!(context.language, "autohotkey");
    assert_eq!(context.references.len(), 2, "{:?}", context.references);
    let json = context
        .references
        .iter()
        .find(|file| file.name == "json.ahk")
        .unwrap();
    assert_eq!(json.kind, ReferenceKind::Full);
    assert!(json.path.ends_with("json.ahk"));
    assert_eq!(
        json.content,
        "class Json {\n  static Doc(text) => text\n}\n"
    );
    let other = context
        .references
        .iter()
        .find(|file| file.name == "other.ahk")
        .unwrap();
    assert_eq!(other.kind, ReferenceKind::Skeleton);
    assert_eq!(other.content, "class Other\n  static Big()\n");

    let (system, input) = ai::inline_request(&context);
    assert!(
        system.contains("<included_file name=\"other.ahk\""),
        "{system}"
    );
    assert!(system.contains("mode=\"signature\""), "{system}");
    assert!(system.contains("static Big()"), "{system}");
    assert!(!system.contains("return 1"), "{system}");
    assert!(
        input.contains("<included_file name=\"json.ahk\""),
        "{input}"
    );
    assert!(input.contains("static Doc(text) => text"), "{input}");

    // 改了库文件（长度也变，不依赖修改时间的精度）：下一次请求发送新内容。
    std::fs::write(
        dir.join("json.ahk"),
        "class Json {\n  static Doc(text) => text\n  static Parse() => 1\n}\n",
    )
    .unwrap();
    let context = app.inline_context(id, "x").unwrap();
    let json = context
        .references
        .iter()
        .find(|file| file.name == "json.ahk")
        .unwrap();
    assert!(json.content.contains("static Parse"), "{:?}", json.content);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 引用文件自己的 `#Include` 也展开；循环引用不重复、不死循环，同一文件只发送一次。
#[test]
fn ahk_includes_are_followed_recursively_and_once() {
    let (dir, id, mut app) = ahk_project(
        "recursive",
        &[
            (
                "a.ahk",
                "#Include b.ahk\nclass A {\n  static Run() {\n  }\n}\n",
            ),
            ("b.ahk", "#Include a.ahk\n#Include c.ahk\nclass B {\n}\n"),
            ("c.ahk", "class C {\n}\n"),
            (
                "main.ahk",
                "#Include a.ahk\n#IncludeAgain a.ahk\n#Include c.ahk\nmain()\n",
            ),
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

/// `#Include <库名>` 在脚本目录的 `Lib` 下找；`#Include <目录>` 改变后续指令的基准目录；
/// `%A_ScriptDir%` 展开成脚本目录。
#[test]
fn ahk_include_paths_follow_the_loader_rules() {
    let (dir, id, mut app) = ahk_project(
        "paths",
        &[
            ("Lib/Arr.ahk", "class Arr {\n}\n"),
            ("sub/extra.ahk", "class Extra {\n}\n"),
            (
                "main.ahk",
                "#Include <Arr>\n#Include %A_ScriptDir%\\sub\n#Include extra.ahk\nArr.Foo()\n",
            ),
        ],
    );
    let context = app.inline_context(id, "x").unwrap();
    let names: Vec<&str> = context
        .references
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["Arr.ahk", "extra.ahk"], "{names:?}");
    let arr = context
        .references
        .iter()
        .find(|file| file.name == "Arr.ahk")
        .unwrap();
    assert_eq!(arr.kind, ReferenceKind::Full);
    let extra = context
        .references
        .iter()
        .find(|file| file.name == "extra.ahk")
        .unwrap();
    assert_eq!(extra.kind, ReferenceKind::Skeleton);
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
