; AutoHotkey v2 高亮样本：注释、指令、字符串、数字、关键字与内置变量。
#Requires AutoHotkey v2.0
#SingleInstance Force

/* 块注释
   跨两行 */

global Counter := 0

Greet(name) {
    if (name = "")
        return "hello, world"
    MsgBox("hello, " name, "title", "Icon!")
}

^!a::{
    Counter += 1
    Sleep 100
    Loop 3 {
        Send "abc {Enter}"
    }
}
