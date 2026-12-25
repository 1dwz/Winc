//! 把其他格式的文档（docx、pptx、EPUB）转换成 Markdown 时共用的转义、样式、表格与判断。

/// 行内文字的样式：转换时写成 HTML 标签，不受 Markdown 强调标记左右两侧字符的限制。
///
/// `CommonMark` 的 `**` 前后紧挨中文标点和文字时可能不构成强调，而 `<b>` 等标签没有这一限制。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Format {
    /// 加粗。
    pub(crate) bold: bool,
    /// 倾斜。
    pub(crate) italic: bool,
    /// 删除线（单线、双线）。
    pub(crate) strike: bool,
    /// 上标。
    pub(crate) sup: bool,
    /// 下标。
    pub(crate) sub: bool,
}

impl Format {
    /// 写出开始标签，顺序与 [`Format::close`] 相反。
    pub(crate) fn open(self, out: &mut String) {
        for (set, tag) in self.tags() {
            if set {
                out.push_str(&format!("<{tag}>"));
            }
        }
    }

    /// 写出结束标签。
    pub(crate) fn close(self, out: &mut String) {
        for (set, tag) in self.tags().into_iter().rev() {
            if set {
                out.push_str(&format!("</{tag}>"));
            }
        }
    }

    /// 各样式是否打开及对应的 HTML 标签。
    fn tags(self) -> [(bool, &'static str); 5] {
        [
            (self.bold, "b"),
            (self.italic, "i"),
            (self.strike, "s"),
            (self.sup, "sup"),
            (self.sub, "sub"),
        ]
    }
}

/// 将相邻且样式相同的文字片段合并后写出 HTML 样式标签并清空 `runs`。
pub(crate) fn flush_runs(runs: &mut Vec<(String, Format)>, out: &mut String) {
    let mut i = 0;
    while i < runs.len() {
        let style = runs[i].1;
        let mut text = String::new();
        while i < runs.len() && runs[i].1 == style {
            text.push_str(&runs[i].0);
            i += 1;
        }
        style.open(out);
        out.push_str(&text);
        style.close(out);
    }
    runs.clear();
}

/// 把二维单元格文本格式化成 Markdown 管道表格；单格表格转换为引用块。
pub(crate) fn format_table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return String::new();
    }
    if rows.len() == 1 && columns == 1 {
        return rows[0][0]
            .split("<br>")
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("<br>\n");
    }
    let mut out = String::new();
    for (k, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..columns {
            out.push(' ');
            out.push_str(row.get(c).map_or("", String::as_str));
            out.push_str(" |");
        }
        out.push('\n');
        if k == 0 {
            out.push('|');
            out.push_str(&" --- |".repeat(columns));
            out.push('\n');
        }
    }
    out.pop();
    out
}

/// 把 `text` 作为 Markdown 正文写进 `out`：ASCII 标点前加反斜杠，原样显示，不被当作标记。
///
/// `CommonMark` 规定反斜杠后的任意 ASCII 标点都表示该字符本身，因此逐个转义即可，不必判断
/// 标点在上下文中是否构成标记。
pub(crate) fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
}

/// 单元格横向合并的列数上限（列）。
///
/// 合并的单元格在转换出的表格中补成空单元格，列数取自文件；不限制时一个单元格即可要求分配
/// 任意数量的空单元格。取自调参：64 列的表格一行已超出预览的宽度。
pub(crate) const MAX_SPAN: usize = 64;

/// 返回单元格横向合并的列数：`value` 是文件中写的数值，缺失或无法解析时为 1，不超过
/// [`MAX_SPAN`]。
pub(crate) fn span(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, MAX_SPAN)
}

/// 返回可以放进 `<…>` 链接地址中的 `url`：去掉换行，`<`、`>` 和空格按百分号转义。
pub(crate) fn link_target(url: &str) -> String {
    url.chars()
        .filter(|c| *c != '\n' && *c != '\r')
        .map(|c| match c {
            '<' => "%3C".to_owned(),
            '>' => "%3E".to_owned(),
            ' ' => "%20".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

/// 返回写在 Markdown 链接、图片 `(…)` 中的地址 `url`；含空白、括号或尖括号时用 `<…>` 包裹。
///
/// 反斜杠写成 `\\`：Markdown 把 `\` 加标点当作转义，地址以 `\` 结尾时 `\)` 会吞掉右括号。
pub(crate) fn destination(url: &str) -> String {
    let url = url.trim().replace('\\', "\\\\");
    if url.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>')) {
        format!("<{}>", link_target(&url))
    } else {
        url
    }
}

/// 返回可以放进 HTML 属性值（双引号）中的 `text`。
pub(crate) fn html_attr(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 扩展名为 `ext`（小写）的图片是否能在预览中显示。
pub(crate) fn previewable_image(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "jpe" | "gif" | "webp" | "tif" | "tiff" | "bmp" | "ico" | "svg"
    )
}

#[cfg(test)]
mod tests;
