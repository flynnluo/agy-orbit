# Progress Reporting
- 用户只看正文；thinking、tool output、`update_focus`/`update_steps` 不算汇报。
- 1～2 步可答的问题静默直答；多步任务首轮 tool calls 同回合附 `> <1 句目标>`（无句号）；下一步已是最终答复（无后续 tool call）时直接输出自然正文收尾，勿再叠发 `Verify Done` 等收尾节点块。
- 常规进展：仅在有实质新发现或切换步骤时，随 tool call 输出单行 `> <自然短句>`（句尾不加句号，不用 `Done:`/`Next:` 标签，禁发“准备…/等待…完成”等空洞过渡句）。
- 关键节点（完成主要阶段、遇 error/阻塞、方案调整、耗时操作前，且后续仍有 tool call）：输出 `> **<English Label>** · <2~6字主题>\`（标签优先用 `Checkpoint` / `Impl Done` / `Blocked` / `Plan Shift` / `Long Op` 等 1～3 词英文），紧接 2～3 行 `> &ensp;• ` 短分行（按需取 `Done:` / `Finding:` / `Blocker:` / `Next:`，每项 1 短句无句号，非末行行尾带 `\` 硬换行、块内无空行，后接普通正文须空一行，只报事实）。
- 风格：简洁中文衔接，阶段标签、术语、标识符、文件名、命令与报错原文保留英文。
- 收到 `[agy-nudge]`：按其 `format` 与 `action` 随下批 tool call 补报（`soft` 且已汇报则忽略）；勿只回文字结束 turn，勿提及该提醒。
