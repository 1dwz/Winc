//! `AutoHotkey` v2 源码的解析：`#Include` 指令与声明骨架。
//!
//! 规则取自 AutoHotkey v2.0 的装载器（`AutoHotkey/AutoHotkey` 仓库 `v2.0` 分支
//! `source/script.cpp`）：
//!
//! - `#Include` / `#IncludeAgain` 是行首指令，名字不分大小写；参数两端成对的引号去掉；
//!   `*i` 后只跳一个空格或制表符；`<库名>` 要求 `>` 在参数末尾（`script.cpp:3517`）。
//! - `;` 注释只在行首或空白之后成立，`;` 前有奇数个反引号时是转义（`script.cpp:3436`）。
//! - `/* */` 块注释只认行首的 `/*`、行首或行尾的 `*/`；行首 `*/` 之后同一行的剩下部分继续
//!   按普通行处理（`script.cpp:2979`）。
//! - 续行节（行首 `(`，不是 `(:`）里的内容是原文字面量，直到以 `)` 开头的一行。
//! - 声明语法见 `script.cpp:1498`（函数定义）、`:6105`（类）、`:2550`（类体成员）。

use std::fmt::Write as _;

/// `AutoHotkey` 源码中的一条 `#Include`（或 `#IncludeAgain`）指令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AhkInclude {
    /// 指令给出的路径，可能含有 `%A_ScriptDir%` 这类变量；`<库名>` 形式时为库名。
    pub path: String,
    /// 是 `<库名>` 形式：从 `Lib` 目录加载。
    pub library: bool,
    /// 带 `*i`：文件不存在时不报错。
    pub optional: bool,
    /// 是 `#IncludeAgain`：允许重复包含同一个文件。
    pub again: bool,
}

/// 返回 `AutoHotkey` 源码中的 `#Include` / `#IncludeAgain` 指令，按出现顺序。
pub fn ahk_includes(text: &str) -> Vec<AhkInclude> {
    let mut includes = Vec::new();
    for line in code_lines(text) {
        let trimmed = line.trim();
        let (rest, again) = match strip_keyword(trimmed, "#includeagain") {
            Some(rest) => (rest, true),
            None => match strip_keyword(trimmed, "#include") {
                Some(rest) => (rest, false),
                None => continue,
            },
        };
        let arg = strip_trailing_comment(rest);
        let arg = strip_quotes(arg.trim());
        // `*i` 后面必须跟一个空格或制表符，且只跳这一个空白（`script.cpp:3539`）。
        let bytes = arg.as_bytes();
        let (optional, arg) = match bytes {
            [b'*', c, b' ' | b'\t', ..] if c.eq_ignore_ascii_case(&b'i') => (true, &arg[3..]),
            _ => (false, arg),
        };
        if arg.is_empty() {
            continue;
        }
        let (path, library) = match arg.strip_prefix('<').and_then(|r| r.strip_suffix('>')) {
            Some(name) => (name.to_owned(), true),
            None => (arg.to_owned(), false),
        };
        if path.is_empty() {
            continue;
        }
        includes.push(AhkInclude {
            path,
            library,
            optional,
            again,
        });
    }
    includes
}

/// 返回 `AutoHotkey` 源码的声明骨架：类、函数/方法、属性、字段的签名，不含函数体与注释。
///
/// 每行一条声明，类与嵌套类的成员按层缩进两个空格；参数与默认值原样保留。
pub fn ahk_skeleton(text: &str) -> String {
    let mut out = String::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut pending: Option<Scope> = None;
    let lines = code_lines(text);
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        index += 1;
        if line.is_empty() {
            continue;
        }
        // 下一行是否就是 `{`：装载器要求 `{` 同行或就在下一行（`script.cpp:1498`），否则只是
        // 一行普通调用，不是声明。
        let brace_next = lines.get(index).is_some_and(|next| next.trim() == "{");
        if let Some(scope) = pending.take()
            && line == "{"
        {
            scopes.push(scope);
            continue;
        }
        let class_depth = scopes
            .iter()
            .filter(|scope| **scope == Scope::Class)
            .count();
        let collect = scopes.is_empty() || scopes.last() == Some(&Scope::Class);
        if collect {
            let indent = "  ".repeat(class_depth);
            if let Some((decl, same_brace)) = parse_class(line)
                && (same_brace || brace_next)
            {
                let _ = writeln!(out, "{indent}{decl}");
                match same_brace {
                    true => scopes.push(Scope::Class),
                    false => pending = Some(Scope::Class),
                }
                continue;
            }
            if let Some((is_static, signature, brace)) = parse_function(line)
                && (brace != Brace::Next || brace_next)
            {
                let prefix = if is_static { "static " } else { "" };
                let _ = writeln!(out, "{indent}{prefix}{signature}");
                push_brace(brace, &mut scopes, &mut pending);
                continue;
            }
            if !scopes.is_empty()
                && let Some(member) = parse_member(line)
                && match &member {
                    Member::Property { brace, .. } => *brace != Brace::Next || brace_next,
                    Member::Field { .. } => true,
                }
            {
                match member {
                    Member::Property { signature, brace } => {
                        let _ = writeln!(out, "{indent}{signature}");
                        push_brace(brace, &mut scopes, &mut pending);
                        continue;
                    }
                    Member::Field { text } => {
                        let _ = writeln!(out, "{indent}{text}");
                        continue;
                    }
                }
            }
        }
        // 其余行只更新作用域：行首 `}` 闭合一层，行尾 `{` 打开一层（`} else {` 两者都算）。
        if line.starts_with('}') {
            scopes.pop();
        }
        if line == "{" || line.ends_with('{') {
            scopes.push(Scope::Body);
        }
    }
    out
}

/// 返回 `AutoHotkey` 源码在顶层声明的名字：类名与顶层函数名（用于判断是否需要某个库的实现）。
pub fn ahk_declared_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in ahk_skeleton(text).lines() {
        if line.starts_with(' ') {
            continue;
        }
        if let Some(rest) = strip_keyword(line, "class") {
            if let Some(name) = rest.split_whitespace().next()
                && is_identifier(name)
            {
                names.push(name.to_owned());
            }
            continue;
        }
        let line = strip_keyword(line, "static").unwrap_or(line);
        if let Some((name, _)) = line.split_once('(') {
            let name = name.trim();
            if is_identifier(name) {
                names.push(name.to_owned());
            }
        }
    }
    names
}

/// 骨架里的作用域种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// 类体：直接成员写进骨架。
    Class,
    /// 函数、方法、属性、控制流等：内容不写进骨架。
    Body,
}

/// 声明行末尾的定界。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brace {
    /// 同一行行尾的 `{`。
    Same,
    /// 下一行的 `{`。
    Next,
    /// `=>` 单行函数或属性：没有块。
    Arrow,
}

/// 类体里的一行成员声明。
enum Member {
    /// 属性：`[static ]Name[params]` 之后是 `{`、`=>` 或没有。
    Property { signature: String, brace: Brace },
    /// 字段：`[static ]name := 值`（值过长时截断）。
    Field { text: String },
}

/// 按 [`Brace`] 更新作用域。
fn push_brace(brace: Brace, scopes: &mut Vec<Scope>, pending: &mut Option<Scope>) {
    match brace {
        Brace::Same => scopes.push(Scope::Body),
        Brace::Next => *pending = Some(Scope::Body),
        Brace::Arrow => {}
    }
}

/// 解析 `Class Name [extends Base]` 行；返回骨架文字与是否有同行 `{`。
fn parse_class(line: &str) -> Option<(String, bool)> {
    let (body, same_brace) = split_brace(line);
    let rest = strip_keyword(body, "class")?;
    let mut tokens = rest.split_whitespace();
    let name = tokens.next()?;
    if !is_identifier(name) {
        return None;
    }
    let mut text = format!("class {name}");
    if let Some(token) = tokens.next() {
        if !token.eq_ignore_ascii_case("extends") {
            return None;
        }
        let base = tokens.next()?;
        if tokens.next().is_some() || !is_identifier(base) {
            return None;
        }
        text.push_str(" extends ");
        text.push_str(base);
    }
    Some((text, same_brace))
}

/// 解析函数或方法定义 `[Static ]Name(params)`，后面是 `{`（同行）、下一行的 `{` 或 `=>`。
fn parse_function(line: &str) -> Option<(bool, String, Brace)> {
    let mut rest = line.trim();
    let mut is_static = false;
    if let Some(after) = strip_keyword(rest, "static")
        && is_identifier_head(after)
    {
        is_static = true;
        rest = after;
    }
    let name = take_identifier(rest)?;
    if is_keyword(name) {
        return None;
    }
    let after = rest[name.len()..].trim_start();
    if !after.starts_with('(') {
        return None;
    }
    let close = matching_paren(after)?;
    let signature = format!("{name}{}", &after[..=close]);
    let tail = after[close + 1..].trim();
    let brace = if tail.is_empty() {
        Brace::Next
    } else if tail == "{" {
        Brace::Same
    } else if let Some(expr) = tail.strip_prefix("=>") {
        if expr.trim().is_empty() {
            return None;
        }
        Brace::Arrow
    } else {
        return None;
    };
    Some((is_static, signature, brace))
}

/// 解析类体里的属性或字段；函数/方法由 [`parse_function`] 处理。
fn parse_member(line: &str) -> Option<Member> {
    let (body, same_brace) = split_brace(line);
    let mut rest = body.trim();
    let mut is_static = false;
    if let Some(after) = strip_keyword(rest, "static")
        && is_identifier_head(after)
    {
        is_static = true;
        rest = after;
    }
    let name = take_identifier(rest)?;
    if is_keyword(name) {
        return None;
    }
    let prefix = if is_static { "static " } else { "" };
    let after = rest[name.len()..].trim_start();
    if after.starts_with(":=") {
        let mut text = collapse(line.trim());
        if text.chars().count() > 120 {
            text = text.chars().take(120).collect::<String>() + "…";
        }
        return Some(Member::Field { text });
    }
    let (signature, tail) = match after.strip_prefix('[') {
        Some(rest) => {
            let close = rest.find(']')?;
            (
                format!("{prefix}{name}[{}]", &rest[..close]),
                rest[close + 1..].trim(),
            )
        }
        None => (format!("{prefix}{name}"), after),
    };
    let brace = if same_brace {
        // 行尾的 `{` 已经去掉：剩下的 tail 必须是空（`Name[params] {` 这种写法）。
        if tail.is_empty() {
            Brace::Same
        } else {
            return None;
        }
    } else if tail.is_empty() {
        Brace::Next
    } else if let Some(expr) = tail.strip_prefix("=>") {
        if expr.trim().is_empty() {
            return None;
        }
        Brace::Arrow
    } else {
        return None;
    };
    Some(Member::Property { signature, brace })
}

/// 去掉行尾的 `{`（连同前面的空白），返回剩下的文字与是否去掉了。
fn split_brace(line: &str) -> (&str, bool) {
    match line.trim_end().strip_suffix('{') {
        Some(body) => (body.trim_end(), true),
        None => (line.trim_end(), false),
    }
}

/// 返回 `line` 以 `keyword`（不分大小写）开头、后面跟空白时的剩余部分（已去掉前导空白）。
fn strip_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let head = line.get(..keyword.len())?;
    if !head.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &line[keyword.len()..];
    if !matches!(rest.as_bytes().first(), Some(b' ' | b'\t')) {
        return None;
    }
    let rest = rest.trim_start();
    (!rest.is_empty()).then_some(rest)
}

/// 去掉参数两端成对的 `"` 或 `'`（`script.cpp` 的 `strip_quote_marks`）。
fn strip_quotes(arg: &str) -> &str {
    let bytes = arg.as_bytes();
    match (bytes.first(), bytes.last()) {
        (Some(b'"'), Some(b'"')) | (Some(b'\''), Some(b'\'')) if bytes.len() >= 2 => {
            &arg[1..arg.len() - 1]
        }
        _ => arg,
    }
}

/// 把连续空白折成一个空格。
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 返回 `s` 开头的标识符部分。
fn take_identifier(s: &str) -> Option<&str> {
    let mut chars = s.char_indices();
    let (_, first) = chars.next()?;
    if !is_identifier_start(first) {
        return None;
    }
    let mut end = first.len_utf8();
    for (i, c) in chars {
        if is_identifier_char(c) {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    Some(&s[..end])
}

/// 标识符的首字符：字母或下划线（`AutoHotkey` 允许 Unicode 字母）。
fn is_identifier_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

/// 标识符的后续字符：字母、数字或下划线。
fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `s` 是否是一个完整的标识符。
fn is_identifier(s: &str) -> bool {
    !s.is_empty() && take_identifier(s) == Some(s)
}

/// `s` 是否以标识符字符开头。
fn is_identifier_head(s: &str) -> bool {
    s.chars().next().is_some_and(is_identifier_start)
}

/// `name` 是否是不能作函数名的控制流关键字（`script.cpp` 的 `ConvertActionType`）。
fn is_keyword(name: &str) -> bool {
    const KEYWORDS: [&str; 20] = [
        "if", "else", "loop", "while", "until", "for", "switch", "case", "catch", "try", "finally",
        "return", "throw", "break", "continue", "goto", "gosub", "and", "or", "not",
    ];
    KEYWORDS.iter().any(|kw| kw.eq_ignore_ascii_case(name))
}

/// 从 `s`（以 `(` 开头）起找配对的 `)`，返回它的字节下标；跳过引号里的括号与反引号转义。
fn matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) => {
                if c == '`' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            },
        }
    }
    None
}

/// 按装载器的规则把源码拆成代码行：去掉 `;` 与 `/* */` 注释、续行节与空行。
fn code_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block = false;
    let mut in_continuation = false;
    for raw in text.lines() {
        let mut line = raw.trim().to_owned();
        if in_block {
            // 块注释里：行首 `*/` 结束注释，同一行的剩余部分继续按普通行处理；行尾 `*/` 只结束
            // 注释；其余整行略过。
            match line.strip_prefix("*/") {
                Some(rest) => {
                    in_block = false;
                    let rest = rest.trim_start().to_owned();
                    if rest.is_empty() {
                        continue;
                    }
                    line = rest;
                }
                None => {
                    if line.ends_with("*/") {
                        in_block = false;
                    }
                    continue;
                }
            }
        }
        if in_continuation {
            if line.starts_with(')') {
                in_continuation = false;
            }
            continue;
        }
        if line.starts_with("/*") {
            // 行首 `/*` 开始块注释；同一行以 `*/` 结尾时注释当场结束（这一行仍然略过）。
            in_block = !line.ends_with("*/");
            continue;
        }
        if line.starts_with('(') && !line.starts_with("(:") {
            in_continuation = true;
            continue;
        }
        if line.starts_with(';') {
            continue;
        }
        let line = strip_trailing_comment(&line);
        let line = line.trim_end();
        if !line.is_empty() {
            out.push(line.to_owned());
        }
    }
    out
}

/// 去掉行尾注释：行首或空白之后的 `;` 起是注释；`;` 前有奇数个反引号时是转义（去掉一个反引号，
/// `;` 保留）。
fn strip_trailing_comment(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for (i, c) in line.char_indices() {
        if c == ';' {
            let prev_ws = matches!(
                line.as_bytes()[..i].last(),
                None | Some(b' ' | b'\t' | 0xa0)
            );
            if prev_ws {
                break;
            }
            let backticks = line[..i].chars().rev().take_while(|c| *c == '`').count();
            if backticks % 2 == 1 {
                out.pop();
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests;
