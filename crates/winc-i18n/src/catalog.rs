//! 编译时嵌入的语言包。
//!
//! 每种语言由一组 `.ftl` 文件组成，文件按界面领域划分，文件名见 [`FILES`]。

use crate::Locale;

/// 列出各领域的文件名，并为每种语言嵌入同名的一组文件。
macro_rules! catalog {
    ($($file:literal),+ $(,)?) => {
        /// 各领域的文件名（不含扩展名），每种语言的目录下都有这一组文件。
        pub(crate) const FILES: &[&str] = &[$($file),+];
        /// 简体中文的各文件内容，顺序与 [`FILES`] 一致。
        const ZH_CN: &[&str] = &[$(include_str!(concat!("../locales/zh-CN/", $file, ".ftl"))),+];
        /// 英文的各文件内容，顺序与 [`FILES`] 一致。
        const EN_US: &[&str] = &[$({
            // 各处的消息标识都指向同一份静态文本。
            const SOURCE: &[u8] = include_bytes!(concat!("../locales/en-US/", $file, ".ftl"));
            static TEXT: [u8; SOURCE.len()] = *SOURCE.first_chunk().unwrap();
            match std::str::from_utf8(&TEXT) {
                Ok(text) => text,
                Err(_) => panic!(concat!($file, ".ftl 不是有效的 UTF-8 文本")),
            }
        }),+];
    };
}

catalog![
    "common",
    "commands",
    "editor",
    "workspace",
    "git",
    "terminal",
    "preview",
    "settings",
    "config",
    "format",
    "menu",
    "lsp",
    "debug",
];

/// 返回 `locale` 的各文件名及其内容。
pub(crate) fn sources(locale: Locale) -> impl Iterator<Item = (&'static str, &'static str)> {
    let sources = match locale {
        Locale::ZhCn => ZH_CN,
        Locale::EnUs => EN_US,
    };
    FILES.iter().copied().zip(sources.iter().copied())
}

/// 标识索引的槽位数，须大于消息总数，使查找总能遇到空槽位。
const CAPACITY: usize = 8192;

/// 返回标识 `id` 在索引中的起始槽位。
const fn bucket(id: &[u8]) -> usize {
    let len = id.len();
    let mut hash = 0;
    let mut i = 0;
    while i < len {
        hash = (hash * 31 + id[i] as usize) % CAPACITY;
        i += 1;
    }
    hash
}

/// 英文语言包中各消息的标识，按 [`bucket`] 散列，冲突时顺延到下一个槽位。
///
/// 仅在编译时使用。元素是语言包原文的切片，空字符串表示空槽位。
static IDS: [&str; CAPACITY] = {
    let mut ids = [""; CAPACITY];
    let mut count = 0;
    let mut file = 0;
    while file < EN_US.len() {
        let text = EN_US[file];
        let bytes = text.as_bytes();
        let len = bytes.len();
        let mut at = 0;
        while at < len {
            if bytes[at].is_ascii_alphabetic() {
                let start = at;
                while at < len && !matches!(bytes[at], b' ' | b'\t' | b'=' | b'\r' | b'\n') {
                    at += 1;
                }
                let id = text.split_at(start).1.split_at(at - start).0;
                let mut slot = bucket(id.as_bytes());
                while !ids[slot].is_empty() {
                    slot = (slot + 1) % CAPACITY;
                }
                ids[slot] = id;
                count += 1;
                assert!(count < CAPACITY, "消息标识的索引已满");
            }
            while at < len && bytes[at] != b'\n' {
                at += 1;
            }
            at += 1;
        }
        file += 1;
    }
    ids
};

/// 返回英文语言包原文中与 `id` 相同的切片，使程序不必另存一份标识。未收录时返回 `id` 本身。
///
/// 供 [`t!`](crate::t) 在编译时调用。循环内不调用函数，以减少编译时求值的开销。
#[doc(hidden)]
pub const fn message_id(id: &'static str) -> &'static str {
    let bytes = id.as_bytes();
    let len = bytes.len();
    let mut slot = bucket(bytes);
    loop {
        let found = IDS[slot];
        let other = found.as_bytes();
        if other.is_empty() {
            return id;
        }
        if other.len() == len {
            let mut i = 0;
            while i < len && other[i] == bytes[i] {
                i += 1;
            }
            if i == len {
                return found;
            }
        }
        slot = (slot + 1) % CAPACITY;
    }
}
