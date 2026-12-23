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
