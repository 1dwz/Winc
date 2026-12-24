//! 调用模型的测试：各协议的请求和响应、错误说明，以及经 `curl` 发送的请求内容不变。

use super::*;

fn endpoint(protocol: AiProtocol) -> Endpoint {
    Endpoint {
        protocol,
        base_url: "https://example.com/v1".into(),
        model: "m".into(),
        effort: None,
        api_key: Some("k".into()),
        timeout: 30,
        verify_certificate: true,
        headers: BTreeMap::new(),
    }
}

#[test]
fn each_protocol_has_its_path_body_and_key_header() {
    let body = |p| request(&endpoint(p), "S", "U").1.compact();
    assert_eq!(
        request(&endpoint(AiProtocol::ChatCompletions), "S", "U").0,
        "/chat/completions"
    );
    assert_eq!(
        body(AiProtocol::ChatCompletions),
        concat!(
            r#"{"messages":[{"content":"S","role":"system"},"#,
            r#"{"content":"U","role":"user"}],"model":"m"}"#
        )
    );
    assert_eq!(
        body(AiProtocol::Responses),
        r#"{"input":"U","instructions":"S","model":"m","store":false}"#
    );
    assert_eq!(
        body(AiProtocol::Messages),
        r#"{"max_tokens":8192,"messages":[{"content":"U","role":"user"}],"model":"m","system":"S"}"#
    );
    assert_eq!(
        body(AiProtocol::Interactions),
        r#"{"input":"U","model":"m","system_instruction":"S"}"#
    );

    // 设置了推理强度时按各协议的字段发送。
    for (protocol, field) in [
        (AiProtocol::ChatCompletions, r#""reasoning_effort":"low""#),
        (AiProtocol::Responses, r#""reasoning":{"effort":"low"}"#),
        (AiProtocol::Messages, r#""output_config":{"effort":"low"}"#),
        (
            AiProtocol::Interactions,
            r#""generation_config":{"thinking_level":"low"}"#,
        ),
    ] {
        let endpoint = Endpoint {
            effort: Some("low".into()),
            ..endpoint(protocol)
        };
        let body = request(&endpoint, "S", "U").1.compact();
        assert!(body.contains(field), "{body}");
    }

    let names = |p| {
        headers(&endpoint(p))
            .into_iter()
            .map(|(n, _)| n)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(AiProtocol::Responses), ["Authorization"]);
    assert_eq!(
        names(AiProtocol::Messages),
        ["x-api-key", "anthropic-version"]
    );
    assert_eq!(names(AiProtocol::Interactions), ["x-goog-api-key"]);
    let keyless = Endpoint {
        api_key: None,
        ..endpoint(AiProtocol::ChatCompletions)
    };
    assert!(headers(&keyless).is_empty());
}

/// 返回一条只含 `find` 和 `replace` 的修改。
fn edit(find: &str, replace: &str) -> InlineEdit {
    InlineEdit {
        find: find.into(),
        replace: replace.into(),
    }
}

#[test]
fn inline_request_carries_file_selection_cursor_and_instruction() {
    let context = InlineContext {
        name: "main.rs".into(),
        path: Some("src/main.rs".into()),
        language: "rust".into(),
        content: "fn a() {}\nfn b() {}\n".into(),
        excerpt: None,
        total_lines: 2,
        selection: "fn b() {}".into(),
        selection_lines: Some((2, 2)),
        cursor_line: 2,
        cursor_col: 1,
        instruction: "  rename b to c  ".into(),
        references: Vec::new(),
    };
    let (system, input) = inline_request(&context);
    assert!(system.contains("\"edits\"") && system.contains("exactly once"));
    assert!(input.contains("File: main.rs (src/main.rs)"), "{input}");
    assert!(input.contains("Language: rust"), "{input}");
    assert!(input.contains("Lines: 2"), "{input}");
    assert!(
        input.contains("<content>\nfn a() {}\nfn b() {}\n</content>"),
        "{input}"
    );
    assert!(input.contains("Selected text (line 2):"), "{input}");
    assert!(
        input.contains("<selection>\nfn b() {}\n</selection>"),
        "{input}"
    );
    assert!(input.contains("Cursor: line 2, column 1"), "{input}");
    assert!(input.contains("Instruction:\nrename b to c\n"), "{input}");

    // 没有选区时写明未选中；发的是摘录时写明只显示了哪几行。
    let excerpt = InlineContext {
        path: None,
        selection: String::new(),
        selection_lines: None,
        excerpt: Some((10, 20)),
        total_lines: 99,
        ..context
    };
    let (_, input) = inline_request(&excerpt);
    assert!(input.contains("File: main.rs\n"), "{input}");
    assert!(input.contains("only lines 10-20 are shown"), "{input}");
    assert!(input.contains("No text is selected."), "{input}");
}

#[test]
fn inline_reply_may_be_bare_json_or_fenced() {
    let bare = r#"{"edits":[{"find":"a","replace":"b"},{"find":"c","replace":"d"}]}"#;
    let edits = parse_inline_edits(bare).unwrap();
    assert_eq!(edits, [edit("a", "b"), edit("c", "d")]);

    let fenced =
        "Here is the change:\n```json\n{\"edits\":[{\"find\":\"x\",\"replace\":\"\"}]}\n```\n";
    assert_eq!(parse_inline_edits(fenced).unwrap(), [edit("x", "")]);
    assert_eq!(parse_inline_edits(r#"{"edits":[]}"#).unwrap(), []);
}

#[test]
fn inline_reply_errors_say_what_is_wrong() {
    assert_eq!(parse_inline_edits("no json here"), Err(InlineError::Format));
    assert_eq!(
        parse_inline_edits(r#"{"edits":{}}"#),
        Err(InlineError::Format)
    );
    assert_eq!(
        parse_inline_edits(r#"{"edits":[{"find":"a"}]}"#),
        Err(InlineError::Missing(1))
    );
    assert_eq!(
        parse_inline_edits(r#"{"edits":[{"find":"","replace":"b"}]}"#),
        Err(InlineError::EmptyFind(1))
    );
}

#[test]
fn inline_edits_apply_from_the_end_and_keep_other_text() {
    let text = "one\ntwo\nthree\n";
    let edits = [edit("one", "1"), edit("three", "3")];
    assert_eq!(apply_inline_edits(text, &edits).unwrap(), "1\ntwo\n3\n");

    // 替换出的新文字中又包含另一处的原文：都按原文的位置计算，不互相影响。
    let edits = [edit("a", "b"), edit("b", "c")];
    assert_eq!(apply_inline_edits("a b", &edits).unwrap(), "b c");
    // 没有修改时原样返回。
    assert_eq!(apply_inline_edits(text, &[]).unwrap(), text);
}

#[test]
fn inline_edits_report_missing_ambiguous_and_overlapping_find() {
    assert_eq!(
        apply_inline_edits("a\nb\n", &[edit("a", "x"), edit("zz", "y")]),
        Err(InlineError::NotFound(2))
    );
    assert_eq!(
        apply_inline_edits("a\na\n", &[edit("a", "x")]),
        Err(InlineError::Ambiguous(1, 2))
    );
    // 两处原文重叠（第二处的开头落在第一处的范围内）。
    assert_eq!(
        apply_inline_edits("abcdef", &[edit("abcd", "x"), edit("cdef", "y")]),
        Err(InlineError::Overlap)
    );
}

#[test]
fn inline_edits_match_across_line_ending_styles() {
    // 文件是 CRLF，模型在 JSON 里写的是 LF（常见）：仍然找到，并把替换文字写成 CRLF。
    let crlf = "let a = 1;\r\nlet b = 2;\r\n";
    let edits = [edit("let a = 1;\nlet b = 2;", "let a = 10;\nlet b = 20;")];
    assert_eq!(
        apply_inline_edits(crlf, &edits).unwrap(),
        "let a = 10;\r\nlet b = 20;\r\n"
    );

    // 反过来：文件是 LF，模型写的是 CRLF。
    let lf = "let a = 1;\nlet b = 2;\n";
    let edits = [edit(
        "let a = 1;\r\nlet b = 2;",
        "let a = 10;\r\nlet b = 20;",
    )];
    assert_eq!(
        apply_inline_edits(lf, &edits).unwrap(),
        "let a = 10;\nlet b = 20;\n"
    );

    // 原文不跨行、文档是 CRLF：插入的多行文字按文档风格补成 CRLF。
    let edits = [edit("let b = 2;", "let b = 2;\r\nlet c = 3;")];
    assert_eq!(
        apply_inline_edits(crlf, &edits).unwrap(),
        "let a = 1;\r\nlet b = 2;\r\nlet c = 3;\r\n"
    );

    // 换行风格转换以后仍出现多处：报出现次数。
    let twice = "a\r\na\r\na\r\na\r\n";
    assert_eq!(
        apply_inline_edits(twice, &[edit("a\na", "b")]),
        Err(InlineError::Ambiguous(1, 2))
    );
}

#[test]
fn repair_input_appends_the_rejected_reply_and_reason() {
    let out = inline_repair(
        "<content>x</content>\nInstruction:\nfix\n",
        " {\"edits\":[]} ",
        "edit 1: not found",
    );
    assert!(
        out.starts_with("<content>x</content>\nInstruction:\nfix"),
        "{out}"
    );
    assert!(
        out.contains("Your previous reply was rejected and NOT applied:\n{\"edits\":[]}"),
        "{out}"
    );
    assert!(out.contains("Reason: edit 1: not found"), "{out}");
    assert!(
        out.ends_with("Reply again with one corrected JSON object following the rules above."),
        "{out}"
    );
}

#[test]
fn inline_request_puts_referenced_files_in_the_system_prompt() {
    let context = InlineContext {
        name: "main.ahk".into(),
        path: Some("C:\\Scripts\\main.ahk".into()),
        language: "autohotkey".into(),
        content: "#Include json.ahk\n".into(),
        excerpt: None,
        total_lines: 1,
        selection: String::new(),
        selection_lines: None,
        cursor_line: 1,
        cursor_col: 1,
        instruction: "x".into(),
        references: vec![
            InlineReference {
                name: "json.ahk".into(),
                path: "C:\\Scripts\\json.ahk".into(),
                content: "class Json {\n}\n".into(),
                truncated: false,
            },
            InlineReference {
                name: "big.ahk".into(),
                path: "C:\\Scripts\\big.ahk".into(),
                content: "part".into(),
                truncated: true,
            },
        ],
    };
    let (system, input) = inline_request(&context);
    assert!(
        system.contains(
            "<included_file name=\"json.ahk\" path=\"C:\\Scripts\\json.ahk\">\nclass Json {\n}\n</included_file>"
        ),
        "{system}"
    );
    assert!(
        system.contains("part\n[rest of this file omitted]\n</included_file>"),
        "{system}"
    );
    // 引用文件只在系统指示里，用户消息只讲当前文件。
    assert!(!input.contains("class Json"), "{input}");
    // 没有引用文件时系统指示就是规则本身。
    let plain = InlineContext {
        references: Vec::new(),
        ..context
    };
    assert_eq!(inline_request(&plain).0, INLINE_INSTRUCTIONS);
}

#[test]
fn ahk_includes_reads_the_directive_forms_and_skips_comments() {
    let script = "\
; #Include in-comment.ahk
#Requires AutoHotkey v2.0
#Include json.ahk   ; 行尾注释
#include *i optional\\lib.ahk
#IncludeAgain \"quoted.ahk\"
#Include <Array>
/*
#Include in-block.ahk
*/
#Includefake fake.ahk
";
    let include = |path: &str, library: bool, optional: bool| AhkInclude {
        path: path.into(),
        library,
        optional,
    };
    assert_eq!(
        ahk_includes(script),
        [
            include("json.ahk", false, false),
            include("optional\\lib.ahk", false, true),
            include("quoted.ahk", false, false),
            include("Array", true, false),
        ]
    );
}

#[test]
fn messages_protocol_caches_a_long_system_prompt() {
    let long = "r".repeat(CACHE_MIN_CHARS);
    let body = request(&endpoint(AiProtocol::Messages), &long, "U")
        .1
        .compact();
    assert!(body.contains("\"system\":[{"), "{body}");
    assert!(
        body.contains("\"cache_control\":{\"type\":\"ephemeral\"}"),
        "{body}"
    );
    assert!(body.contains("\"type\":\"text\""), "{body}");
    // 短的系统指示保持原来的字符串形式。
    let short = request(&endpoint(AiProtocol::Messages), "S", "U")
        .1
        .compact();
    assert!(short.contains("\"system\":\"S\""), "{short}");
}

#[test]
fn session_id_is_stable_for_the_same_stable_prefix() {
    let base = endpoint(AiProtocol::ChatCompletions);
    let scope = "C:\\Scripts\\main.ahk";
    let system = "规则 + 库文件内容";
    let id = session_id(&base, scope, system);
    assert!(id.starts_with("winc-") && id.len() == 21, "{id}");
    // 接口、模型、文档标识与系统指示都相同：标识不变（改当前文件、换选区、换指示不影响它）。
    assert_eq!(id, session_id(&base, scope, system));
    // 换了文档、模型、接口或系统指示（如库文件内容变了）：标识跟着变。
    assert_ne!(id, session_id(&base, "C:\\Scripts\\other.ahk", system));
    assert_ne!(id, session_id(&base, scope, "规则 + 新的库文件内容"));
    let other_model = Endpoint {
        model: "m2".into(),
        ..endpoint(AiProtocol::ChatCompletions)
    };
    assert_ne!(id, session_id(&other_model, scope, system));

    // 请求头里带上这个标识；配置了同名请求头时以配置的为准。
    let config = curl_config(&base, system, "U", scope);
    assert!(
        config.contains(&format!("header = \"session-id: {id}\"\n")),
        "{config}"
    );
    let custom = Endpoint {
        headers: BTreeMap::from([("Session-Id".to_owned(), "mine".to_owned())]),
        ..endpoint(AiProtocol::ChatCompletions)
    };
    let config = curl_config(&custom, system, "U", scope);
    assert!(config.contains("header = \"Session-Id: mine\""), "{config}");
    assert!(!config.contains("header = \"session-id: winc-"), "{config}");
}
