## 行内 AI 编辑与在终端中运行 AI 会话（pi）的文案。

## 行内 AI 编辑的输入条

ai-inline-prompt-title = AI 编辑
ai-inline-prompt-placeholder = 说明要怎么改…
ai-inline-prompt-hint = Enter 发送 · Esc 取消

## 状态栏与提示条

ai-inline-no-document = 当前标签没有可以编辑的文本
ai-inline-readonly = 无法用 AI 编辑：{ $reason }
ai-inline-large = 无法用 AI 编辑：文件太大
ai-inline-unset = 请先在设置的「AI」页填写调用模型
ai-inline-need-instruction = 先写下要怎么改再发送
ai-inline-requesting = AI 正在生成…（再按 Ctrl+I 取消）
ai-inline-cancelled = 已取消 AI 请求
ai-inline-failed = 无法生成修改：{ $error }
ai-inline-bad-reply = 模型的回答无法使用：{ $reason }
ai-inline-empty-edits = 模型没有给出修改
ai-inline-empty-reply = 模型未返回内容
ai-inline-busy = Winc 还有一份 AI 提案在等待确认，请先处理它
ai-inline-not-open = 要修改的文件没有在 Winc 中打开
ai-inline-no-change = 模型给出的修改没有改变文本
ai-inline-changed = 文档在请求期间被修改，AI 建议已放弃
ai-inline-review = AI 建议：Enter 接受 · Esc 拒绝
ai-inline-applied = 已应用 AI 的修改（{ $count } 处）
ai-inline-rejected = 已拒绝 AI 建议
ai-inline-superseded = 被新的 AI 请求替换
ai-inline-document-closed = 要修改的文档已关闭

## 修改无法定位或应用的原因

ai-inline-error-format = 回答不是要求的 JSON
ai-inline-error-missing = 第 { $n } 处修改缺少 find 或 replace
ai-inline-error-empty-find = 第 { $n } 处修改的原文为空
ai-inline-error-not-found = 第 { $n } 处修改的原文在文件中找不到（模型引用的文字与文件不一致）
ai-inline-error-ambiguous = 第 { $n } 处修改的原文在文件中出现 { $count } 次，无法确定改哪一处
ai-inline-error-overlap = 模型给出的修改范围互相重叠

## 差异标签

ai-inline-diff-title = AI 编辑：{ $name }
ai-inline-side-before = 当前
ai-inline-side-after = AI 建议

## 在内置终端中运行 pi

ai-terminal-title = AI (pi)
