//! `AutoHotkey` 源码解析的测试：`#Include` 指令与声明骨架。

use super::*;

fn include(path: &str, library: bool, optional: bool, again: bool) -> AhkInclude {
    AhkInclude {
        path: path.into(),
        library,
        optional,
        again,
    }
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
    assert_eq!(
        ahk_includes(script),
        [
            include("json.ahk", false, false, false),
            include("optional\\lib.ahk", false, true, false),
            include("quoted.ahk", false, false, true),
            include("Array", true, false, false),
        ]
    );
}

#[test]
fn ahk_includes_follow_the_loader_rules_for_quotes_escapes_and_blocks() {
    let script = "\
/*
#Include in-block.ahk
*/ #Include after-block.ahk
#Include 'single.ahk'
#Include back`;tick.ahk
#Include *i  two-spaces.ahk
#Include <Array> trailing.ahk
#Include
#Include <>
";
    let includes = ahk_includes(script);
    assert_eq!(includes.len(), 5, "{includes:?}");
    // 行首 `*/` 之后的同一行继续按普通行处理。
    assert_eq!(includes[0].path, "after-block.ahk");
    assert_eq!(includes[1].path, "single.ahk");
    // `;` 前有奇数个反引号：去掉一个反引号，`;` 是路径的一部分。
    assert_eq!(includes[2].path, "back;tick.ahk");
    // `*i` 只跳过紧跟的一个空白，多出来的空白算进文件名（装载器的行为）。
    assert!(includes[3].optional);
    assert_eq!(includes[3].path, " two-spaces.ahk");
    // `<...>` 形式的 `>` 不在末尾就按普通路径处理。
    assert!(!includes[4].library);
    assert_eq!(includes[4].path, "<Array> trailing.ahk");
}

#[test]
fn ahk_skeleton_prints_declarations_and_skips_bodies() {
    let script = "\
; class Commented {
/*
class Hidden {
    static Nope() {
    }
}
*/
#Requires AutoHotkey v2.0
#Include other.ahk

class Json extends Base {
    static maxDepth := 200
    static Doc(text) {
        x := { a: 1 }
        if (x) {
            MsgBox(\"}\")
        }
        return x
    }
    Parse(text) => Json.Parse('')
    static Get(obj, path := \"a\", def := \"\") {
        return obj
    }
    Prop[a, b] {
        get {
            return this._v
        }
        set {
            this._v := value
        }
    }
    static Tag => \"x\"
    class Inner {
        static Go() {
        }
    }
    Static := 1
}

top(a, b := 1) {
    data := 1
    (
    { not a brace
    } not a brace either
    )
}

class NextLine
{
    static X() {
    }
}

data := 1
(
   { fake
   } close
)
class After {
}
";
    assert_eq!(
        ahk_skeleton(script),
        "\
class Json extends Base
  static maxDepth := 200
  static Doc(text)
  Parse(text)
  static Get(obj, path := \"a\", def := \"\")
  Prop[a, b]
  static Tag
  class Inner
    static Go()
  Static := 1
top(a, b := 1)
class NextLine
  static X()
class After
"
    );
}

#[test]
fn ahk_declared_names_lists_only_top_level_names() {
    let script = "\
class Json {
    static Doc(text) {
    }
    class Inner {
    }
}
top(a) {
}
static helper() {
}
";
    assert_eq!(ahk_declared_names(script), ["Json", "top", "helper"]);
}

/// 本机装了 `AutoHotkey` 的 Function 库时，在真实文件上核一下骨架：关键声明在、体积明显变小。
/// 没装就跳过（CI 上没有这些库）。
#[test]
fn ahk_skeleton_matches_the_installed_autohotkey_library() {
    let dir = std::path::Path::new(r"C:\ProgramData\Autohotkey\Function");
    if !winc_backend::fs::is_dir(dir) {
        return;
    }
    let mut full_total = 0usize;
    let mut skeleton_total = 0usize;
    for name in ["exec.ahk", "json.ahk", "Str.ahk", "native.ahk"] {
        let Ok(text) = winc_backend::fs::read_to_string(dir.join(name)) else {
            continue;
        };
        let skeleton = ahk_skeleton(&text);
        full_total += text.chars().count();
        skeleton_total += skeleton.chars().count();
        println!(
            "{name}: full={} skeleton={} lines={} names={:?}",
            text.chars().count(),
            skeleton.chars().count(),
            skeleton.lines().count(),
            ahk_declared_names(&text)
        );
        if name == "json.ahk" {
            assert!(skeleton.contains("class Json"), "{skeleton}");
            assert!(skeleton.contains("Doc("), "{skeleton}");
        }
        if name == "exec.ahk" {
            assert!(skeleton.contains("class Exec"), "{skeleton}");
            assert!(skeleton.contains("Run("), "{skeleton}");
            assert!(skeleton.contains("Start("), "{skeleton}");
        }
    }
    assert!(skeleton_total > 0);
    assert!(
        skeleton_total * 5 < full_total,
        "骨架应远小于全文：{skeleton_total} / {full_total}"
    );
}
