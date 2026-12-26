//! 把 `{file}` 当成要处理的文件交给工具的命令（`gofmt {file}`、`prettier --write {file}`）。
//!
//! 本机的文件交给这类命令内容相同的临时副本（[`Snapshot`]），原文件不被触碰。工具改写了副本时
//! 结果取自副本，否则取自标准输出；与原内容无关的标准输出是工具打印的处理情况（[`keeps_words`]）。

use std::borrow::Cow;
use std::collections::HashMap;

use super::*;

/// 拆分后的命令 `args` 是否把 `{file}` 当成要处理的文件，见 [`Plan::reads_file_from_disk`]。
pub(super) fn passes_file(args: &[String]) -> bool {
    (1..args.len()).any(|at| is_passed_file(args, at))
}

/// 第 `at` 个参数（从 1 起）是否为要处理的文件 `{file}`。
pub(super) fn is_passed_file(args: &[String], at: usize) -> bool {
    // 原地改写的开关不带值，其后的 `{file}` 是要处理的文件。
    const WRITE_SWITCHES: [&str; 5] = ["-w", "-i", "--write", "--in-place", "--fix"];
    // 这些工具没有以文件名为值的选项，选项之后的 `{file}` 也是要处理的文件。
    let no_value = |program: &String| {
        let stem = Path::new(program).file_stem();
        stem.is_some_and(|name| name == "gofmt" || name == "gofumpt")
    };
    let prev = args[at - 1].as_str();
    args[at] == command::FILE
        && (!prev.starts_with('-')
            || prev == "--"
            || prev.contains('=')
            || WRITE_SWITCHES.contains(&prev)
            || no_value(&args[0]))
}

/// 命令处理的临时副本，丢弃时删除。
pub(super) struct Snapshot {
    file: temp::TempFile,
    /// 写进副本的内容。
    before: String,
}

impl Snapshot {
    /// 为 `plan` 创建内容为 `text` 的副本；命令不读磁盘文件，或文件在远端主机上时返回 `None`。
    ///
    /// # Errors
    ///
    /// 临时文件写不进去时返回原因。
    pub fn create(plan: &Plan, text: &str) -> Result<Option<Snapshot>, FormatError> {
        if !passes_file(&plan.args) || winc_backend::is_remote(&plan.file) {
            return Ok(None);
        }
        let file = temp::TempFile::create(&plan.file, text).map_err(|e| temp_file_failed(&e))?;
        let before = text.to_owned();
        Ok(Some(Snapshot { file, before }))
    }

    /// 副本的路径。
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    /// 把工具提示 `message` 中副本的文件名换回原文件 `original` 的文件名。
    pub fn restore_name<'a>(&self, message: Cow<'a, str>, original: &Path) -> Cow<'a, str> {
        let names = self.path().file_name().zip(original.file_name());
        match names {
            Some((copy, real)) => message
                .replace(&*copy.to_string_lossy(), &real.to_string_lossy())
                .into(),
            None => message,
        }
    }

    /// 返回工具改写后的副本内容；没有改写时返回 `None`。
    ///
    /// # Errors
    ///
    /// 副本读不出来时返回原因。
    pub fn rewritten(&self) -> Result<Option<Vec<u8>>, FormatError> {
        let after = self.file.read().map_err(|e| temp_file_failed(&e))?;
        Ok((after != self.before.as_bytes()).then_some(after))
    }
}

/// 返回标准输出 `output` 是否可能是 `input` 格式化后的内容：`input` 中过半的词（ASCII 字母、数字
/// 和下划线组成的串，其他文字逐字计，不分大小写）仍在其中。`input` 中没有词时 `output` 中也不能有。
///
/// 格式化调整空白、标点和关键字的大小写，保留几乎全部的词；工具打印的处理情况则不含这些词。
pub(super) fn keeps_words(input: &str, output: &str) -> bool {
    fn words(text: &str) -> impl Iterator<Item = String> + '_ {
        let ascii = text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .map(str::to_ascii_lowercase);
        // 中日韩文字之间没有空格，逐字计数不受中英文之间增删空格影响。
        let other = (text.chars())
            .filter(|c| !c.is_ascii() && c.is_alphanumeric())
            .map(|c| c.to_lowercase().collect());
        ascii.chain(other)
    }
    let mut left: HashMap<String, usize> = HashMap::new();
    for word in words(output) {
        *left.entry(word).or_default() += 1;
    }
    let (mut total, mut kept) = (0usize, 0usize);
    for word in words(input) {
        total += 1;
        if let Some(count) = left.get_mut(&word).filter(|count| **count > 0) {
            *count -= 1;
            kept += 1;
        }
    }
    match total {
        0 => left.is_empty(),
        _ => kept * 2 > total,
    }
}
