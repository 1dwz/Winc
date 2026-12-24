//! 调用模型生成文本：按配置的协议构造单轮对话的请求，用 `curl` 发送，从响应中取出文本。
//!
//! 支持 Chat Completions、Responses、Messages、Interactions 四种协议，不使用流式响应。网址、
//! 请求头和正文以 `curl` 配置的形式从标准输入传入，密钥和正文不出现在进程的命令行参数中。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use winc_config::{AiProtocol, Config, Json};

use super::http::{RESPONSE_ARGS, SendError, parse_response};
use super::shell::Cancel;
use super::shell::process::{self, RunError};

/// 进程超时比 `curl` 自身时限多出的时间：`curl` 先按自身时限退出并给出原因。
const TIMEOUT_GRACE: Duration = Duration::from_secs(5);

/// Messages 协议必填的输出上限（token）。
///
/// 取自调参：为推理留出余量；部分兼容接口不接受大于 8192 的值。
const MAX_TOKENS: f64 = 8192.0;

/// Messages 协议的版本。
const ANTHROPIC_VERSION: &str = "2026-10-21";

/// 调用模型所需的设置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// 接口协议。
    pub protocol: AiProtocol,
    /// 接口地址，包含版本路径，末尾没有 `/`。
    pub base_url: String,
    /// 模型名。
    pub model: String,
    /// 推理强度（`ai.reasoningEffort`）；为 `None` 时请求中不包含。
    pub effort: Option<String>,
    /// 密钥；为 `None` 时不发送认证请求头。
    pub api_key: Option<String>,
    /// 一次请求最长的等待时间（秒），同时作为 `curl` 的 `--max-time`。
    pub timeout: u64,
    /// 是否验证模型服务的证书。
    pub verify_certificate: bool,
    /// 配置的请求头（`ai.headers`）。
    pub headers: BTreeMap<String, String>,
}

impl Endpoint {
    /// 由配置 `config` 创建；未设置模型时返回 `None`。
    pub fn from_config(config: &Config) -> Option<Endpoint> {
        let protocol = config.ai_protocol.unwrap_or_default();
        let base_url = (config.ai_base_url.as_deref()).unwrap_or(protocol.default_base_url());
        let base_url = base_url.trim().trim_end_matches('/');
        // 没写协议时按 HTTPS：`curl` 对没有协议的地址默认用 HTTP，密钥会以明文发送。
        let base_url = match base_url.contains("://") {
            true => base_url.to_owned(),
            false => format!("https://{base_url}"),
        };
        Some(Endpoint {
            protocol,
            base_url,
            model: config.ai_model.as_deref()?.trim().to_owned(),
            effort: (config.ai_reasoning_effort.as_deref())
                .map(|effort| effort.trim().to_owned())
                .filter(|effort| !effort.is_empty()),
            api_key: (config.ai_api_key.as_deref()).map(|key| key.trim().to_owned()),
            timeout: config.ai_timeout.unwrap_or(Config::AI_TIMEOUT),
            verify_certificate: config.ai_verify_certificate != Some(false),
            headers: config.ai_headers.clone(),
        })
    }
}

/// 调用模型失败的原因。
#[derive(Debug)]
pub enum AiError {
    /// 请求未完成：无法运行 `curl`、超时、已取消或连接失败。
    Send(SendError),
    /// 服务器返回错误：状态码，以及响应中的说明（响应中有说明时）。
    Status(u16, Option<String>),
    /// 响应中没有生成的文本。
    Empty,
}

/// 以 `system` 为指示、`input` 为用户消息请求一次回答，返回生成的文本，去掉首尾空白和推理
/// 模型写在正文开头的 `<think>` 段。
///
/// `scope` 是会话作用域的标识（行内编辑用文档的完整路径，提交信息用仓库根）：它和接口地址、
/// 模型、`system` 一起算出发给服务端的 `session-id` 请求头（见 [`session_id`]）。
/// `curl` 是已设好代理等选项的命令。会等待网络，应在后台线程调用，最长等待
/// [`Endpoint::timeout`] 秒，可经 `cancel` 取消。
///
/// # Errors
///
/// 请求未完成、服务器返回错误或响应中没有文本时返回 [`AiError`]。
pub fn complete(
    endpoint: &Endpoint,
    system: &str,
    input: &str,
    scope: &str,
    mut curl: Command,
    cancel: &Cancel,
) -> Result<String, AiError> {
    let config = curl_config(endpoint, system, input, scope);

    curl.args(RESPONSE_ARGS)
        .args(["--max-time", &endpoint.timeout.to_string()])
        .args(["--proto", "=http,https"])
        .args(["--config", "-"])
        .stderr(Stdio::piped());
    let timeout = Duration::from_secs(endpoint.timeout) + TIMEOUT_GRACE;
    let output = process::run(&mut curl, config.into_bytes(), timeout, cancel).map_err(|e| {
        AiError::Send(match e {
            RunError::Spawn(e) => SendError::Spawn(e),
            RunError::Timeout => SendError::Timeout,
            RunError::TooLarge => SendError::TooLarge,
            RunError::Cancelled => SendError::Cancelled,
        })
    })?;
    if !output.status.success() {
        return Err(AiError::Send(SendError::Curl {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }));
    }
    let response = parse_response(&output.stdout).ok_or(AiError::Send(SendError::Invalid))?;
    let reply = Json::parse(&String::from_utf8_lossy(&response.body));
    if !(200..300).contains(&response.status) {
        let message = reply.as_ref().and_then(error_message);
        return Err(AiError::Status(response.status, message));
    }
    let text = reply
        .as_ref()
        .and_then(|r| reply_text(endpoint.protocol, r));
    let text = without_thinking(&text.unwrap_or_default())
        .trim()
        .to_owned();
    if text.is_empty() {
        return Err(AiError::Empty);
    }
    Ok(text)
}

/// 构造经标准输入传给 `curl` 的请求选项。配置的请求头代替同名（不分大小写）的内置请求头。
fn curl_config(endpoint: &Endpoint, system: &str, input: &str, scope: &str) -> String {
    let (path, body) = request(endpoint, system, input);
    let mut config = String::new();
    if !endpoint.verify_certificate {
        config.push_str("insecure\n");
    }
    option(&mut config, "url", &format!("{}{path}", endpoint.base_url));
    let configured = |name: &str| {
        endpoint
            .headers
            .keys()
            .any(|n| n.eq_ignore_ascii_case(name))
    };
    let session = ("session-id", session_id(endpoint, scope, system));
    let builtin = [("Content-Type", "application/json".to_owned())]
        .into_iter()
        .chain(headers(endpoint))
        .chain([session])
        .filter(|(name, _)| !configured(name));
    let custom = (endpoint.headers.iter()).map(|(name, value)| (name.as_str(), value.clone()));
    for (name, value) in builtin.chain(custom) {
        option(&mut config, "header", &format!("{name}: {value}"));
    }
    option(&mut config, "data-binary", &body.compact());
    config
}

/// 返回一次请求的会话标识：`winc-` 加 16 位十六进制的 FNV-1a 哈希，只取决于接口地址、模型、
/// 会话作用域 `scope`（如文档的完整路径）与系统指示 `system`（行内编辑里是规则和 `#Include`
/// 的库文件内容）。
///
/// 作为 `session-id` 请求头发给网关：网关按它把同一会话的请求粘到同一个上游账号并透传给上游，
/// 而上游的上下文缓存以（账号, 会话）为作用域——同一文件被编辑、选区或指示变了都不影响这个
/// 标识，稳定前缀（规则 + 库文件）就能命中缓存。`ai.headers` 里配置了同名请求头时以配置的为准。
pub fn session_id(endpoint: &Endpoint, scope: &str, system: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in [
        endpoint.base_url.as_str(),
        endpoint.model.as_str(),
        scope,
        system,
    ] {
        for &byte in part.as_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // 段之间的分隔，避免两段拼接后相同时哈希也相同。
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("winc-{hash:016x}")
}

/// 返回请求的路径（接在接口地址之后）和正文；`system` 为空时不带系统指示。
fn request(endpoint: &Endpoint, system: &str, input: &str) -> (&'static str, Json) {
    let text = |s: &str| Json::String(s.to_owned());
    let model = ("model", text(&endpoint.model));
    let message = |role: &str, content: &str| {
        Json::object([("role", text(role)), ("content", text(content))])
    };
    let instructed = !system.is_empty();
    // 推理强度在各协议中的字段名和层级不同；值原样发送，由服务器校验。
    let nested = |outer, inner| {
        let value = endpoint.effort.as_deref()?;
        Some((outer, Json::object([(inner, text(value))])))
    };
    match endpoint.protocol {
        AiProtocol::ChatCompletions => {
            let system = instructed.then(|| message("system", system));
            let messages =
                Json::Array(system.into_iter().chain([message("user", input)]).collect());
            let effort = (endpoint.effort.as_deref()).map(|v| ("reasoning_effort", text(v)));
            let fields = [model, ("messages", messages)];
            (
                "/chat/completions",
                Json::object(fields.into_iter().chain(effort)),
            )
        }
        AiProtocol::Responses => {
            // 不要求服务器保存对话：只请求一次，保存的内容只有仓库的改动。
            let system = instructed.then(|| ("instructions", text(system)));
            let fields = [model, ("input", text(input)), ("store", Json::Bool(false))];
            let fields = fields.into_iter().chain(system);
            let fields = fields.chain(nested("reasoning", "effort"));
            ("/responses", Json::object(fields))
        }
        AiProtocol::Messages => {
            // Anthropic 协议不自动缓存前缀：长的系统指示（行内编辑附带的引用文件）标成可
            // 缓存，同一文件的后续请求命中前缀缓存；短的系统指示保持字符串不变。
            let system = instructed.then(|| ("system", system_field(system)));
            let fields = [
                model,
                ("max_tokens", Json::Number(MAX_TOKENS)),
                ("messages", Json::Array(vec![message("user", input)])),
            ];
            let fields = fields.into_iter().chain(system);
            let fields = fields.chain(nested("output_config", "effort"));
            ("/messages", Json::object(fields))
        }
        AiProtocol::Interactions => {
            let system = instructed.then(|| ("system_instruction", text(system)));
            let fields = [model, ("input", text(input))];
            let fields = fields.into_iter().chain(system);
            let fields = fields.chain(nested("generation_config", "thinking_level"));
            ("/interactions", Json::object(fields))
        }
    }
}

/// Messages 协议的 `system` 字段达到这么多字符时发送成带 `cache_control` 的内容块：只有长的
/// 稳定前缀（行内编辑附带的引用文件）值得缓存，短提示保持字符串不变。
const CACHE_MIN_CHARS: usize = 2048;

/// 返回 Messages 协议的 `system` 字段：达到 [`CACHE_MIN_CHARS`] 字符时为一个标了
/// `cache_control` 的内容块，否则为字符串。
fn system_field(system: &str) -> Json {
    let text = |s: &str| Json::String(s.to_owned());
    if system.chars().count() < CACHE_MIN_CHARS {
        return text(system);
    }
    Json::Array(vec![Json::object([
        ("type", text("text")),
        ("text", text(system)),
        ("cache_control", Json::object([("type", text("ephemeral"))])),
    ])])
}

/// 返回随协议而定的请求头；没有密钥时不包含认证请求头。
fn headers(endpoint: &Endpoint) -> Vec<(&'static str, String)> {
    let key = endpoint.api_key.clone().filter(|key| !key.is_empty());
    match endpoint.protocol {
        AiProtocol::ChatCompletions | AiProtocol::Responses => key
            .map(|key| ("Authorization", format!("Bearer {key}")))
            .into_iter()
            .collect(),
        AiProtocol::Messages => {
            let version = ("anthropic-version", ANTHROPIC_VERSION.to_owned());
            key.map(|key| ("x-api-key", key))
                .into_iter()
                .chain([version])
                .collect()
        }
        AiProtocol::Interactions => key.map(|key| ("x-goog-api-key", key)).into_iter().collect(),
    }
}

/// 从成功的响应中取出生成的文本；分为多段时按顺序拼接。
fn reply_text(protocol: AiProtocol, reply: &Json) -> Option<String> {
    let parts: Vec<&str> = match protocol {
        // 内容通常是字符串，部分兼容接口以分段的数组返回。
        AiProtocol::ChatCompletions => {
            let choice = reply.get("choices")?.as_array()?.first()?;
            let content = choice.get("message")?.get("content")?;
            match content.as_str() {
                Some(text) => vec![text],
                None => items(choice.get("message")?, "content", "text")
                    .filter_map(|part| part.get("text")?.as_str())
                    .collect(),
            }
        }
        AiProtocol::Responses => items(reply, "output", "message")
            .flat_map(|message| items(message, "content", "output_text"))
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
        AiProtocol::Messages => items(reply, "content", "text")
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
        // 文本在 `model_output` 步骤的内容中；早期版本的响应直接放在 `outputs` 中。
        AiProtocol::Interactions => items(reply, "steps", "model_output")
            .flat_map(|step| items(step, "content", "text"))
            .chain(items(reply, "outputs", "text"))
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
    };
    Some(parts.concat())
}

/// 返回 `json` 的数组 `key` 中 `type` 为 `kind` 的各项。
fn items<'a>(json: &'a Json, key: &str, kind: &'a str) -> impl Iterator<Item = &'a Json> {
    let list = json.get(key).and_then(Json::as_array).unwrap_or_default();
    list.iter()
        .filter(move |item| item.get("type").and_then(Json::as_str) == Some(kind))
}

/// 返回错误响应中的说明：四种协议都写在 `error.message`，部分兼容接口写在顶层的 `message`。
fn error_message(reply: &Json) -> Option<String> {
    let message = (reply.get("error").and_then(|e| e.get("message")))
        .or_else(|| reply.get("message"))?
        .as_str()?
        .trim();
    (!message.is_empty()).then(|| message.to_owned())
}

/// 行内编辑发给模型的文件内容最多保留的字符数：文件不长于此时整篇发送。
pub const INLINE_CONTENT_LIMIT: usize = 48 * 1024;

/// 文件超过 [`INLINE_CONTENT_LIMIT`] 时，发送光标所在处附近合计这么多行的内容。
pub const INLINE_WINDOW_LINES: usize = 200;

/// 选区文字最多发送的字符数：更大的选区只发送开头这一段，并附一行说明。
pub const INLINE_SELECTION_LIMIT: usize = 16 * 1024;

/// 行内编辑的一条修改：把 `find` 换成 `replace`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineEdit {
    /// 被替换的原文，必须在文件中恰好出现一次。
    pub find: String,
    /// 替换后的文字。
    pub replace: String,
}

/// 行内编辑请求的上下文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineContext {
    /// 文件的显示名。
    pub name: String,
    /// 文件的完整路径；未命名的文档为 `None`。
    pub path: Option<String>,
    /// 语言标识（如 `rust`）；识别不出语言时为空。
    pub language: String,
    /// 发给模型的文件内容：整篇，或 `excerpt` 行范围内的内容。
    pub content: String,
    /// `content` 在文件中的行范围（从 1 起，含两端）；发送整篇时为 `None`。
    pub excerpt: Option<(usize, usize)>,
    /// 文件的总行数。
    pub total_lines: usize,
    /// 选中的文字；没有选区时为空。
    pub selection: String,
    /// 选区覆盖的行（从 1 起，含两端）；没有选区时为 `None`。
    pub selection_lines: Option<(usize, usize)>,
    /// 光标所在的行（从 1 起）。
    pub cursor_line: usize,
    /// 光标所在的列（从 1 起）。
    pub cursor_col: usize,
    /// 用户的指示。
    pub instruction: String,
    /// 当前文件引用的其他文件（AutoHotkey 的 `#Include`），连同内容一起发给模型作为只读
    /// 参考；没有时为空。放在系统指示中：同一文件的多次请求前缀不变，可命中模型服务的上下文
    /// 缓存。
    pub references: Vec<InlineReference>,
}

/// 行内编辑的引用文件：只供模型查阅其 API，不提出修改。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineReference {
    /// 文件的显示名。
    pub name: String,
    /// 文件的完整路径。
    pub path: String,
    /// 文件内容（LF 换行）；超过总预算时只含开头部分。
    pub content: String,
    /// `content` 是否被截断。
    pub truncated: bool,
}

/// `AutoHotkey` 源码中的一条 `#Include`（或 `#IncludeAgain`）指令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AhkInclude {
    /// 指令给出的路径，可能含有 `%A_ScriptDir%` 这类变量；`<库名>` 形式时为库名。
    pub path: String,
    /// 是 `<库名>` 形式：从 `Lib` 目录加载。
    pub library: bool,
    /// 带 `*i`：文件不存在时不报错。
    pub optional: bool,
}

/// 返回 `AutoHotkey` 源码中的 `#Include` / `#IncludeAgain` 指令，按出现顺序。
///
/// 只取不在 `;` 行注释和 `/* */` 块注释里的指令行；路径后面同一行的 `;` 注释去掉。
pub fn ahk_includes(text: &str) -> Vec<AhkInclude> {
    let mut includes = Vec::new();
    let mut in_block = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if in_block {
            in_block = !trimmed.contains("*/");
            continue;
        }
        if trimmed.starts_with("/*") {
            in_block = !trimmed.contains("*/");
            continue;
        }
        let Some(rest) =
            directive_arg(trimmed, "#includeagain").or_else(|| directive_arg(trimmed, "#include"))
        else {
            continue;
        };
        let arg = strip_comment(rest).trim();
        let (optional, arg) = match arg.strip_prefix("*i") {
            Some(rest) if rest.chars().next().is_some_and(char::is_whitespace) => {
                (true, rest.trim_start())
            }
            _ => (false, arg),
        };
        let arg = arg.trim_matches('"').trim();
        if arg.is_empty() {
            continue;
        }
        let (path, library) = match arg.strip_prefix('<').and_then(|r| r.strip_suffix('>')) {
            Some(name) => (name.trim().to_owned(), true),
            None => (arg.to_owned(), false),
        };
        includes.push(AhkInclude {
            path,
            library,
            optional,
        });
    }
    includes
}

/// 返回 `line` 以 `keyword`（不分大小写）开头且后面跟着空白时的参数部分。
fn directive_arg<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let head = line.get(..keyword.len())?;
    if !head.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &line[keyword.len()..];
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

/// 去掉行尾注释：从行首或跟在空白之后的第一个 `;` 起是注释。
fn strip_comment(arg: &str) -> &str {
    for (i, c) in arg.char_indices() {
        if c == ';'
            && (i == 0
                || arg[..i]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace))
        {
            return &arg[..i];
        }
    }
    arg
}

/// 行内编辑的回答无法使用的原因。序号均从 1 起。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineError {
    /// 回答不是要求的 JSON 对象，或没有 `edits` 数组。
    Format,
    /// 第 n 条修改缺少 `find` 或 `replace`。
    Missing(usize),
    /// 第 n 条修改的 `find` 为空。
    EmptyFind(usize),
    /// 第 n 条修改的原文在文件中没有出现。
    NotFound(usize),
    /// 第 n 条修改的原文在文件中出现不止一次（附出现次数）。
    Ambiguous(usize, usize),
    /// 两处修改的原文范围重叠。
    Overlap,
}

/// 行内编辑的系统指示：要求模型只回一个 JSON 对象，`edits` 中每项给出原文 `find` 和替换
/// 文字 `replace`。
const INLINE_INSTRUCTIONS: &str = "\
You edit an existing source file in place according to the user's instruction.
Reply with one JSON object and nothing else, without code fences or commentary:
{\"edits\":[{\"find\":\"...\",\"replace\":\"...\"}]}

Rules:
- \"find\" must be an exact substring of the file content, copied verbatim (whitespace,
  indentation and newlines included), and must occur exactly once in the whole file. Add enough
  nearby lines to make it unique.
- \"replace\" is the text that takes the place of \"find\".
- Use several edits to change several places; their \"find\" ranges must not overlap. All edits
  are applied to the original text.
- Change only what the instruction asks for. Keep the file's indentation and line endings.
- When no change is needed, reply {\"edits\":[]}.";

/// 系统指示中引用文件的说明：出现在各引用文件之前。
const REFERENCES_NOTE: &str = "\
The current file includes the files below (read-only reference). Use the functions and classes
they define exactly as declared; do not propose edits to these files.";

/// 返回行内编辑请求的系统指示和用户内容。
///
/// 系统指示为固定的规则，加上当前文件引用的其他文件（如 `AutoHotkey` 的 `#Include`）；用户内容
/// 依次给出文件（整篇，或长文件的一段摘录）、选中的文字、光标位置和用户的指示。引用文件放在
/// 系统指示里，同一文件的多次请求前缀相同，便于模型服务命中上下文缓存。
pub fn inline_request(context: &InlineContext) -> (String, String) {
    let mut system = INLINE_INSTRUCTIONS.to_owned();
    if !context.references.is_empty() {
        system.push_str("\n\n");
        system.push_str(REFERENCES_NOTE);
        for reference in &context.references {
            let _ = write!(
                system,
                "\n\n<included_file name=\"{}\" path=\"{}\">\n",
                reference.name, reference.path
            );
            system.push_str(&reference.content);
            if !reference.content.ends_with('\n') {
                system.push('\n');
            }
            if reference.truncated {
                system.push_str("[rest of this file omitted]\n");
            }
            system.push_str("</included_file>");
        }
    }
    let mut input = String::new();
    match &context.path {
        Some(path) if !path.is_empty() => {
            let _ = writeln!(input, "File: {} ({path})", context.name);
        }
        _ => {
            let _ = writeln!(input, "File: {}", context.name);
        }
    }
    if !context.language.is_empty() {
        let _ = writeln!(input, "Language: {}", context.language);
    }
    match context.excerpt {
        Some((first, last)) => {
            let _ = writeln!(
                input,
                "The file has {} lines; only lines {first}-{last} are shown below.",
                context.total_lines
            );
        }
        None => {
            let _ = writeln!(input, "Lines: {}", context.total_lines);
        }
    }
    input.push('\n');
    input.push_str("<content>\n");
    input.push_str(&context.content);
    if !context.content.ends_with('\n') {
        input.push('\n');
    }
    input.push_str("</content>\n\n");
    if !context.selection.is_empty() {
        match context.selection_lines {
            Some((first, last)) if first == last => {
                let _ = writeln!(input, "Selected text (line {first}):");
            }
            Some((first, last)) => {
                let _ = writeln!(input, "Selected text (lines {first}-{last}):");
            }
            None => input.push_str("Selected text:\n"),
        }
        input.push_str("<selection>\n");
        input.push_str(&context.selection);
        if !context.selection.ends_with('\n') {
            input.push('\n');
        }
        input.push_str("</selection>\n\n");
    } else {
        input.push_str("No text is selected.\n\n");
    }
    let _ = writeln!(
        input,
        "Cursor: line {}, column {}",
        context.cursor_line, context.cursor_col
    );
    input.push_str("\nInstruction:\n");
    input.push_str(context.instruction.trim());
    input.push('\n');
    (system, input)
}

/// 解析行内编辑的回答：取出 `edits` 数组中的每一项。
///
/// 回答可以带代码块标记或几句说明：先按全文解析，不行再取第一个 `{` 到最后一个 `}` 之间的
/// 内容。
///
/// # Errors
///
/// 不是要求的 JSON、缺少 `find`/`replace` 或 `find` 为空时返回 [`InlineError`]。
pub fn parse_inline_edits(reply: &str) -> Result<Vec<InlineEdit>, InlineError> {
    let text = strip_reply(reply);
    let json = Json::parse(text).or_else(|| {
        let start = text.find('{')?;
        let end = text.rfind('}')?;
        (end > start)
            .then(|| Json::parse(&text[start..=end]))
            .flatten()
    });
    let json = json.ok_or(InlineError::Format)?;
    let items = json
        .get("edits")
        .and_then(Json::as_array)
        .ok_or(InlineError::Format)?;
    let mut edits = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let n = i + 1;
        let field = |name: &str| item.get(name).and_then(Json::as_str);
        let find = field("find").ok_or(InlineError::Missing(n))?;
        let replace = field("replace").ok_or(InlineError::Missing(n))?;
        if find.is_empty() {
            return Err(InlineError::EmptyFind(n));
        }
        edits.push(InlineEdit {
            find: find.to_owned(),
            replace: replace.to_owned(),
        });
    }
    Ok(edits)
}

/// 去掉回答首尾的空白和包在外面的代码块标记。
fn strip_reply(reply: &str) -> &str {
    let mut text = reply.trim();
    if let Some(rest) = text.strip_prefix("```") {
        // 代码块的首行可能带有语言名，如 ```json。
        if let Some((_, body)) = rest.split_once('\n') {
            text = body.trim_end();
            if let Some(body) = text.strip_suffix("```") {
                text = body.trim();
            }
        }
    }
    text
}

/// 把 `edits` 依次应用到 `text`，返回新文本；按原文顺序替换，各处的范围不得重叠。
///
/// 原文 `find` 里的换行先按原样找，找不到或找到多处时再试另一种换行（模型常把文件里的
/// CRLF 写成 LF，反之亦然）；替换文字里的换行改成与实际匹配的文字一致的风格。
///
/// # Errors
///
/// 某条修改的原文没有出现、出现不止一次，或两处修改的范围重叠时返回 [`InlineError`]。
pub fn apply_inline_edits(text: &str, edits: &[InlineEdit]) -> Result<String, InlineError> {
    let mut found: Vec<(usize, usize, String)> = Vec::with_capacity(edits.len());
    for (i, edit) in edits.iter().enumerate() {
        let n = i + 1;
        let (start, end) = match locate(text, &edit.find) {
            Location::Unique(start, end) => (start, end),
            Location::Several(count) => return Err(InlineError::Ambiguous(n, count)),
            Location::None => return Err(InlineError::NotFound(n)),
        };
        let inserted = with_ending(&text[start..end], &edit.replace, text);
        found.push((start, end, inserted));
    }
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by_key(|&i| found[i].0);
    for pair in order.windows(2) {
        if found[pair[1]].0 < found[pair[0]].1 {
            return Err(InlineError::Overlap);
        }
    }
    // 从后往前替换，前面各处的偏移不受影响。
    let mut out = text.to_owned();
    for &i in order.iter().rev() {
        let (start, end, inserted) = &found[i];
        out.replace_range(*start..*end, inserted);
    }
    Ok(out)
}

/// [`locate`] 的结果。
enum Location {
    /// 只出现一次：起止字节偏移。
    Unique(usize, usize),
    /// 出现不止一次（附次数）。
    Several(usize),
    /// 一种换行写法都找不到。
    None,
}

/// 在 `text` 中定位 `find`：依次尝试原样、把 CRLF 换成 LF、把 LF 换成 CRLF 的写法，取第一个
/// 恰好出现一次的；都没有恰好一次时，有出现多处的报多处的次数，否则是找不到。
fn locate(text: &str, find: &str) -> Location {
    let mut several = None;
    let lf = find.replace("\r\n", "\n");
    let crlf = lf.replace('\n', "\r\n");
    let mut candidates: Vec<&str> = vec![find];
    for candidate in [lf.as_str(), crlf.as_str()] {
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    for candidate in candidates {
        let count = text.match_indices(candidate).count();
        if count == 1
            && let Some(start) = text.find(candidate)
        {
            return Location::Unique(start, start + candidate.len());
        }
        if count > 1 && several.is_none() {
            several = Some(count);
        }
    }
    match several {
        Some(count) => Location::Several(count),
        None => Location::None,
    }
}

/// 返回把 `replace` 插入到 `matched` 位置时该用的文字：换行换成与 `matched` 一致的风格；
/// `matched` 没有换行时按整篇文档的主要换行风格（`text` 里哪一种多就用哪一种）。
fn with_ending(matched: &str, replace: &str, text: &str) -> String {
    let crlf = if matched.contains("\r\n") {
        true
    } else if matched.contains('\n') {
        false
    } else {
        let lf = text.matches('\n').count();
        let crlf = text.matches("\r\n").count();
        crlf > 0 && crlf * 2 >= lf
    };
    let lf = replace.replace("\r\n", "\n");
    match crlf {
        true => lf.replace('\n', "\r\n"),
        false => lf,
    }
}

/// 返回让模型重答一次的输入：原输入后附上被拒的回答和拒因，要求给出改正后的 JSON。
pub fn inline_repair(input: &str, reply: &str, reason: &str) -> String {
    format!(
        "{}\n\n---\nYour previous reply was rejected and NOT applied:\n{}\n\nReason: {}\nReply again with one corrected JSON object following the rules above.",
        input.trim_end(),
        reply.trim(),
        reason.trim()
    )
}

/// 去掉推理模型写在正文开头的 `<think>…</think>` 段。
fn without_thinking(text: &str) -> &str {
    let trimmed = text.trim_start();
    match trimmed.strip_prefix("<think>") {
        Some(rest) => rest
            .find("</think>")
            .map_or("", |end| &rest[end + "</think>".len()..]),
        None => text,
    }
}

/// 在 `curl` 配置 `out` 的末尾写入一行选项 `name = "value"`：值中的 `\`、`"` 和换行按配置文件
/// 的规则转义。
fn option(out: &mut String, name: &str, value: &str) {
    out.push_str(name);
    out.push_str(" = \"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push_str("\"\n");
}

#[cfg(test)]
mod tests;
