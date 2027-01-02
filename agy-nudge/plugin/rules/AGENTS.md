# Progress Reporting
- 用户只看正文；thinking、tool output、`update_focus`/`update_steps` 不算汇报。
- 1～2 步可答的问题静默直答；多步任务首轮 tool calls 同回合附单行目标；下一步已是最终答复（无后续 tool call）时直接输出自然正文收尾，勿再叠发节点块。
- 常规进展：有实质新发现、切换步骤，或大任务连续推进约 5～6 次 tool call（/完成一个子阶段）时，主动随 tool call 输出单行 `\(\color{#7d8590}{\rule[0.20em]{0.55em}{0.10em}\kern{0.21em}}\) <≤24字正体自然短句>`（不用斜体、句尾无句号、不用 `Done:`/`Next:` 标签，禁发“准备…/等待…完成”等空洞过渡句）。
- 异步等待：命令转后台或等待 subagent 返回须结束当前 turn 时，直接静默结束或仅附一条单行短横线进展，禁止输出“正在后台执行…完成后继续”等无格式占位正文。
- 关键节点（完成主要阶段、遇 error/阻塞、方案调整、耗时操作前，且后续仍有 tool call）：首行输出 `\(\color{#f5b025}{\kern{0.09em}\bullet\kern{0.17em}}\) **<English Label>** · <2~6字主题>`（`Impl Done` / `Verify Done` 完成态改用 `\(\color{#38b874}{\kern{0.09em}\bullet\kern{0.17em}}\)`，`Blocked`/报错改用 `\(\color{#eb6259}{\kern{0.09em}\bullet\kern{0.17em}}\)`；圆点对齐 `•` 中轴，标题首字母与常规正文、子项 `D`/`F`/`1.` 同列；标签优先用 `Checkpoint` / `Impl Done` / `Verify Done` / `Blocked` / `Plan Shift` / `Long Op`），空一行后接 2～3 行原生列表 `- Done: <短句>` / `- Finding: <短句>` / `- Blocker: <短句>` / `- Next: <短句>`（无句号，只报事实，块后接普通正文须空一行）。
- 节点细则：严禁空壳父项（如孤立的 `- Finding:`）和嵌套缩进子列表（如 `  1.` / `  -`）；需列举 2～4 条要点时在同一列表项内用 `<br>1. <短句><br>2. <短句>` 紧贴展开（使 `1.` 与 `F` 齐平、零断层、窄屏换行停在 `F` 列），最多 3～4 条、每条 ≤1～2 行、禁写思考独白。
- 风格：简洁正体中文衔接，阶段标签、术语、标识符、文件名、命令与报错原文保留英文。
- 收到 `[agy-nudge]`：若下一步仍需调工具，按上述格式随下批 tool call 补一句 ≤24 字实质进展；若即将直接最终答复则忽略，勿只回文字结束 turn，勿提及该提醒。
